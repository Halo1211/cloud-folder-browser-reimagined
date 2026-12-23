use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{NetworkConfiguration, NetworkConfigurationError, ProxyMode};

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderProxyRule {
    #[serde(rename = "RouteKey", alias = "route_key", default)]
    pub route_key: String,
    #[serde(
        rename = "Mode",
        alias = "mode",
        default,
        serialize_with = "serialize_mode",
        deserialize_with = "deserialize_mode"
    )]
    pub mode: ProxyMode,
    #[serde(rename = "ProxyUrl", alias = "proxy_url", default)]
    pub proxy_url: String,
    #[serde(rename = "Username", alias = "username", default)]
    pub username: String,
    /// Runtime-only cleartext. Persisted secrets belong in `protected_password`.
    #[serde(skip)]
    pub password: String,
    /// Protected secret payload, compatible with the C# `ProtectedPassword`
    /// field. Callers must protect/unprotect it using the application secret
    /// provider; it is never interpreted as cleartext here.
    #[serde(rename = "ProtectedPassword", alias = "protected_password", default)]
    pub protected_password: String,
    #[serde(
        rename = "BypassLocal",
        alias = "bypass_local",
        default = "default_true"
    )]
    pub bypass_local: bool,
}

impl std::fmt::Debug for ProviderProxyRule {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProviderProxyRule")
            .field("route_key", &self.route_key)
            .field("mode", &self.mode)
            .field("proxy_url", &self.proxy_url)
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .field("protected_password", &"[REDACTED]")
            .field("bypass_local", &self.bypass_local)
            .finish()
    }
}

fn serialize_mode<S>(mode: &ProxyMode, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.serialize_i32(mode.raw())
}

/// Accepts both the numeric form this struct writes and the legacy
/// snake_case string form.
fn deserialize_mode<'de, D>(deserializer: D) -> Result<ProxyMode, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum ModeValue {
        Number(i32),
        Name(ProxyMode),
    }
    match ModeValue::deserialize(deserializer)? {
        ModeValue::Number(raw) => ProxyMode::from_i32(raw)
            .ok_or_else(|| serde::de::Error::custom(format!("unknown proxy mode {raw}"))),
        ModeValue::Name(mode) => Ok(mode),
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderRouteCatalog;

impl ProviderRouteCatalog {
    pub const OPTIONS: &'static [(&'static str, &'static str)] = &[
        ("Mega", "MEGA"),
        ("Yadisk", "Yandex Disk"),
        ("h5ai", "h5ai index"),
        ("Allsync", "AllSync / WebDAV share"),
        ("QCloud", "Qloud"),
        ("TheTrove", "The Trove"),
        ("Dropbox", "Dropbox"),
        ("GoogleDrive", "Google Drive"),
        ("TeraBox", "TeraBox"),
        ("Other", "Generic HTTP"),
        ("WebDav", "WebDAV account"),
        ("AllDebrid", "AllDebrid"),
        ("RealDebrid", "Real-Debrid"),
        ("DebridLink", "Debrid-Link"),
        ("Premiumize", "Premiumize.me"),
        ("TorBox", "TorBox"),
        ("FogLink", "FogLink"),
        ("FlareSolverr", "FlareSolverr"),
    ];

    pub fn display_name(route_key: &str) -> &str {
        Self::OPTIONS
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(route_key))
            .map(|(_, name)| *name)
            .unwrap_or(route_key)
    }

    pub fn contains(route_key: &str) -> bool {
        Self::OPTIONS
            .iter()
            .any(|(key, _)| key.eq_ignore_ascii_case(route_key))
    }

    pub fn get_display_name(route_key: &str) -> String {
        Self::display_name(route_key).to_owned()
    }
}

pub struct ProviderProxyRuleStore;

impl ProviderProxyRuleStore {
    pub fn load(serialized: &str) -> Vec<ProviderProxyRule> {
        let Ok(Value::Array(rules)) = serde_json::from_str::<Value>(serialized) else {
            return Vec::new();
        };
        deduplicate(rules.into_iter().filter_map(parse_rule).filter(valid_rule))
    }

    pub fn save(
        rules: impl IntoIterator<Item = ProviderProxyRule>,
    ) -> Result<String, NetworkConfigurationError> {
        let values = deduplicate(rules.into_iter().filter(valid_rule));
        for rule in &values {
            if !rule.password.is_empty() {
                return Err(NetworkConfigurationError::InvalidProxy);
            }
            Self::validate(rule)?;
        }
        serde_json::to_string(&values).map_err(|_| NetworkConfigurationError::InvalidProxy)
    }

    /// Persists runtime passwords only after protecting them with the same
    /// application-owned key used by global proxy settings.
    pub fn save_with_protector(
        rules: impl IntoIterator<Item = ProviderProxyRule>,
        protector: &crate::ProxySecretProtector,
    ) -> Result<String, NetworkConfigurationError> {
        let mut values: Vec<_> = rules.into_iter().collect();
        for rule in &mut values {
            if !rule.password.is_empty() {
                rule.protected_password = protector
                    .protect(&rule.password)
                    .map_err(|_| NetworkConfigurationError::InvalidProxy)?;
                rule.password.clear();
            }
        }
        Self::save(values)
    }

    pub fn apply(
        global: &NetworkConfiguration,
        route_key: &str,
        rules: &[ProviderProxyRule],
    ) -> NetworkConfiguration {
        let Some(rule) = rules
            .iter()
            .find(|rule| rule.route_key.eq_ignore_ascii_case(route_key))
        else {
            return global.clone();
        };
        let mut configuration = global.clone();
        configuration.proxy_mode = rule.mode;
        configuration.proxy_url.clone_from(&rule.proxy_url);
        configuration.proxy_username.clone_from(&rule.username);
        configuration.proxy_password.clone_from(&rule.password);
        configuration.bypass_proxy_for_local = rule.bypass_local;
        configuration
    }

    pub fn apply_with_protector(
        global: &NetworkConfiguration,
        route_key: &str,
        rules: &[ProviderProxyRule],
        protector: &crate::ProxySecretProtector,
    ) -> NetworkConfiguration {
        let mut configuration = Self::apply(global, route_key, rules);
        if let Some(rule) = rules
            .iter()
            .find(|rule| rule.route_key.eq_ignore_ascii_case(route_key))
        {
            configuration.proxy_password = if rule.password.is_empty() {
                protector.unprotect(&rule.protected_password)
            } else {
                rule.password.clone()
            };
        }
        configuration
    }

    pub fn validate(rule: &ProviderProxyRule) -> Result<(), NetworkConfigurationError> {
        if !ProviderRouteCatalog::contains(&rule.route_key) {
            return Err(NetworkConfigurationError::InvalidProxy);
        }
        if rule.mode == ProxyMode::Custom {
            NetworkConfiguration::custom_proxy(&rule.proxy_url)?;
        }
        Ok(())
    }
}

fn parse_rule(value: Value) -> Option<ProviderProxyRule> {
    let object = value.as_object()?;
    let get = |names: &[&str]| {
        object
            .iter()
            .find(|(key, _)| names.iter().any(|name| key.eq_ignore_ascii_case(name)))
            .map(|(_, value)| value)
    };
    let route_key = get(&["RouteKey", "route_key"])?.as_str()?.to_owned();
    let mode = match get(&["Mode", "mode"]) {
        Some(Value::Number(number)) => number
            .as_i64()
            .and_then(|value| i32::try_from(value).ok())
            .and_then(ProxyMode::from_i32)?,
        Some(Value::String(value)) => {
            serde_json::from_value::<ProxyMode>(Value::String(value.clone())).ok()?
        }
        _ => ProxyMode::default(),
    };
    Some(ProviderProxyRule {
        route_key,
        mode,
        proxy_url: get(&["ProxyUrl", "proxy_url"])
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        username: get(&["Username", "username"])
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        password: String::new(),
        protected_password: get(&["ProtectedPassword", "protected_password"])
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        bypass_local: get(&["BypassLocal", "bypass_local"])
            .and_then(Value::as_bool)
            .unwrap_or(true),
    })
}

fn valid_rule(rule: &ProviderProxyRule) -> bool {
    !rule.route_key.trim().is_empty()
}

fn deduplicate(rules: impl IntoIterator<Item = ProviderProxyRule>) -> Vec<ProviderProxyRule> {
    let mut values: Vec<ProviderProxyRule> = Vec::new();
    for rule in rules {
        if let Some(existing) = values
            .iter_mut()
            .find(|existing| existing.route_key.eq_ignore_ascii_case(&rule.route_key))
        {
            *existing = rule;
        } else {
            values.push(rule);
        }
    }
    values.sort_by_key(|rule| rule.route_key.to_ascii_lowercase());
    values
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_rules_load_skips_null_entries() {
        let rules = ProviderProxyRuleStore::load(
            r#"[null,{"route_key":"Mega","mode":"custom","proxy_url":"socks5://127.0.0.1:1080","username":"","bypass_local":true}]"#,
        );
        assert_eq!(rules.len(), 1);
        assert_eq!(
            rules.first().map(|rule| rule.route_key.as_str()),
            Some("Mega")
        );
        assert!(ProviderProxyRuleStore::load("{not-json").is_empty());
    }

    #[test]
    fn provider_proxy_rules_round_trip_protected_password_and_legacy_numeric_modes() {
        let legacy = r#"[{"RouteKey":"Mega","Mode":2,"ProxyUrl":"http://127.0.0.1:8080","Username":"user","ProtectedPassword":"ciphertext","BypassLocal":false},{"RouteKey":"Unknown","Mode":99},{"RouteKey":"Other","Mode":"custom","ProxyUrl":"socks5://127.0.0.1:1080"}]"#;
        let loaded = ProviderProxyRuleStore::load(legacy);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].protected_password, "ciphertext");
        assert_eq!(loaded[0].mode, ProxyMode::Custom);
        let saved = ProviderProxyRuleStore::save(loaded.clone()).unwrap_or_default();
        let round_trip = ProviderProxyRuleStore::load(&saved);
        assert_eq!(round_trip, loaded);
        assert!(saved.contains("\"ProtectedPassword\":\"ciphertext\""));
        assert!(!saved.contains("\"Password\""));
    }

    #[test]
    fn provider_proxy_rule_serde_round_trips_every_mode() {
        for mode in [ProxyMode::Direct, ProxyMode::System, ProxyMode::Custom] {
            let rule = ProviderProxyRule {
                route_key: "Mega".to_owned(),
                mode,
                proxy_url: "http://127.0.0.1:8080".to_owned(),
                username: "user".to_owned(),
                password: String::new(),
                protected_password: String::new(),
                bypass_local: true,
            };
            let json = serde_json::to_string(&rule)
                .unwrap_or_else(|error| panic!("rule should serialize: {error}"));
            let round_trip: ProviderProxyRule = serde_json::from_str(&json)
                .unwrap_or_else(|error| panic!("rule should deserialize ({json}): {error}"));
            assert_eq!(round_trip, rule);
        }
    }

    #[test]
    fn provider_proxy_rules_skip_one_malformed_mode_without_losing_valid_rules() {
        let loaded = ProviderProxyRuleStore::load(
            r#"[{"RouteKey":"Mega","Mode":"unknown"},{"RouteKey":"Other","Mode":0}]"#,
        );
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].route_key, "Other");
    }

    #[test]
    fn provider_proxy_rule_password_round_trips_only_as_protected_data() {
        let protector = match crate::ProxySecretProtector::new(&[42_u8; 32]) {
            Ok(value) => value,
            Err(error) => panic!("test protector should initialize: {error}"),
        };
        let rule = ProviderProxyRule {
            route_key: "Mega".into(),
            mode: ProxyMode::Custom,
            proxy_url: "http://127.0.0.1:8080".into(),
            username: "fixture-user".into(),
            password: "fixture-secret".into(),
            protected_password: String::new(),
            bypass_local: true,
        };
        let json =
            ProviderProxyRuleStore::save_with_protector([rule], &protector).unwrap_or_default();
        assert!(!json.contains("fixture-secret"));
        let loaded = ProviderProxyRuleStore::load(&json);
        assert_eq!(loaded.len(), 1);
        assert_eq!(
            ProviderProxyRuleStore::apply_with_protector(
                &NetworkConfiguration::default(),
                "Mega",
                &loaded,
                &protector,
            )
            .proxy_password,
            "fixture-secret"
        );
        assert!(!format!("{:?}", loaded[0]).contains("fixture-secret"));
    }
}
