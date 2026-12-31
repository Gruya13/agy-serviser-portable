use std::collections::BTreeSet;

#[cfg(target_os = "windows")]
use serde_json::Value;

#[cfg(target_os = "windows")]
use crate::protocol::DiskFingerprint;
use crate::protocol::HardwareFingerprint;

/// Poznati generički `SMBIOS UUID` placeholderi (`TK-002` zaštita).
const GENERIC_SMBIOS_UUIDS: &[&str] = &[
    "00000000-0000-0000-0000-000000000000",
    "FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF",
    "03000200-0400-0500-0006-000700080009",
    "00020003-0004-0005-0006-000700080009",
    "11111111-1111-1111-1111-111111111111",
    "01020304-0506-0708-090A-0B0C0D0E0F10",
];

/// Prefiksi poznatih virtuelnih mrežnih adaptera koji se izbacuju iz `mac_addresses`.
const VIRTUAL_MAC_PREFIXES: &[&str] = &[
    "00:05:69", // VMware
    "00:0C:29", // VMware
    "00:1C:14", // VMware
    "00:50:56", // VMware
    "08:00:27", // VirtualBox
    "0A:00:27", // VirtualBox Host-Only
    "00:15:5D", // Hyper-V
    "00:16:3E", // Xen
    "52:54:00", // QEMU/KVM
    "02:42:",   // Docker
];

/// Proverava da li je serijski broj generički / placeholder (usklađeno sa `Get-DeviceInfo.ps1` i `TK-002`).
pub fn is_generic_serial(raw: &str) -> bool {
    let clean = raw.trim().to_ascii_lowercase();
    if clean.is_empty() || clean.len() < 3 {
        return true;
    }
    let patterns = [
        "default",
        "to be filled",
        "none",
        "o.e.m",
        "oem",
        "000000",
        "system serial",
        "chassis serial",
        "base board serial",
        "not applicable",
        "not specified",
        "unknown",
        "invalid",
        "n/a",
        "xxxxxxxx",
    ];
    if patterns.iter().any(|p| clean.contains(p)) {
        return true;
    }
    // Odbaci nizove sastavljene isključivo od istog karaktera (npr. "00000000", "FFFFFFFF")
    let alnum: Vec<char> = clean.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if alnum.is_empty() || alnum.iter().all(|c| *c == alnum[0]) {
        return true;
    }
    false
}

/// Validira i normalizuje `SMBIOS UUID`; vraća `None` za generičke/placeholder vrednosti (`TK-002`).
pub fn sanitize_smbios_uuid(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim().to_ascii_uppercase();
    if s.is_empty() {
        return None;
    }
    if GENERIC_SMBIOS_UUIDS.iter().any(|g| *g == s) {
        return None;
    }
    let hex_only: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex_only.len() != 32 {
        return None;
    }
    let first = hex_only.as_bytes()[0];
    if hex_only.bytes().all(|b| b == first) {
        return None;
    }
    Some(s)
}

/// Normalizuje MAC adresu u format `AA:BB:CC:DD:EE:FF`.
pub fn normalize_mac(raw: &str) -> Option<String> {
    let hex: String = raw
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .collect::<String>()
        .to_ascii_uppercase();
    if hex.len() != 12 || hex == "000000000000" || hex == "FFFFFFFFFFFF" {
        return None;
    }
    let parts: Vec<&str> = (0..12).step_by(2).map(|i| &hex[i..i + 2]).collect();
    Some(parts.join(":"))
}

/// Filtrira fizičke MAC adrese i isključuje virtuelne adaptere i poznate deljene radioničke (`shared_mac`).
pub fn filter_physical_macs(raw_macs: &[String], shared_macs: &[String]) -> Vec<String> {
    let shared_set: BTreeSet<String> = shared_macs
        .iter()
        .filter_map(|m| normalize_mac(m))
        .collect();

    let mut out = BTreeSet::new();
    for raw in raw_macs {
        let Some(mac) = normalize_mac(raw) else {
            continue;
        };
        if shared_set.contains(&mac) {
            continue;
        }
        if VIRTUAL_MAC_PREFIXES.iter().any(|p| mac.starts_with(p)) {
            continue;
        }
        // Provera locally-administered bit-a za tipično nasumične virtuelne adaptere
        if let Ok(first_byte) = u8::from_str_radix(&mac[0..2], 16) {
            if first_byte & 0x01 != 0 {
                // Multicast adresa nije validan NIC MAC
                continue;
            }
        }
        out.insert(mac);
    }
    out.into_iter().collect()
}

/// Gradi bezbedan `device_tag_hint` u skladu sa v1 `Get-DeviceInfo.ps1` konvencijom.
pub fn build_device_tag_hint(
    manufacturer: &str,
    model: &str,
    serial: &str,
    smbios_uuid: Option<&str>,
) -> String {
    let clean_mfr = sanitize_tag_part(manufacturer, 15, "Generic");
    let clean_model = sanitize_tag_part(model, 20, "System");
    let serial_part = if !is_generic_serial(serial) {
        sanitize_tag_part(serial, 20, "UNKNOWN")
    } else if let Some(uuid) = smbios_uuid {
        let hex: String = uuid.chars().filter(|c| c.is_ascii_hexdigit()).collect();
        let suffix = if hex.len() >= 8 {
            &hex[hex.len() - 8..]
        } else {
            &hex
        };
        format!("UUID-{suffix}")
    } else {
        "GENERIC".to_string()
    };
    format!("{clean_mfr}_{clean_model}_{serial_part}")
}

fn sanitize_tag_part(raw: &str, max_len: usize, fallback: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let collapsed = cleaned
        .split('_')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("_");
    let base = if collapsed.is_empty() {
        fallback.to_string()
    } else {
        collapsed
    };
    base.chars()
        .take(max_len)
        .collect::<String>()
        .trim_matches('_')
        .to_string()
}

/// Pomoćna funkcija za zaštitu postojećeg validnog SN od prepisivanja placeholder vrednošću (`TK-002`).
pub fn preserve_valid_serial(existing: Option<&str>, incoming: &str) -> String {
    if !is_generic_serial(incoming) {
        return incoming.trim().to_string();
    }
    if let Some(prev) = existing {
        if !is_generic_serial(prev) {
            return prev.trim().to_string();
        }
    }
    incoming.trim().to_string()
}

/// Očitava `TK-002` hardverski otisak u memoriji (nula upisa na USB/disk, bez SN diska).
pub fn collect_hardware_fingerprint(shared_macs: &[String]) -> HardwareFingerprint {
    #[cfg(target_os = "windows")]
    {
        collect_windows_fingerprint(shared_macs)
    }
    #[cfg(not(target_os = "windows"))]
    {
        collect_linux_fingerprint(shared_macs)
    }
}

#[cfg(target_os = "windows")]
fn collect_windows_fingerprint(shared_macs: &[String]) -> HardwareFingerprint {
    let ps_script = r#"
$ErrorActionPreference = 'SilentlyContinue'
$bios = Get-CimInstance Win32_Bios
$cs = Get-CimInstance Win32_ComputerSystem
$csp = Get-CimInstance Win32_ComputerSystemProduct
$bb = Get-CimInstance Win32_BaseBoard
$cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
$os = Get-CimInstance Win32_OperatingSystem
$gpus = @(Get-CimInstance Win32_VideoController | ForEach-Object { $_.Name } | Where-Object { $_ })
$bat = Get-CimInstance Win32_Battery | Select-Object -First 1
$disks = @(Get-CimInstance Win32_DiskDrive | ForEach-Object {
    @{
        model = if ($_.Model) { $_.Model.Trim() } else { 'Unknown Disk' }
        bus = if ($_.InterfaceType) { $_.InterfaceType.Trim() } else { 'Unknown' }
        size_gb = if ($_.Size) { [uint64][math]::Round($_.Size / 1GB, 0) } else { 0 }
    }
})
$macs = @(Get-CimInstance Win32_NetworkAdapterConfiguration | Where-Object { $_.IPEnabled -and $_.MACAddress } | ForEach-Object { $_.MACAddress })
$obj = @{
    manufacturer = if ($cs.Manufacturer) { $cs.Manufacturer.Trim() } else { 'Generic' }
    model = if ($cs.Model) { $cs.Model.Trim() } else { 'System' }
    serial_number = if ($bios.SerialNumber) { $bios.SerialNumber.Trim() } else { '' }
    smbios_uuid = if ($csp.UUID) { $csp.UUID.Trim() } else { $null }
    baseboard_serial = if ($bb.SerialNumber) { $bb.SerialNumber.Trim() } else { $null }
    baseboard_product = if ($bb.Product) { $bb.Product.Trim() } else { $null }
    bios_version = if ($bios.SMBIOSBIOSVersion) { $bios.SMBIOSBIOSVersion.Trim() } else { $null }
    cpu = if ($cpu.Name) { $cpu.Name.Trim() } else { 'N/A' }
    ram_gb = if ($cs.TotalPhysicalMemory) { [math]::Round($cs.TotalPhysicalMemory / 1GB, 1) } else { 0.0 }
    gpu = if ($gpus.Count -gt 0) { ($gpus -join ', ') } else { $null }
    battery = if ($bat) { "$($bat.Name) ($($bat.EstimatedChargeRemaining)%)" } else { $null }
    os_version = if ($os.Caption) { "$($os.Caption) ($($os.BuildNumber))" } else { 'Windows' }
    disks = $disks
    mac_addresses = $macs
}
$obj | ConvertTo-Json -Depth 4 -Compress
"#;

    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", ps_script])
        .output();

    if let Ok(out) = output {
        if out.status.success() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            if let Ok(val) = serde_json::from_str::<Value>(stdout.trim()) {
                return fingerprint_from_value(&val, shared_macs);
            }
        }
    }

    fallback_fingerprint(shared_macs)
}

#[cfg(not(target_os = "windows"))]
fn collect_linux_fingerprint(shared_macs: &[String]) -> HardwareFingerprint {
    let read_dmi = |name: &str| -> Option<String> {
        std::fs::read_to_string(format!("/sys/class/dmi/id/{name}"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };

    let manufacturer = read_dmi("sys_vendor").unwrap_or_else(|| "Generic".to_string());
    let model = read_dmi("product_name").unwrap_or_else(|| "Linux Host".to_string());
    let serial_number = read_dmi("product_serial").unwrap_or_default();
    let generic_sn = is_generic_serial(&serial_number);
    let smbios_uuid = sanitize_smbios_uuid(read_dmi("product_uuid").as_deref());
    let baseboard_serial = read_dmi("board_serial").filter(|s| !is_generic_serial(s));
    let baseboard_product = read_dmi("board_name");
    let bios_version = read_dmi("bios_version");

    let cpu = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|txt| {
            txt.lines()
                .find(|l| l.starts_with("model name"))
                .and_then(|l| l.split(':').nth(1))
                .map(|v| v.trim().to_string())
        })
        .unwrap_or_else(|| "N/A".to_string());

    let ram_gb = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|txt| {
            txt.lines()
                .find(|l| l.starts_with("MemTotal:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|kb| kb.parse::<f64>().ok())
                .map(|kb| ((kb / (1024.0 * 1024.0)) * 10.0).round() / 10.0)
        })
        .unwrap_or(0.0);

    let os_version = std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|txt| {
            txt.lines()
                .find(|l| l.starts_with("PRETTY_NAME="))
                .map(|l| l.trim_start_matches("PRETTY_NAME=").trim_matches('"').to_string())
        })
        .unwrap_or_else(|| std::env::consts::OS.to_string());

    let mut raw_macs = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/sys/class/net") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name == "lo" {
                continue;
            }
            if let Ok(addr) = std::fs::read_to_string(entry.path().join("address")) {
                raw_macs.push(addr.trim().to_string());
            }
        }
    }

    let mac_addresses = filter_physical_macs(&raw_macs, shared_macs);
    let device_tag_hint =
        build_device_tag_hint(&manufacturer, &model, &serial_number, smbios_uuid.as_deref());

    HardwareFingerprint {
        manufacturer,
        model,
        device_tag_hint,
        serial_number,
        is_generic_serial: generic_sn,
        smbios_uuid,
        baseboard_serial,
        baseboard_product,
        bios_version,
        cpu,
        ram_gb,
        gpu: None,
        battery: None,
        os_version,
        disks: Vec::new(),
        mac_addresses,
    }
}

#[cfg(target_os = "windows")]
fn fingerprint_from_value(val: &Value, shared_macs: &[String]) -> HardwareFingerprint {
    let s = |k: &str| val.get(k).and_then(Value::as_str).map(|x| x.trim().to_string());
    let manufacturer = s("manufacturer").unwrap_or_else(|| "Generic".to_string());
    let model = s("model").unwrap_or_else(|| "System".to_string());
    let serial_number = s("serial_number").unwrap_or_default();
    let generic_sn = is_generic_serial(&serial_number);
    let smbios_uuid = sanitize_smbios_uuid(s("smbios_uuid").as_deref());
    let baseboard_serial = s("baseboard_serial").filter(|v| !is_generic_serial(v));
    let baseboard_product = s("baseboard_product");
    let bios_version = s("bios_version");
    let cpu = s("cpu").unwrap_or_else(|| "N/A".to_string());
    let ram_gb = val.get("ram_gb").and_then(Value::as_f64).unwrap_or(0.0);
    let gpu = s("gpu");
    let battery = s("battery");
    let os_version = s("os_version").unwrap_or_else(|| "Windows".to_string());

    let disks = val
        .get("disks")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|d| DiskFingerprint {
                    model: d
                        .get("model")
                        .and_then(Value::as_str)
                        .unwrap_or("Unknown")
                        .to_string(),
                    bus: d
                        .get("bus")
                        .and_then(Value::as_str)
                        .unwrap_or("Unknown")
                        .to_string(),
                    size_gb: d.get("size_gb").and_then(Value::as_u64).unwrap_or(0),
                })
                .collect()
        })
        .unwrap_or_default();

    let raw_macs = val
        .get("mac_addresses")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mac_addresses = filter_physical_macs(&raw_macs, shared_macs);

    let device_tag_hint =
        build_device_tag_hint(&manufacturer, &model, &serial_number, smbios_uuid.as_deref());

    HardwareFingerprint {
        manufacturer,
        model,
        device_tag_hint,
        serial_number,
        is_generic_serial: generic_sn,
        smbios_uuid,
        baseboard_serial,
        baseboard_product,
        bios_version,
        cpu,
        ram_gb,
        gpu,
        battery,
        os_version,
        disks,
        mac_addresses,
    }
}

#[cfg(target_os = "windows")]
fn fallback_fingerprint(_shared_macs: &[String]) -> HardwareFingerprint {
    HardwareFingerprint {
        manufacturer: "Generic".to_string(),
        model: "Windows Host".to_string(),
        device_tag_hint: "Generic_Windows_Host_GENERIC".to_string(),
        serial_number: String::new(),
        is_generic_serial: true,
        smbios_uuid: None,
        baseboard_serial: None,
        baseboard_product: None,
        bios_version: None,
        cpu: "N/A".to_string(),
        ram_gb: 0.0,
        gpu: None,
        battery: None,
        os_version: "Windows".to_string(),
        disks: Vec::new(),
        mac_addresses: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_generic_serial_placeholders() {
        for bad in [
            "",
            "  ",
            "To be filled by O.E.M.",
            "Default string",
            "None",
            "0000000000",
            "FFFFFFFF",
            "System Serial Number",
            "UNKNOWN",
            "N/A",
        ] {
            assert!(is_generic_serial(bad), "Should reject placeholder: {bad}");
        }
        assert!(!is_generic_serial("PF3X1234"));
        assert!(!is_generic_serial("8G7X123"));
    }

    #[test]
    fn rejects_generic_smbios_uuids() {
        assert!(sanitize_smbios_uuid(Some("00000000-0000-0000-0000-000000000000")).is_none());
        assert!(sanitize_smbios_uuid(Some("FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF")).is_none());
        assert!(sanitize_smbios_uuid(Some("03000200-0400-0500-0006-000700080009")).is_none());
        assert!(sanitize_smbios_uuid(Some("not-a-uuid")).is_none());
        assert_eq!(
            sanitize_smbios_uuid(Some("4c4c4544-0047-3710-8058-b8c04f313233")),
            Some("4C4C4544-0047-3710-8058-B8C04F313233".to_string())
        );
    }

    #[test]
    fn filters_virtual_and_shared_macs() {
        let raw = vec![
            "00:50:56:AA:BB:CC".to_string(), // VMware
            "AA-BB-CC-DD-EE-01".to_string(), // shared workshop adapter
            "10:20:30:40:50:60".to_string(), // valid physical NIC
            "08:00:27:11:22:33".to_string(), // VirtualBox
        ];
        let shared = vec!["AA:BB:CC:DD:EE:01".to_string()];
        let filtered = filter_physical_macs(&raw, &shared);
        assert_eq!(filtered, vec!["10:20:30:40:50:60".to_string()]);
    }

    #[test]
    fn preserves_valid_serial_against_placeholder() {
        assert_eq!(
            preserve_valid_serial(Some("PF3X1234"), "To be filled by O.E.M."),
            "PF3X1234"
        );
        assert_eq!(
            preserve_valid_serial(Some("Default string"), "PF3X1234"),
            "PF3X1234"
        );
    }

    #[test]
    fn tag_hint_uses_uuid_suffix_for_generic_serial() {
        let hint = build_device_tag_hint(
            "ASUS",
            "System Product Name",
            "To be filled by O.E.M.",
            Some("4C4C4544-0047-3710-8058-B8C04F313233"),
        );
        assert_eq!(hint, "ASUS_System_Product_Name_UUID-4F313233");
    }
}
