use crate::error::ErrorCode;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr};
use url::{Host, Url};

/// Default transport resolution order (Group R, ticket #62):
/// reverse-WS companion first, then direct LAN, then Tailscale when configured.
pub fn default_transport_order() -> Vec<String> {
    vec![
        "reverse_ws".to_string(),
        "lan_direct".to_string(),
        "tailscale".to_string(),
    ]
}

fn default_mdns_enabled() -> bool {
    true
}

/// `[network]` table: configurable transport resolution and Tailscale target.
/// Every field is optional so configs written before this table was added keep
/// parsing unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkConfig {
    #[serde(default = "default_transport_order")]
    pub transport_order: Vec<String>,

    /// Optional Tailscale destination (IP or hostname). Tailscale is skipped
    /// by resolution when this is absent; no new error code is needed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailscale_ip: Option<String>,

    /// Whether `url = "auto"` performs LAN mDNS discovery (default `true`).
    #[serde(default = "default_mdns_enabled")]
    pub mdns_enabled: bool,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            transport_order: default_transport_order(),
            tailscale_ip: None,
            mdns_enabled: true,
        }
    }
}

/// A single device profile in the configuration file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
}

/// Hybrid TOML configuration schema for texure per docs/lld-server.md §2.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TexureConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,

    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_profile: Option<String>,

    #[serde(default)]
    pub profiles: HashMap<String, ProfileConfig>,

    /// Transport resolution settings. Missing `[network]` uses the documented
    /// default order, preserving backwards compatibility.
    #[serde(default)]
    pub network: NetworkConfig,
}

/// Final resolved device connection parameters ready for client dial.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDeviceConfig {
    pub url: String,
    pub token: String,
    pub timeout_secs: u64,
}

impl ResolvedDeviceConfig {
    /// Format base URL to guarantee no trailing slash.
    pub fn normalized_url(&self) -> &str {
        self.url.trim_end_matches('/')
    }
}

fn is_tailscale_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    // 100.64.0.0/10 CGNAT space reserved for Tailscale.
    octets[0] == 100 && (octets[1] & 0b1100_0000) == 64
}

fn is_allowed_lan_ipv4(ip: Ipv4Addr) -> bool {
    !ip.is_unspecified()
        && !ip.is_multicast()
        && !ip.is_broadcast()
        && (ip.is_loopback() || ip.is_private() || ip.is_link_local() || is_tailscale_ipv4(ip))
}

fn is_allowed_lan_ipv6(ip: Ipv6Addr) -> bool {
    if ip.is_unspecified() || ip.is_multicast() {
        return false;
    }
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return is_allowed_lan_ipv4(mapped);
    }
    let first = ip.segments()[0];
    let is_ula = (first & 0xfe00) == 0xfc00;
    let is_link_local = (first & 0xffc0) == 0xfe80;
    ip.is_loopback() || is_ula || is_link_local
}

fn is_loopback_host(host: &Host<&str>) -> bool {
    match host {
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => {
            ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
        Host::Domain(domain) => {
            let normalized = domain.trim_end_matches('.').to_ascii_lowercase();
            normalized == "localhost"
        }
    }
}

fn is_allowed_bridge_host(host: &Host<&str>) -> bool {
    match host {
        Host::Ipv4(ip) => is_allowed_lan_ipv4(*ip),
        Host::Ipv6(ip) => is_allowed_lan_ipv6(*ip),
        Host::Domain(domain) => {
            let normalized = domain.trim_end_matches('.').to_ascii_lowercase();
            normalized == "localhost"
                || (normalized.ends_with(".local") && normalized.len() > ".local".len())
                || (normalized.ends_with(".ts.net") && normalized.len() > ".ts.net".len())
        }
    }
}

/// Validate a direct in-app bridge URL before attaching bearer credentials (Guardrail G11).
///
/// Permits only `http://` / `https://` URLs with no embedded userinfo/fragments targeting
/// loopback, RFC1918 private LAN, link-local, ULA IPv6, `.local` mDNS, or Tailscale hosts.
pub fn validate_bridge_url(raw: &str) -> Result<Url, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("bridge URL must not be empty".to_string());
    }
    let parsed = Url::parse(trimmed)
        .map_err(|e| format!("invalid bridge URL: {e}; use http://<lan-ip>:8765"))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => {
            return Err(format!(
                "refusing bearer token on unsupported bridge scheme '{other}://'; direct bridge requires http:// on LAN (use wss:// reverse tunnel for remote)"
            ));
        }
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(
            "refusing bridge URL with embedded userinfo credentials (Guardrail G11)".to_string(),
        );
    }
    if parsed.fragment().is_some() {
        return Err("refusing bridge URL with fragment".to_string());
    }
    let host = parsed
        .host()
        .ok_or_else(|| "bridge URL is missing a valid host".to_string())?;
    if !is_allowed_bridge_host(&host) {
        return Err(format!(
            "refusing bearer token on non-LAN bridge host '{host}' (Guardrail G11: direct bridge is LAN/loopback/tailnet only; use wss:// reverse tunnel for remote)"
        ));
    }
    Ok(parsed)
}

/// Validate an outbound reverse-tunnel URL before attaching bearer credentials (Guardrail G11).
///
/// Requires `wss://` for any non-loopback target; permits plaintext `ws://` strictly on loopback
/// (`localhost`, `127.0.0.0/8`, `::1`) for local development and tests.
pub fn validate_tunnel_url(raw: &str) -> Result<Url, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("tunnel URL must not be empty".to_string());
    }
    let parsed = Url::parse(trimmed)
        .map_err(|e| format!("invalid tunnel URL: {e}; expected wss://<host>/tunnel"))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("refusing tunnel URL with embedded userinfo credentials".to_string());
    }
    if parsed.fragment().is_some() {
        return Err("refusing tunnel URL with fragment".to_string());
    }
    let host = parsed
        .host()
        .ok_or_else(|| "tunnel URL is missing a valid host".to_string())?;
    match parsed.scheme() {
        "wss" => Ok(parsed),
        "ws" if is_loopback_host(&host) => Ok(parsed),
        "ws" => Err(format!(
            "refusing bearer token over unencrypted ws:// to non-loopback host '{host}' (Guardrail G11: remote tunnel requires wss://)"
        )),
        other => Err(format!(
            "refusing bearer token on unsupported tunnel scheme '{other}://' (requires wss://)"
        )),
    }
}

impl TexureConfig {
    /// Resolve effective target device config using precedence order:
    /// 1. Environment variables (`TEXURE_URL`, `TEXURE_TOKEN`, `TEXURE_TIMEOUT`)
    /// 2. Active profile in `[profiles.<active_profile>]`
    /// 3. Top-level TOML keys (`url`, `token`, `timeout_secs`)
    pub fn resolve<F>(&self, get_env: F) -> Result<ResolvedDeviceConfig, ErrorCode>
    where
        F: Fn(&str) -> Option<String>,
    {
        let env_url = get_env("TEXURE_URL").filter(|s| !s.trim().is_empty());
        let env_token = get_env("TEXURE_TOKEN").filter(|s| !s.trim().is_empty());
        let env_timeout = get_env("TEXURE_TIMEOUT").and_then(|s| s.parse::<u64>().ok());

        // Resolve profile if specified
        let profile = self
            .active_profile
            .as_deref()
            .and_then(|name| self.profiles.get(name));

        let url = env_url
            .or_else(|| profile.and_then(|p| p.url.clone()))
            .or_else(|| self.url.clone());

        let token = env_token
            .or_else(|| profile.and_then(|p| p.token.clone()))
            .or_else(|| self.token.clone());

        // timeout_secs = 0 would make reqwest's total timeout expire
        // immediately (every call fails as if the device were offline);
        // treat it as unset so the documented default applies.
        let timeout_secs = env_timeout
            .filter(|t| *t > 0)
            .or_else(|| profile.and_then(|p| p.timeout_secs).filter(|t| *t > 0))
            .or(self.timeout_secs)
            .filter(|t| *t > 0)
            .unwrap_or(10);

        match (url, token) {
            (Some(u), Some(t)) if !u.trim().is_empty() && !t.trim().is_empty() => {
                Ok(ResolvedDeviceConfig {
                    url: u.trim().to_string(),
                    token: t.trim().to_string(),
                    timeout_secs,
                })
            }
            _ => Err(ErrorCode::NoConfig),
        }
    }

    /// Resolve with an optional explicit profile override (CLI `--profile`),
    /// falling back to `TEXURE_PROFILE` env, then `active_profile` in file.
    /// A named profile that does not exist is a hard error (clear message).
    pub fn resolve_with_profile<F>(
        &self,
        profile_override: Option<&str>,
        get_env: F,
    ) -> Result<ResolvedDeviceConfig, (ErrorCode, Option<String>)>
    where
        F: Fn(&str) -> Option<String>,
    {
        let env_url = get_env("TEXURE_URL").filter(|s| !s.trim().is_empty());
        let env_token = get_env("TEXURE_TOKEN").filter(|s| !s.trim().is_empty());
        let env_timeout = get_env("TEXURE_TIMEOUT").and_then(|s| s.parse::<u64>().ok());

        let requested = profile_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                get_env("TEXURE_PROFILE")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            });

        let profile = if let Some(name) = &requested {
            match self.profiles.get(name) {
                Some(p) => Some(p),
                None => {
                    return Err((
                        ErrorCode::NoConfig,
                        Some(format!("profile '{}' not found in config", name)),
                    ))
                }
            }
        } else {
            self.active_profile
                .as_deref()
                .and_then(|name| self.profiles.get(name))
        };

        let url = env_url
            .or_else(|| profile.and_then(|p| p.url.clone()))
            .or_else(|| self.url.clone());

        let token = env_token
            .or_else(|| profile.and_then(|p| p.token.clone()))
            .or_else(|| self.token.clone());

        let timeout_secs = env_timeout
            .filter(|t| *t > 0)
            .or_else(|| profile.and_then(|p| p.timeout_secs).filter(|t| *t > 0))
            .or(self.timeout_secs)
            .filter(|t| *t > 0)
            .unwrap_or(10);

        match (url, token) {
            (Some(u), Some(t)) if !u.trim().is_empty() && !t.trim().is_empty() => {
                Ok(ResolvedDeviceConfig {
                    url: u.trim().to_string(),
                    token: t.trim().to_string(),
                    timeout_secs,
                })
            }
            _ => Err((ErrorCode::NoConfig, None)),
        }
    }

    /// Resolve using standard process environment variables.
    pub fn resolve_from_env(&self) -> Result<ResolvedDeviceConfig, ErrorCode> {
        self.resolve(|key| std::env::var(key).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_resolve_from_env_precedence() {
        let config = TexureConfig {
            url: Some("http://file-url:8765".to_string()),
            token: Some("file-token".to_string()),
            timeout_secs: Some(5),
            active_profile: None,
            profiles: HashMap::new(),
            ..Default::default()
        };

        let resolved = config
            .resolve(|key| match key {
                "TEXURE_URL" => Some("http://env-url:8765".to_string()),
                _ => None,
            })
            .expect("resolve");

        assert_eq!(resolved.url, "http://env-url:8765");
        assert_eq!(resolved.token, "file-token");
        assert_eq!(resolved.timeout_secs, 5);
    }

    #[test]
    fn test_resolve_active_profile() {
        let mut profiles = HashMap::new();
        profiles.insert(
            "tablet".to_string(),
            ProfileConfig {
                url: Some("http://tablet:8765".to_string()),
                token: Some("tablet-token".to_string()),
                timeout_secs: Some(15),
            },
        );

        let config = TexureConfig {
            url: Some("http://default:8765".to_string()),
            token: Some("default-token".to_string()),
            timeout_secs: Some(10),
            active_profile: Some("tablet".to_string()),
            profiles,
            ..Default::default()
        };

        let resolved = config.resolve(|_| None).expect("resolve");
        assert_eq!(resolved.url, "http://tablet:8765");
        assert_eq!(resolved.token, "tablet-token");
        assert_eq!(resolved.timeout_secs, 15);
    }

    #[test]
    fn test_missing_config_returns_no_config() {
        let config = TexureConfig::default();
        let res = config.resolve(|_| None);
        assert_eq!(res, Err(ErrorCode::NoConfig));
    }

    #[test]
    fn test_resolve_with_profile_override_selects_profile() {
        let mut profiles = HashMap::new();
        profiles.insert(
            "pixel".to_string(),
            ProfileConfig {
                url: Some("http://pixel:8765".to_string()),
                token: Some("pixel-token".to_string()),
                timeout_secs: Some(20),
            },
        );
        let config = TexureConfig {
            url: Some("http://default:8765".to_string()),
            token: Some("default-token".to_string()),
            timeout_secs: Some(10),
            active_profile: None,
            profiles,
            ..Default::default()
        };
        let resolved = config
            .resolve_with_profile(Some("pixel"), |_| None)
            .expect("resolve");
        assert_eq!(resolved.url, "http://pixel:8765");
        assert_eq!(resolved.token, "pixel-token");
        assert_eq!(resolved.timeout_secs, 20);
    }

    #[test]
    fn test_resolve_with_profile_override_missing_is_error() {
        let config = TexureConfig {
            url: Some("http://default:8765".to_string()),
            token: Some("default-token".to_string()),
            timeout_secs: Some(10),
            active_profile: None,
            profiles: HashMap::new(),
            ..Default::default()
        };
        let res = config.resolve_with_profile(Some("nope"), |_| None);
        assert!(res.is_err());
        let (code, msg) = res.unwrap_err();
        assert_eq!(code, ErrorCode::NoConfig);
        assert!(msg.unwrap_or_default().contains("not found"));
    }

    #[test]
    fn test_resolve_with_texure_profile_env() {
        let mut profiles = HashMap::new();
        profiles.insert(
            "tablet".to_string(),
            ProfileConfig {
                url: Some("http://tablet:8765".to_string()),
                token: Some("tablet-token".to_string()),
                timeout_secs: Some(15),
            },
        );
        let config = TexureConfig {
            url: Some("http://default:8765".to_string()),
            token: Some("default-token".to_string()),
            timeout_secs: Some(10),
            active_profile: None,
            profiles,
            ..Default::default()
        };
        let resolved = config
            .resolve_with_profile(None, |key| {
                if key == "TEXURE_PROFILE" {
                    Some("tablet".to_string())
                } else {
                    None
                }
            })
            .expect("resolve");
        assert_eq!(resolved.url, "http://tablet:8765");
    }

    #[test]
    fn test_resolve_with_profile_fallback_to_top_level() {
        let config = TexureConfig {
            url: Some("http://default:8765".to_string()),
            token: Some("default-token".to_string()),
            timeout_secs: Some(10),
            active_profile: None,
            profiles: HashMap::new(),
            ..Default::default()
        };
        let resolved = config
            .resolve_with_profile(None, |_| None)
            .expect("resolve");
        assert_eq!(resolved.url, "http://default:8765");
        assert_eq!(resolved.token, "default-token");
    }

    #[test]
    fn test_zero_timeout_falls_back_to_default() {
        let config = TexureConfig {
            url: Some("http://device:8765".to_string()),
            token: Some("tok".to_string()),
            timeout_secs: Some(0),
            active_profile: None,
            profiles: HashMap::new(),
            ..Default::default()
        };

        let resolved = config
            .resolve(|key| (key == "TEXURE_TIMEOUT").then(|| "0".to_string()))
            .expect("resolve");
        assert_eq!(resolved.timeout_secs, 10);
    }

    #[test]
    fn test_validate_bridge_url_allows_lan_loopback_and_tailscale() {
        for valid in [
            "http://127.0.0.1:8765",
            "http://localhost:8765",
            "http://[::1]:8765",
            "http://192.168.1.42:8765",
            "http://10.0.0.5:8765",
            "http://172.16.4.9:8765",
            "http://169.254.10.2:8765",
            "http://100.64.0.5:8765",
            "http://pixel.local:8765",
            "http://phone.tail123.ts.net:8765",
            "http://[fe80::1]:8765",
            "http://[fd00::1]:8765",
        ] {
            assert!(
                validate_bridge_url(valid).is_ok(),
                "expected valid LAN bridge URL: {valid}"
            );
        }
    }

    #[test]
    fn test_validate_bridge_url_rejects_public_userinfo_and_non_http() {
        for invalid in [
            "http://evil.example:8765",
            "https://evil.example:8765",
            "http://8.8.8.8:8765",
            "http://[::ffff:8.8.8.8]:8765",
            "http://0.0.0.0:8765",
            "http://tablet:8765",
            "ws://127.0.0.1:8765",
            "wss://127.0.0.1:8765",
            "http://user:pass@127.0.0.1:8765",
            "http://127.0.0.1:8765/#frag",
            "",
        ] {
            assert!(
                validate_bridge_url(invalid).is_err(),
                "expected invalid bridge URL to be refused: {invalid}"
            );
        }
    }

    #[test]
    fn test_validate_tunnel_url_enforces_wss_off_loopback() {
        for valid in [
            "wss://desktop.example/tunnel",
            "wss://192.168.1.10:8766/tunnel",
            "ws://127.0.0.1:8766/tunnel",
            "ws://localhost:8766/tunnel",
            "ws://[::1]:8766/tunnel",
        ] {
            assert!(
                validate_tunnel_url(valid).is_ok(),
                "expected valid tunnel URL: {valid}"
            );
        }
        for invalid in [
            "http://127.0.0.1:8766/tunnel",
            "https://desktop.example/tunnel",
            "ws://desktop.example/tunnel",
            "ws://192.168.1.10:8766/tunnel",
            "wss://user:pass@desktop.example/tunnel",
            "",
        ] {
            assert!(
                validate_tunnel_url(invalid).is_err(),
                "expected invalid tunnel URL to be refused: {invalid}"
            );
        }
    }
}
