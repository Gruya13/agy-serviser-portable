use std::path::Path;

use chrono::Utc;

use crate::error::Result;
use crate::hardware::collect_hardware_fingerprint;
use crate::tools::ToolExecutor;
use crate::tools::builtin::builtin_tool_names;

/// Rezultat offline dijagnostike bez LAN pristupa ServiceHub-u (`OFF-01`).
#[derive(Debug, Clone)]
pub struct OfflineReport {
    pub markdown: String,
    pub device_tag_hint: String,
}

/// Pokreće lokalne read-only dijagnostičke alate i generiše Markdown izveštaj u memoriji.
/// Ne upisuje ništa na USB osim ako serviser eksplicitno pozove `write_export`.
pub async fn run_offline_diagnostics(shared_macs: &[String]) -> OfflineReport {
    let fp = collect_hardware_fingerprint(shared_macs);
    let executor = ToolExecutor::new(shared_macs.to_vec());

    let mut sections = Vec::new();
    for (idx, tool_name) in builtin_tool_names().iter().enumerate() {
        let tc_id = format!("offline_{idx}_{tool_name}");
        let res = executor.execute_builtin(&tc_id, tool_name, 60, None).await;
        let body = if !res.stdout.trim().is_empty() {
            res.stdout.trim().to_string()
        } else {
            serde_json::to_string_pretty(&res.data).unwrap_or_default()
        };
        sections.push(format!(
            "## {tool_name} ({:?})\n\n```text\n{body}\n```\n",
            res.status
        ));
    }

    let now = Utc::now().to_rfc3339();
    let markdown = format!(
        "# AGY Serviser v2 — Offline Dijagnostički Izveštaj\n\n\
         - **Datum (UTC):** {now}\n\
         - **Uređaj (hint):** `{}`\n\
         - **Proizvođač / Model:** {} {}\n\
         - **Serijski broj:** `{}` (generički: {})\n\
         - **CPU / RAM:** {} | {:.1} GB\n\
         - **OS:** {}\n\n\
         > Napomena: Režim bez LAN mreže (nema AI analize niti upisa na ServiceHub).\n\n\
         ---\n\n{}",
        fp.device_tag_hint,
        fp.manufacturer,
        fp.model,
        fp.serial_number,
        fp.is_generic_serial,
        fp.cpu,
        fp.ram_gb,
        fp.os_version,
        sections.join("\n")
    );

    OfflineReport {
        markdown,
        device_tag_hint: fp.device_tag_hint,
    }
}

/// Eksplicitno snimanje offline izveštaja na putanju koju je serviser zatražio.
pub fn write_offline_export(report: &OfflineReport, dest: &Path) -> Result<()> {
    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    std::fs::write(dest, &report.markdown)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn offline_report_generates_in_memory_without_disk_writes() {
        let report = run_offline_diagnostics(&[]).await;
        assert!(report.markdown.contains("Offline Dijagnostički Izveštaj"));
        assert!(report.markdown.contains("## device_info"));
        assert!(report.markdown.contains("## disk_health"));
        assert!(!report.device_tag_hint.is_empty());
    }
}
