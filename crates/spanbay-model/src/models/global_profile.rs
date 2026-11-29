//! App-global profiles (network context + variable overrides) and unified effective network config.

use serde::{Deserialize, Serialize};

use crate::settings::NetworkSettings;
use crate::validation::{WorkspaceError, validate_name};

use super::{EnvColor, EnvironmentVariable, GlobalProfileId};

/// How an active global profile overrides the base `Settings.network.proxy_url`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileProxyMode {
    /// Inherit `Settings.network.proxy_url`.
    #[default]
    Inherit,
    /// Use the operating system's proxy settings.
    System,
    /// Bypass every proxy (including system proxy).
    Direct,
    /// Use the profile's own `proxy_url`.
    Custom,
}

impl ProfileProxyMode {
    /// Stored text representation in SQLite.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::System => "system",
            Self::Direct => "direct",
            Self::Custom => "custom",
        }
    }

    /// Parses a stored mode string, defaulting unknown values to `Inherit`.
    #[must_use]
    pub fn from_stored(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "system" => Self::System,
            "direct" => Self::Direct,
            "custom" => Self::Custom,
            _ => Self::Inherit,
        }
    }
}

/// An app-global runtime/network context profile (e.g. Default, Office VPN, Direct, Debug Proxy).
///
/// Only one profile is active at a time across the entire application. When active, its network
/// overrides feed every outbound client (API executor, AI providers, local gateway, MCP HTTP,
/// agent web tools) and its variables override matching keys from the app-global vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalProfile {
    pub id: GlobalProfileId,
    pub name: String,
    #[serde(default, skip_serializing_if = "EnvColor::is_default")]
    pub color: EnvColor,
    #[serde(default)]
    pub is_active: bool,
    #[serde(default)]
    pub proxy_mode: ProfileProxyMode,
    /// Custom proxy URL used when `proxy_mode == ProfileProxyMode::Custom`.
    /// Serialized masked (`http://user:****@host`); the password lives in the vault.
    #[serde(
        default,
        skip_serializing_if = "String::is_empty",
        serialize_with = "spanbay_base::proxy_url::serialize_masked"
    )]
    pub proxy_url: String,
    /// Optional override of `Settings.network.no_proxy`; `None` inherits Settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_proxy: Option<Vec<String>>,
    /// Optional override of `Settings.network.ca_bundle_path`; `None` inherits Settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_bundle_path: Option<String>,
    /// Optional override of `Settings.network.verify_tls` for API requests only.
    /// AI providers, local gateway, MCP HTTP, and agent web tools always enforce TLS verification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_tls: Option<bool>,
    #[serde(default)]
    pub variables: Vec<EnvironmentVariable>,
    #[serde(default)]
    pub position: i64,
}

impl GlobalProfile {
    /// Creates an empty global profile with a validated id and name.
    pub fn new(id: impl AsRef<str>, name: impl AsRef<str>) -> Result<Self, WorkspaceError> {
        Ok(Self {
            id: GlobalProfileId::new(id)?,
            name: validate_name("global profile", name.as_ref())?,
            color: EnvColor::Default,
            is_active: false,
            proxy_mode: ProfileProxyMode::Inherit,
            proxy_url: String::new(),
            no_proxy: None,
            ca_bundle_path: None,
            verify_tls: None,
            variables: Vec::new(),
            position: 0,
        })
    }

    /// Returns a copy with all per-machine `local_value` overrides stripped (for sync/export).
    #[must_use]
    pub fn without_local_overrides(&self) -> Self {
        let mut copy = self.clone();
        copy.variables = copy
            .variables
            .iter()
            .map(EnvironmentVariable::without_local_override)
            .collect();
        copy
    }
}

/// Merged outbound network configuration resolved from `Settings.network` and the active
/// [`GlobalProfile`].
///
/// One resolution rule shared by every outbound link: API executor, AI providers, local gateway,
/// model catalog sync, MCP HTTP/stdio proxy injection, and agent web tools.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveNetworkConfig {
    /// Effective global proxy string: `""` for system proxy, `"direct"` for no proxy, else URL.
    pub proxy_url: String,
    /// Effective `no_proxy` bypass rules.
    pub no_proxy: Vec<String>,
    /// Effective extra PEM CA bundle path (empty when unset).
    pub ca_bundle_path: String,
    /// Effective TLS verification preference (honoured by API requests only; LLM/MCP enforce true).
    pub verify_tls: bool,
    /// Active profile id when a profile is active.
    pub active_profile_id: Option<String>,
    /// Active profile name when a profile is active.
    pub active_profile_name: Option<String>,
}

impl EffectiveNetworkConfig {
    /// Resolves effective network settings by layering `profile` over `base`.
    #[must_use]
    pub fn resolve(base: &NetworkSettings, profile: Option<&GlobalProfile>) -> Self {
        let proxy_url = match profile {
            None => base.proxy_url.clone(),
            Some(profile) => match profile.proxy_mode {
                ProfileProxyMode::Inherit => base.proxy_url.clone(),
                ProfileProxyMode::System => String::new(),
                ProfileProxyMode::Direct => spanbay_base::proxy_url::DIRECT.to_owned(),
                ProfileProxyMode::Custom => profile.proxy_url.trim().to_owned(),
            },
        };
        let no_proxy = profile
            .and_then(|profile| profile.no_proxy.clone())
            .unwrap_or_else(|| base.no_proxy.clone());
        let ca_bundle_path = profile
            .and_then(|profile| profile.ca_bundle_path.clone())
            .unwrap_or_else(|| base.ca_bundle_path.clone());
        let verify_tls = profile
            .and_then(|profile| profile.verify_tls)
            .unwrap_or(base.verify_tls);
        Self {
            proxy_url,
            no_proxy,
            ca_bundle_path,
            verify_tls,
            active_profile_id: profile.map(|profile| profile.id.as_str().to_owned()),
            active_profile_name: profile.map(|profile| profile.name.clone()),
        }
    }

    /// Produces a [`NetworkSettings`] snapshot for the API executor (honours `verify_tls`).
    #[must_use]
    pub fn to_network_settings(&self, base: &NetworkSettings) -> NetworkSettings {
        NetworkSettings {
            proxy_url: self.proxy_url.clone(),
            no_proxy: self.no_proxy.clone(),
            ca_bundle_path: self.ca_bundle_path.clone(),
            verify_tls: self.verify_tls,
            ..base.clone()
        }
    }

    /// Produces a [`NetworkSettings`] snapshot for AI providers, gateway, MCP, and agent tools:
    /// TLS verification is always forced on so a debug profile can never silently disable TLS
    /// checks for LLM traffic.
    #[must_use]
    pub fn to_llm_network_settings(&self, base: &NetworkSettings) -> NetworkSettings {
        NetworkSettings {
            proxy_url: self.proxy_url.clone(),
            no_proxy: self.no_proxy.clone(),
            ca_bundle_path: self.ca_bundle_path.clone(),
            verify_tls: true,
            ..base.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_profile_modes_and_enforces_llm_tls() {
        let base = NetworkSettings {
            proxy_url: "http://base-proxy:8080".to_owned(),
            ca_bundle_path: "/etc/base-ca.pem".to_owned(),
            verify_tls: true,
            ..Default::default()
        };

        let none = EffectiveNetworkConfig::resolve(&base, None);
        assert_eq!(none.proxy_url, "http://base-proxy:8080");
        assert_eq!(none.ca_bundle_path, "/etc/base-ca.pem");
        assert!(none.verify_tls);

        let mut debug = GlobalProfile::new("prof_dbg", "Debug Proxy").unwrap();
        debug.proxy_mode = ProfileProxyMode::Custom;
        debug.proxy_url = "http://127.0.0.1:8888".to_owned();
        debug.ca_bundle_path = Some("/tmp/charles.pem".to_owned());
        debug.verify_tls = Some(false);
        debug.no_proxy = Some(vec!["internal.corp".to_owned()]);

        let effective = EffectiveNetworkConfig::resolve(&base, Some(&debug));
        assert_eq!(effective.proxy_url, "http://127.0.0.1:8888");
        assert_eq!(effective.ca_bundle_path, "/tmp/charles.pem");
        assert_eq!(effective.no_proxy, vec!["internal.corp".to_owned()]);
        assert!(!effective.verify_tls);

        let api_net = effective.to_network_settings(&base);
        assert!(!api_net.verify_tls);
        assert_eq!(api_net.proxy_url, "http://127.0.0.1:8888");

        let llm_net = effective.to_llm_network_settings(&base);
        assert!(llm_net.verify_tls, "LLM outbound must always verify TLS");
        assert_eq!(llm_net.proxy_url, "http://127.0.0.1:8888");
        assert_eq!(llm_net.ca_bundle_path, "/tmp/charles.pem");

        debug.proxy_mode = ProfileProxyMode::Direct;
        assert_eq!(
            EffectiveNetworkConfig::resolve(&base, Some(&debug)).proxy_url,
            "direct"
        );
        debug.proxy_mode = ProfileProxyMode::System;
        assert_eq!(
            EffectiveNetworkConfig::resolve(&base, Some(&debug)).proxy_url,
            ""
        );
        debug.proxy_mode = ProfileProxyMode::Inherit;
        assert_eq!(
            EffectiveNetworkConfig::resolve(&base, Some(&debug)).proxy_url,
            "http://base-proxy:8080"
        );
    }
}
