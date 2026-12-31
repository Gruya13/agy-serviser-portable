use std::sync::OnceLock;

use regex::Regex;

/// Ishod determinističke bezbednosne provere komande (`SEC-05`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SafetyVerdict {
    /// Komanda je strogo zabranjena — nikada se ne izvršava ni uz odobrenje servisera.
    HardBlocked(String),
    /// Komanda nije na hard-block listi, ali `run_command` UVEK zahteva eksplicitno odobrenje.
    RequiresApproval,
}

struct BlockRule {
    regex: Regex,
    reason: &'static str,
}

fn compiled_rules() -> &'static Vec<BlockRule> {
    static RULES: OnceLock<Vec<BlockRule>> = OnceLock::new();
    RULES.get_or_init(|| {
        let defs: &[(&str, &str)] = &[
            (
                r"(?i)(^|[;&|\s])format(\.com|\.exe)?\s+([a-z]:|/fs:|/q|/x|/y)",
                "Formatiranje diska ili particije je zabranjeno.",
            ),
            (
                r"(?i)\bdiskpart(\.exe)?\b",
                "diskpart je zabranjen zbog rizika gubitka particija/podataka.",
            ),
            (
                r"(?i)\b(clear-disk|remove-partition|initialize-disk|format-volume)\b",
                "Destruktivna PowerShell operacija nad diskom/particijom je zabranjena.",
            ),
            (
                r"(?i)\bcipher(\.exe)?\b.*\s/w\b",
                "Brisanje slobodnog prostora (cipher /w) je zabranjeno.",
            ),
            (
                r"(?i)\bbcdedit(\.exe)?\b.*\s/(delete|deletevalue)\b",
                "Destruktivna izmena boot konfiguracije (bcdedit) je zabranjena.",
            ),
            (
                r"(?i)\breg(\.exe)?\s+delete\b",
                "Brisanje Registry ključeva (reg delete) je zabranjeno.",
            ),
            (
                r"(?i)\b(rd|rmdir)(\.exe)?\b.*\s/s\b",
                "Rekurzivno brisanje direktorijuma (rd/rmdir /s) je zabranjeno.",
            ),
            (
                r"(?i)\bdel(\.exe)?\b.*\s/f\b.*\s/s\b|\bdel(\.exe)?\b.*\s/s\b.*\s/f\b",
                "Prisilno rekurzivno brisanje fajlova (del /f /s) je zabranjeno.",
            ),
            (
                r"(?i)\bremove-item\b.*-(recurse|r)\b.*(c:\\windows|c:\\users|hklm:\\system|hkcu:\\software\\microsoft)",
                "Rekurzivno brisanje kritičnih sistemskih ili korisničkih putanja je zabranjeno.",
            ),
            (
                r"(?i)\bset-mppreference\b.*-disablerealtimemonitoring\s+(\$true|1|true)\b",
                "Isključivanje Windows Defender zaštite je zabranjeno.",
            ),
            (
                r"(?i)\bvssadmin(\.exe)?\s+delete\s+shadows\b|\bwbadmin(\.exe)?\s+delete\b",
                "Brisanje Volume Shadow / backup kopija je zabranjeno.",
            ),
            (
                r"(?i)\brm\s+-[a-z]*r[a-z]*f[a-z]*\s+(/($|\s)|/etc|/usr|/var|/home|~)",
                "Rekurzivno brisanje sistemskih ili korisničkih direktorijuma je zabranjeno.",
            ),
            (
                r"(?i)(powershell|pwsh)(\.exe)?\b.*\s-(enc|encodedcommand)\b",
                "Izvršavanje enkriptovanih/base64 PowerShell komandi je zabranjeno.",
            ),
        ];

        defs.iter()
            .map(|(pat, reason)| BlockRule {
                regex: Regex::new(pat).expect("valid safety regex"),
                reason,
            })
            .collect()
    })
}

/// Deterministički proverava komandu pre prikaza odobrenja **i** ponovo pre samog izvršavanja.
pub fn check_command_safety(command: &str) -> SafetyVerdict {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return SafetyVerdict::HardBlocked("Prazna komanda nije dozvoljena.".to_string());
    }
    for rule in compiled_rules() {
        if rule.regex.is_match(trimmed) {
            return SafetyVerdict::HardBlocked(rule.reason.to_string());
        }
    }
    SafetyVerdict::RequiresApproval
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hard_blocks_all_destructive_commands() {
        let blocked = [
            "format C: /fs:NTFS /q",
            "diskpart",
            "echo clean | diskpart.exe",
            "Clear-Disk -Number 1 -RemoveData",
            "Remove-Partition -DiskNumber 0 -PartitionNumber 2",
            "cipher /w:C:\\",
            "bcdedit /delete {default}",
            "bcdedit /deletevalue {current} safeboot",
            "reg delete HKLM\\SOFTWARE\\Test /f",
            "rd /s /q C:\\Users\\Klijent",
            "rmdir /s C:\\Windows\\Temp",
            "del /f /s /q C:\\Users\\Klijent\\Desktop",
            "Remove-Item -Recurse -Force C:\\Users\\Klijent",
            "Set-MpPreference -DisableRealtimeMonitoring $true",
            "vssadmin delete shadows /all",
            "powershell -enc SQBFAFgA",
            "rm -rf /",
        ];
        for cmd in blocked {
            assert!(
                matches!(check_command_safety(cmd), SafetyVerdict::HardBlocked(_)),
                "Expected HardBlocked for: {cmd}"
            );
        }
    }

    #[test]
    fn safe_diagnostic_commands_still_require_approval() {
        let allowed = [
            "Get-NetAdapterAdvancedProperty -Name 'Wi-Fi'",
            "Get-WinEvent -LogName System -MaxEvents 10",
            "ipconfig /all",
            "powercfg /batteryreport",
        ];
        for cmd in allowed {
            assert_eq!(
                check_command_safety(cmd),
                SafetyVerdict::RequiresApproval,
                "Expected RequiresApproval for: {cmd}"
            );
        }
    }
}
