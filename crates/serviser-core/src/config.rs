use std::collections::BTreeMap;
use std::path::Path;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};

/// Aktivni kanal ServiceHub servera (`production` ili `staging`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    #[default]
    Production,
    Staging,
}

impl Channel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Channel::Production => "production",
            Channel::Staging => "staging",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Channel::Production => "PROD",
            Channel::Staging => "STAGING",
        }
    }

    pub fn default_discovery_port(&self) -> u16 {
        match self {
            Channel::Production => 8888,
            Channel::Staging => 8889,
        }
    }

    pub fn default_static_url(&self) -> &'static str {
        match self {
            Channel::Production => "http://192.168.170.254:8080",
            Channel::Staging => "http://192.168.170.254:8081",
        }
    }
}

impl std::fmt::Display for Channel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Channel {
    type Err = CoreError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "production" | "prod" => Ok(Channel::Production),
            "staging" | "beta" => Ok(Channel::Staging),
            other => Err(CoreError::Config(format!(
                "Nepoznat kanal '{other}'. Dozvoljeni su 'production' ili 'staging'."
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelConfig {
    pub discovery_port: u16,
    pub static_url: String,
}

impl ChannelConfig {
    pub fn for_channel(channel: Channel) -> Self {
        Self {
            discovery_port: channel.default_discovery_port(),
            static_url: channel.default_static_url().to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct V2Config {
    #[serde(default)]
    pub channel: Channel,

    #[serde(default = "default_true")]
    pub auto_discovery: bool,

    #[serde(default)]
    pub shared_macs: Vec<String>,

    #[serde(default = "default_channels")]
    pub channels: BTreeMap<String, ChannelConfig>,
}

fn default_true() -> bool {
    true
}

fn default_channels() -> BTreeMap<String, ChannelConfig> {
    let mut map = BTreeMap::new();
    map.insert(
        "production".to_string(),
        ChannelConfig::for_channel(Channel::Production),
    );
    map.insert(
        "staging".to_string(),
        ChannelConfig::for_channel(Channel::Staging),
    );
    map
}

impl Default for V2Config {
    fn default() -> Self {
        Self {
            channel: Channel::Production,
            auto_discovery: true,
            shared_macs: Vec::new(),
            channels: default_channels(),
        }
    }
}

impl V2Config {
    pub fn active_channel_config(&self, override_channel: Option<Channel>) -> (Channel, ChannelConfig) {
        let ch = override_channel.unwrap_or(self.channel);
        let cfg = self
            .channels
            .get(ch.as_str())
            .cloned()
            .unwrap_or_else(|| ChannelConfig::for_channel(ch));
        (
            ch,
            ChannelConfig {
                discovery_port: cfg.discovery_port,
                static_url: cfg.static_url.trim_end_matches('/').to_string(),
            },
        )
    }

    /// Učitava i validira javnu TOML konfiguraciju uz strogu Zero-Secret proveru.
    pub fn from_toml_str(raw: &str) -> Result<Self> {
        let value: toml::Value =
            toml::from_str(raw).map_err(|e| CoreError::Config(format!("Neispravan TOML: {e}")))?;

        reject_forbidden_secret_keys(&value, "")?;

        let cfg: V2Config = value
            .try_into()
            .map_err(|e| CoreError::Config(format!("Neispravna struktura konfiguracije: {e}")))?;
        Ok(cfg)
    }

    /// Učitava konfiguraciju sa diska; ako fajl nije prosleđen i podrazumevani ne postoji,
    /// vraća ugrađene javne podrazumevane vrednosti (bez upisa na USB).
    pub fn load_from_path(path: Option<&Path>) -> Result<Self> {
        if let Some(p) = path {
            let raw = std::fs::read_to_string(p)
                .map_err(|e| CoreError::Config(format!("Nije moguće pročitati '{}': {e}", p.display())))?;
            return Self::from_toml_str(&raw);
        }

        let default_path = Path::new("config.toml");
        if default_path.is_file() {
            let raw = std::fs::read_to_string(default_path)?;
            return Self::from_toml_str(&raw);
        }

        Ok(Self::default())
    }
}

const FORBIDDEN_SECRET_KEYS: &[&str] = &[
    "client_token",
    "session_token",
    "api_key",
    "apikey",
    "password",
    "passwd",
    "oauth_token",
    "refresh_token",
    "access_token",
    "secret",
    "secrets",
    "private_key",
    "gemini_api_key",
    "openai_api_key",
];

fn reject_forbidden_secret_keys(value: &toml::Value, prefix: &str) -> Result<()> {
    match value {
        toml::Value::Table(tbl) => {
            for (k, v) in tbl {
                let norm = k.trim().to_ascii_lowercase();
                let full_key = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                if FORBIDDEN_SECRET_KEYS.contains(&norm.as_str()) {
                    return Err(CoreError::SecretInConfig(format!(
                        "Pronađeno zabranjeno polje '{full_key}'. v2 USB konfiguracija mora biti Zero-Secret."
                    )));
                }
                reject_forbidden_secret_keys(v, &full_key)?;
            }
        }
        toml::Value::Array(arr) => {
            for (idx, item) in arr.iter().enumerate() {
                reject_forbidden_secret_keys(item, &format!("{prefix}[{idx}]"))?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_public_example_config() {
        let raw = include_str!("../../../config/v2.example.toml");
        let cfg = V2Config::from_toml_str(raw).expect("valid zero-secret config");
        assert_eq!(cfg.channel, Channel::Production);
        assert!(cfg.auto_discovery);
        let (ch, ch_cfg) = cfg.active_channel_config(Some(Channel::Staging));
        assert_eq!(ch, Channel::Staging);
        assert_eq!(ch_cfg.discovery_port, 8889);
        assert_eq!(ch_cfg.static_url, "http://192.168.170.254:8081");
    }

    #[test]
    fn rejects_secret_fields_in_config() {
        let samples = [
            "client_token = \"abc\"",
            "[channels.production]\napi_key = \"sk-123\"",
            "password = \"tajna\"",
            "oauth_token = \"ya29.xxx\"",
            "[auth]\nsecret = \"xyz\"",
        ];
        for raw in samples {
            let err = V2Config::from_toml_str(raw).expect_err("must reject secret field");
            assert!(matches!(err, CoreError::SecretInConfig(_)));
        }
    }

    #[test]
    fn channel_parsing_works() {
        assert_eq!("production".parse::<Channel>().unwrap(), Channel::Production);
        assert_eq!("STAGING".parse::<Channel>().unwrap(), Channel::Staging);
        assert!("dev".parse::<Channel>().is_err());
    }
}
