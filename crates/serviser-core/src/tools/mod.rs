pub mod builtin;
pub mod safety;

use std::collections::HashSet;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Mutex, mpsc};
use tokio_util_cancel::CancellationFlag;

use crate::protocol::ToolResultStatus;
use crate::tools::builtin::{BuiltinTool, run_device_info_in_memory};
use crate::tools::safety::{SafetyVerdict, check_command_safety};

const MAX_OUTPUT_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct ToolExecutionOutput {
    pub status: ToolResultStatus,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub truncated: bool,
    pub data: Value,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, Clone)]
pub struct ProgressUpdate {
    pub tool_call_id: String,
    pub percent: Option<u8>,
    pub line: String,
}

/// Minimalni in-memory flag za otkazivanje bez dodatne `tokio-util` zavisnosti.
mod tokio_util_cancel {
    use tokio::sync::watch;

    #[derive(Clone)]
    pub struct CancellationFlag {
        tx: watch::Sender<bool>,
    }

    impl CancellationFlag {
        pub fn new() -> Self {
            let (tx, _rx) = watch::channel(false);
            Self { tx }
        }

        pub fn cancel(&self) {
            let _ = self.tx.send(true);
        }

        pub async fn cancelled(&self) {
            let mut rx = self.tx.subscribe();
            while !*rx.borrow() {
                if rx.changed().await.is_err() {
                    return;
                }
            }
        }
    }
}

/// Hibridni Tool Executor sa idempotentnom evidencijom `tool_call_id` i `SEC-05` zaštitom.
#[derive(Clone)]
pub struct ToolExecutor {
    shared_macs: Arc<Vec<String>>,
    completed_ids: Arc<Mutex<HashSet<String>>>,
    in_flight: Arc<Mutex<std::collections::HashMap<String, CancellationFlag>>>,
}

impl ToolExecutor {
    pub fn new(shared_macs: Vec<String>) -> Self {
        Self {
            shared_macs: Arc::new(shared_macs),
            completed_ids: Arc::new(Mutex::new(HashSet::new())),
            in_flight: Arc::new(Mutex::new(std::collections::HashMap::new())),
        }
    }

    pub async fn is_completed(&self, tool_call_id: &str) -> bool {
        self.completed_ids.lock().await.contains(tool_call_id)
    }

    pub async fn mark_completed(&self, tool_call_id: &str) {
        self.completed_ids
            .lock()
            .await
            .insert(tool_call_id.to_string());
        self.in_flight.lock().await.remove(tool_call_id);
    }

    pub async fn in_flight_ids(&self) -> Vec<String> {
        self.in_flight.lock().await.keys().cloned().collect()
    }

    pub async fn cancel(&self, tool_call_id: &str) -> bool {
        if let Some(flag) = self.in_flight.lock().await.get(tool_call_id).cloned() {
            flag.cancel();
            return true;
        }
        false
    }

    pub async fn execute_builtin(
        &self,
        tool_call_id: &str,
        tool_name: &str,
        timeout_sec: u64,
        progress_tx: Option<mpsc::UnboundedSender<ProgressUpdate>>,
    ) -> ToolExecutionOutput {
        let start = Instant::now();
        let Some(tool) = BuiltinTool::from_name(tool_name) else {
            return ToolExecutionOutput {
                status: ToolResultStatus::Failed,
                exit_code: Some(1),
                duration_ms: start.elapsed().as_millis() as u64,
                truncated: false,
                data: Value::Null,
                stdout: String::new(),
                stderr: format!("Nepoznat ugrađeni alat: '{tool_name}'."),
            };
        };

        let flag = CancellationFlag::new();
        self.in_flight
            .lock()
            .await
            .insert(tool_call_id.to_string(), flag.clone());

        let result = match tool {
            BuiltinTool::DeviceInfo => {
                let data = run_device_info_in_memory(&self.shared_macs);
                ToolExecutionOutput {
                    status: ToolResultStatus::Completed,
                    exit_code: Some(0),
                    duration_ms: start.elapsed().as_millis() as u64,
                    truncated: false,
                    data,
                    stdout: String::new(),
                    stderr: String::new(),
                }
            }
            _ => {
                run_embedded_powershell(
                    tool_call_id,
                    tool,
                    Duration::from_secs(timeout_sec.max(1)),
                    flag,
                    progress_tx,
                    start,
                )
                .await
            }
        };

        self.mark_completed(tool_call_id).await;
        result
    }

    /// Izvršava `run_command` **isključivo** nakon što prođe ponovljenu `safety.rs` proveru.
    pub async fn execute_approved_command(
        &self,
        tool_call_id: &str,
        shell: &str,
        command: &str,
        timeout_sec: u64,
        progress_tx: Option<mpsc::UnboundedSender<ProgressUpdate>>,
    ) -> ToolExecutionOutput {
        let start = Instant::now();
        if let SafetyVerdict::HardBlocked(reason) = check_command_safety(command) {
            self.mark_completed(tool_call_id).await;
            return ToolExecutionOutput {
                status: ToolResultStatus::Blocked,
                exit_code: None,
                duration_ms: start.elapsed().as_millis() as u64,
                truncated: false,
                data: json!({ "blocked_reason": reason }),
                stdout: String::new(),
                stderr: format!("BLOKIRANO: {reason}"),
            };
        }

        let flag = CancellationFlag::new();
        self.in_flight
            .lock()
            .await
            .insert(tool_call_id.to_string(), flag.clone());

        let mut cmd = build_shell_command(shell, command);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

        let out = run_process_with_progress(
            tool_call_id,
            cmd,
            None,
            Duration::from_secs(timeout_sec.max(1)),
            flag,
            progress_tx,
            start,
        )
        .await;

        self.mark_completed(tool_call_id).await;
        out
    }
}

#[cfg(target_os = "windows")]
async fn run_embedded_powershell(
    tool_call_id: &str,
    tool: BuiltinTool,
    max_duration: Duration,
    flag: CancellationFlag,
    progress_tx: Option<mpsc::UnboundedSender<ProgressUpdate>>,
    start: Instant,
) -> ToolExecutionOutput {
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        "-",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    run_process_with_progress(
        tool_call_id,
        cmd,
        Some(tool.embedded_script()),
        max_duration,
        flag,
        progress_tx,
        start,
    )
    .await
}

#[cfg(not(target_os = "windows"))]
async fn run_embedded_powershell(
    tool_call_id: &str,
    tool: BuiltinTool,
    max_duration: Duration,
    flag: CancellationFlag,
    progress_tx: Option<mpsc::UnboundedSender<ProgressUpdate>>,
    start: Instant,
) -> ToolExecutionOutput {
    // Na Linux/razvojnom okruženju emitujemo progres i uredno simuliramo read-only izveštaj
    // (sa pravim cancel testiranjem za async_job `system_integrity`).
    if tool == BuiltinTool::SystemIntegrity {
        for pct in [15u8, 45, 75, 100] {
            if let Some(tx) = &progress_tx {
                let _ = tx.send(ProgressUpdate {
                    tool_call_id: tool_call_id.to_string(),
                    percent: Some(pct),
                    line: format!("Provera integriteta (sim): {pct}%"),
                });
            }
            tokio::select! {
                _ = flag.cancelled() => {
                    return ToolExecutionOutput {
                        status: ToolResultStatus::Cancelled,
                        exit_code: None,
                        duration_ms: start.elapsed().as_millis() as u64,
                        truncated: false,
                        data: json!({ "tool": tool.name(), "cancelled": true }),
                        stdout: String::new(),
                        stderr: "Zadatak je otkazan od strane servisera.".to_string(),
                    };
                }
                _ = tokio::time::sleep(Duration::from_millis(25).min(max_duration)) => {}
            }
        }
    }

    let script_len = tool.embedded_script().len();
    ToolExecutionOutput {
        status: ToolResultStatus::Completed,
        exit_code: Some(0),
        duration_ms: start.elapsed().as_millis() as u64,
        truncated: false,
        data: json!({
            "tool": tool.name(),
            "platform": std::env::consts::OS,
            "embedded_script_bytes": script_len,
            "note": "PowerShell dijagnostika se izvršava nativno na Windows 10/11 klijentu."
        }),
        stdout: format!(
            "[{}] Read-only skripta je ugrađena ({} bajtova); Windows host je potreban za puni CIM/SMART izlaz.",
            tool.name(),
            script_len
        ),
        stderr: String::new(),
    }
}

fn build_shell_command(shell: &str, command: &str) -> Command {
    #[cfg(target_os = "windows")]
    {
        if shell.eq_ignore_ascii_case("cmd") {
            let mut c = Command::new("cmd.exe");
            c.args(["/C", command]);
            c
        } else {
            let mut c = Command::new("powershell.exe");
            c.args(["-NoProfile", "-NonInteractive", "-Command", command]);
            c
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = shell;
        let mut c = Command::new("sh");
        c.args(["-c", command]);
        c
    }
}

async fn run_process_with_progress(
    tool_call_id: &str,
    mut cmd: Command,
    stdin_payload: Option<&str>,
    max_duration: Duration,
    flag: CancellationFlag,
    progress_tx: Option<mpsc::UnboundedSender<ProgressUpdate>>,
    start: Instant,
) -> ToolExecutionOutput {
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return ToolExecutionOutput {
                status: ToolResultStatus::Failed,
                exit_code: None,
                duration_ms: start.elapsed().as_millis() as u64,
                truncated: false,
                data: Value::Null,
                stdout: String::new(),
                stderr: format!("Neuspešno pokretanje procesa: {e}"),
            };
        }
    };

    if let Some(script) = stdin_payload {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(script.as_bytes()).await;
            let _ = stdin.write_all(b"\nexit\n").await;
            let _ = stdin.shutdown().await;
        }
    }

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let tc_id = tool_call_id.to_string();

    let stdout_task = tokio::spawn(async move {
        let mut buf = String::new();
        let mut truncated = false;
        if let Some(pipe) = stdout_pipe {
            let mut lines = BufReader::new(pipe).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(tx) = &progress_tx {
                    let pct = extract_percent(&line);
                    let _ = tx.send(ProgressUpdate {
                        tool_call_id: tc_id.clone(),
                        percent: pct,
                        line: line.clone(),
                    });
                }
                if buf.len() + line.len() + 1 <= MAX_OUTPUT_BYTES {
                    buf.push_str(&line);
                    buf.push('\n');
                } else {
                    truncated = true;
                }
            }
        }
        (buf, truncated)
    });

    let stderr_task = tokio::spawn(async move {
        let mut buf = String::new();
        let mut truncated = false;
        if let Some(pipe) = stderr_pipe {
            let mut lines = BufReader::new(pipe).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if buf.len() + line.len() + 1 <= MAX_OUTPUT_BYTES {
                    buf.push_str(&line);
                    buf.push('\n');
                } else {
                    truncated = true;
                }
            }
        }
        (buf, truncated)
    });

    let outcome = tokio::select! {
        res = child.wait() => Some(res),
        _ = flag.cancelled() => {
            let _ = child.kill().await;
            None
        }
        _ = tokio::time::sleep(max_duration) => {
            let _ = child.kill().await;
            let (stdout, t1) = stdout_task.await.unwrap_or_default();
            let (stderr, t2) = stderr_task.await.unwrap_or_default();
            return ToolExecutionOutput {
                status: ToolResultStatus::Timeout,
                exit_code: None,
                duration_ms: start.elapsed().as_millis() as u64,
                truncated: t1 || t2,
                data: Value::Null,
                stdout,
                stderr,
            };
        }
    };

    let (stdout, t1) = stdout_task.await.unwrap_or_default();
    let (stderr, t2) = stderr_task.await.unwrap_or_default();

    match outcome {
        None => ToolExecutionOutput {
            status: ToolResultStatus::Cancelled,
            exit_code: None,
            duration_ms: start.elapsed().as_millis() as u64,
            truncated: t1 || t2,
            data: Value::Null,
            stdout,
            stderr: "Komanda je otkazana.".to_string(),
        },
        Some(Ok(status)) => ToolExecutionOutput {
            status: if status.success() {
                ToolResultStatus::Completed
            } else {
                ToolResultStatus::Failed
            },
            exit_code: status.code(),
            duration_ms: start.elapsed().as_millis() as u64,
            truncated: t1 || t2,
            data: Value::Null,
            stdout,
            stderr,
        },
        Some(Err(e)) => ToolExecutionOutput {
            status: ToolResultStatus::Failed,
            exit_code: None,
            duration_ms: start.elapsed().as_millis() as u64,
            truncated: t1 || t2,
            data: Value::Null,
            stdout,
            stderr: format!("Greška pri čekanju procesa: {e}"),
        },
    }
}

fn extract_percent(line: &str) -> Option<u8> {
    let idx = line.find('%')?;
    let prefix = line[..idx].trim_end();
    let digits: String = prefix
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let val: u8 = digits.parse().ok()?;
    (val <= 100).then_some(val)
}
