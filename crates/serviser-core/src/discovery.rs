use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use regex::Regex;
use tokio::net::UdpSocket;
use tokio::time::timeout;

use crate::config::{Channel, ChannelConfig};

const DISCOVERY_QUERY: &[u8] = b"SERVIS_HUB_DISCOVER SERVIS_DISCOVER GWADT_DISCOVER";

/// Filtrira UDP odgovor tako da kanal `staging` prihvata isključivo `staging`,
/// a `production` odbija `staging` ponude (1:1 sa v1 bezbednosnim pravilom).
pub fn filter_udp_offer(resp_text: &str, sender_ip: IpAddr, expected_channel: Channel) -> Option<String> {
    let text = resp_text.trim();
    let mut offer_env = String::new();
    let mut candidate_url: Option<String> = None;

    if let Ok(obj) = serde_json::from_str::<serde_json::Value>(text) {
        if let Some(map) = obj.as_object() {
            if let Some(env_val) = map
                .get("environment")
                .or_else(|| map.get("env"))
                .and_then(|v| v.as_str())
            {
                offer_env = env_val.trim().to_ascii_lowercase();
            }

            if let Some(url) = map.get("url").and_then(|v| v.as_str()) {
                candidate_url = Some(url.to_string());
            } else if let Some(port) = map.get("port").and_then(|v| v.as_u64()) {
                let host_ip = map
                    .get("ip")
                    .or_else(|| map.get("host"))
                    .and_then(|v| v.as_str())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| sender_ip.to_string());
                candidate_url = Some(format!("http://{host_ip}:{port}"));
            }
        }
    }

    if offer_env.is_empty() {
        let re_env = Regex::new(r"(?i)\benv=([a-z0-9_-]+)").ok()?;
        if let Some(caps) = re_env.captures(text) {
            offer_env = caps[1].trim().to_ascii_lowercase();
        }
    }

    if candidate_url.is_none() {
        let re_port = Regex::new(r"(?i)\bport=(\d+)").ok()?;
        if let Some(caps) = re_port.captures(text) {
            candidate_url = Some(format!("http://{sender_ip}:{}", &caps[1]));
        }
    }

    let url = candidate_url?;
    match expected_channel {
        Channel::Staging if offer_env != "staging" => None,
        Channel::Production if offer_env == "staging" => None,
        _ => Some(url.trim_end_matches('/').to_string()),
    }
}

/// Pokušava LAN UDP broadcast discovery na portu izabranog kanala (i opcioni unicast ka static hostu
/// radi podrške za rutirane radioničke VLAN mreže).
pub async fn discover_hub_udp(
    channel: Channel,
    port: u16,
    wait: Duration,
    unicast_hint: Option<IpAddr>,
) -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").await.ok()?;
    socket.set_broadcast(true).ok()?;

    let broadcast = SocketAddr::from(([255, 255, 255, 255], port));
    let _ = socket.send_to(DISCOVERY_QUERY, broadcast).await;

    if let Some(ip) = unicast_hint {
        let _ = socket.send_to(DISCOVERY_QUERY, SocketAddr::new(ip, port)).await;
    }

    let mut buf = [0u8; 2048];
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return None;
        }
        match timeout(remaining, socket.recv_from(&mut buf)).await {
            Ok(Ok((len, src))) => {
                let text = String::from_utf8_lossy(&buf[..len]);
                if let Some(url) = filter_udp_offer(&text, src.ip(), channel) {
                    return Some(url);
                }
            }
            _ => return None,
        }
    }
}

/// Određuje URL ServiceHub-a: eksplicitni URL -> UDP discovery -> statički LAN fallback.
pub async fn resolve_hub_url(
    explicit_url: Option<&str>,
    auto_discovery: bool,
    channel: Channel,
    channel_cfg: &ChannelConfig,
) -> (String, &'static str) {
    if let Some(url) = explicit_url {
        let trimmed = url.trim().trim_end_matches('/');
        if !trimmed.is_empty() {
            return (trimmed.to_string(), "explicit");
        }
    }

    if auto_discovery {
        let unicast_hint = extract_ip_from_url(&channel_cfg.static_url);
        if let Some(discovered) = discover_hub_udp(
            channel,
            channel_cfg.discovery_port,
            Duration::from_millis(1200),
            unicast_hint,
        )
        .await
        {
            return (discovered, "udp_discovery");
        }
    }

    (channel_cfg.static_url.trim_end_matches('/').to_string(), "static_fallback")
}

fn extract_ip_from_url(url: &str) -> Option<IpAddr> {
    let without_scheme = url
        .trim()
        .strip_prefix("http://")
        .or_else(|| url.trim().strip_prefix("https://"))?;
    let host_port = without_scheme.split('/').next()?;
    let host = host_port.split(':').next()?;
    host.parse::<IpAddr>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn staging_rejects_production_and_unlabeled_offers() {
        let ip = IpAddr::V4(Ipv4Addr::new(192, 168, 170, 254));
        assert!(filter_udp_offer(r#"{"environment":"production","port":8080}"#, ip, Channel::Staging).is_none());
        assert!(filter_udp_offer(r#"{"port":8081}"#, ip, Channel::Staging).is_none());
        assert_eq!(
            filter_udp_offer(r#"{"environment":"staging","port":8081}"#, ip, Channel::Staging),
            Some("http://192.168.170.254:8081".to_string())
        );
    }

    #[test]
    fn production_rejects_staging_offers_and_accepts_legacy() {
        let ip = IpAddr::V4(Ipv4Addr::new(192, 168, 170, 254));
        assert!(filter_udp_offer(r#"{"environment":"staging","port":8081}"#, ip, Channel::Production).is_none());
        assert_eq!(
            filter_udp_offer(
                "GWADT_HUB_OFFER port=8081 name=WISService-Hub env=staging",
                ip,
                Channel::Staging
            ),
            Some("http://192.168.170.254:8081".to_string())
        );
        assert!(
            filter_udp_offer(
                "GWADT_HUB_OFFER port=8081 name=WISService-Hub env=staging",
                ip,
                Channel::Production
            )
            .is_none()
        );
        assert_eq!(
            filter_udp_offer("SERVIS_HUB port=8080 env=production", ip, Channel::Production),
            Some("http://192.168.170.254:8080".to_string())
        );
        assert_eq!(
            filter_udp_offer("SERVIS_HUB port=8080", ip, Channel::Production),
            Some("http://192.168.170.254:8080".to_string())
        );
    }
}
