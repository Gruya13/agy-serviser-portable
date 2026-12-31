use serde_json::{Value, json};

use crate::hardware::collect_hardware_fingerprint;

// Ugrađene read-only v1 dijagnostičke skripte (nula upisa na USB za Fazu 1).
pub const SCRIPT_DEVICE_INFO_REF: &str = include_str!("../../../../scripts/Get-DeviceInfo.ps1");
pub const SCRIPT_DISK_HEALTH: &str = include_str!("../../../../scripts/Get-DiskHealth.ps1");
pub const SCRIPT_EVENT_LOG_TRIAGE: &str =
    include_str!("../../../../scripts/Get-EventLogTriage.ps1");
pub const SCRIPT_MINIDUMP_REPORT: &str =
    include_str!("../../../../scripts/Get-MinidumpReport.ps1");
pub const SCRIPT_SYSTEM_INTEGRITY: &str =
    include_str!("../../../../scripts/Test-SystemIntegrity.ps1");
pub const SCRIPT_AUTORUNS_SCAN: &str =
    include_str!("../../../../scripts/Find-SuspiciousAutoruns.ps1");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinTool {
    DeviceInfo,
    DiskHealth,
    EventLogTriage,
    MinidumpReport,
    SystemIntegrity,
    AutorunsScan,
}

impl BuiltinTool {
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim() {
            "device_info" => Some(Self::DeviceInfo),
            "disk_health" => Some(Self::DiskHealth),
            "event_log_triage" => Some(Self::EventLogTriage),
            "minidump_report" => Some(Self::MinidumpReport),
            "system_integrity" => Some(Self::SystemIntegrity),
            "autoruns_scan" => Some(Self::AutorunsScan),
            _ => None,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::DeviceInfo => "device_info",
            Self::DiskHealth => "disk_health",
            Self::EventLogTriage => "event_log_triage",
            Self::MinidumpReport => "minidump_report",
            Self::SystemIntegrity => "system_integrity",
            Self::AutorunsScan => "autoruns_scan",
        }
    }

    pub fn embedded_script(&self) -> &'static str {
        match self {
            Self::DeviceInfo => SCRIPT_DEVICE_INFO_REF,
            Self::DiskHealth => SCRIPT_DISK_HEALTH,
            Self::EventLogTriage => SCRIPT_EVENT_LOG_TRIAGE,
            Self::MinidumpReport => SCRIPT_MINIDUMP_REPORT,
            Self::SystemIntegrity => SCRIPT_SYSTEM_INTEGRITY,
            Self::AutorunsScan => SCRIPT_AUTORUNS_SCAN,
        }
    }
}

/// Čisto in-memory izvršavanje `device_info` (nula pisanja na USB, `SEC-02`).
pub fn run_device_info_in_memory(shared_macs: &[String]) -> Value {
    let fp = collect_hardware_fingerprint(shared_macs);
    json!({
        "hardware_fingerprint": fp
    })
}

/// Opis dostupnih alata za offline izveštaj i testove.
pub fn builtin_tool_names() -> &'static [&'static str] {
    &[
        "device_info",
        "disk_health",
        "event_log_triage",
        "minidump_report",
        "system_integrity",
        "autoruns_scan",
    ]
}
