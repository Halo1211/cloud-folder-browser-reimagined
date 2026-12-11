//! Ported from `CloudFolderBrowser.Tests/ShareCredentialAuditTests.cs` (the
//! backup cases) plus envelope round-trip coverage for `SettingsBackupService`.

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use cfb_accounts::{
    AesGcmSecretProtector, AppSettings, CloudAccountProfile, CloudAccountProvider,
    CloudAccountStore, DnsProviderMode, PROXY_SECRET_PURPOSE, PortableProxyRule, ProviderProxyRule,
    SecretError, SecretProtector, SettingsBackupDocument, SettingsBackupError,
    SettingsBackupService, SettingsBackupSnapshot, ShareCredentialCacheCodec, dot_endpoint,
    unprotect_or_empty,
};

fn protector() -> Result<Arc<dyn SecretProtector>, Box<dyn Error>> {
    Ok(Arc::new(AesGcmSecretProtector::new(&[3_u8; 32])?))
}

fn codec(protector: &Arc<dyn SecretProtector>) -> ShareCredentialCacheCodec {
    ShareCredentialCacheCodec::new(protector.clone())
}

fn store(
    directory: &std::path::Path,
    protector: &Arc<dyn SecretProtector>,
) -> Result<CloudAccountStore, Box<dyn Error>> {
    Ok(CloudAccountStore::new(
        directory.join("accounts.json"),
        protector.clone(),
    )?)
}

fn share_values() -> BTreeMap<String, String> {
    BTreeMap::from([("https://one.example/s/key".to_owned(), "fixture".to_owned())])
}

#[test]
fn backup_round_trips_through_the_encrypted_envelope() -> Result<(), Box<dyn Error>> {
    let protector = protector()?;
    let codec = codec(&protector);
    let document = SettingsBackupDocument {
        settings: SettingsBackupSnapshot {
            last_sync_folder_path: "C:/downloads".to_owned(),
            saved_passwords_json: codec.to_portable_json(None)?,
            ..Default::default()
        },
        ..Default::default()
    };

    let encrypted = SettingsBackupService::encrypt(&document, "correct horse battery")?;
    let restored = SettingsBackupService::decrypt(&encrypted, "correct horse battery", &codec)?;

    assert_eq!(restored.settings.last_sync_folder_path, "C:/downloads");
    assert_eq!(restored.schema_version, 1);
    Ok(())
}

#[test]
fn backup_rejects_a_wrong_password() -> Result<(), Box<dyn Error>> {
    let protector = protector()?;
    let codec = codec(&protector);
    let encrypted =
        SettingsBackupService::encrypt(&SettingsBackupDocument::default(), "correct horse")?;

    let result = SettingsBackupService::decrypt(&encrypted, "wrong horse!", &codec);
    assert!(matches!(
        result,
        Err(SettingsBackupError::IncorrectPassword)
    ));
    Ok(())
}

#[test]
fn backup_rejects_tampered_and_truncated_data() -> Result<(), Box<dyn Error>> {
    let protector = protector()?;
    let codec = codec(&protector);
    let encrypted =
        SettingsBackupService::encrypt(&SettingsBackupDocument::default(), "correct horse")?;

    let mut tampered = encrypted.clone();
    if let Some(last) = tampered.last_mut() {
        *last ^= 1;
    }
    assert!(matches!(
        SettingsBackupService::decrypt(&tampered, "correct horse", &codec),
        Err(SettingsBackupError::IncorrectPassword)
    ));

    let truncated = &encrypted[..encrypted.len() - 1];
    assert!(matches!(
        SettingsBackupService::decrypt(truncated, "correct horse", &codec),
        Err(SettingsBackupError::TruncatedOrMalformed)
    ));

    assert!(matches!(
        SettingsBackupService::decrypt(b"not a backup", "correct horse", &codec),
        Err(SettingsBackupError::NotABackup)
    ));
    Ok(())
}

#[test]
fn backup_requires_a_password_with_at_least_eight_characters() {
    assert!(matches!(
        SettingsBackupService::encrypt(&SettingsBackupDocument::default(), "short"),
        Err(SettingsBackupError::PasswordTooShort)
    ));
    assert!(matches!(
        SettingsBackupService::encrypt(&SettingsBackupDocument::default(), "        "),
        Err(SettingsBackupError::PasswordTooShort)
    ));
}

#[test]
fn backup_decrypt_rejects_an_unsupported_schema_version() -> Result<(), Box<dyn Error>> {
    let protector = protector()?;
    let codec = codec(&protector);
    let document = SettingsBackupDocument {
        schema_version: 2,
        ..Default::default()
    };
    let encrypted = SettingsBackupService::encrypt(&document, "correct horse")?;
    assert!(matches!(
        SettingsBackupService::decrypt(&encrypted, "correct horse", &codec),
        Err(SettingsBackupError::UnsupportedSchemaVersion(2))
    ));
    Ok(())
}

#[test]
fn backup_decrypt_rejects_an_invalid_share_credential_cache() -> Result<(), Box<dyn Error>> {
    let protector = protector()?;
    let codec = codec(&protector);
    let document = SettingsBackupDocument {
        settings: SettingsBackupSnapshot {
            saved_passwords_json: "not-json".to_owned(),
            ..Default::default()
        },
        ..Default::default()
    };
    let encrypted = SettingsBackupService::encrypt(&document, "correct horse")?;
    assert!(matches!(
        SettingsBackupService::decrypt(&encrypted, "correct horse", &codec),
        Err(SettingsBackupError::InvalidShareCredentialCache(_))
    ));
    Ok(())
}

#[test]
fn backup_capture_exports_portable_cache_inside_encrypted_backup() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let protector = protector()?;
    let codec = codec(&protector);
    let store = store(directory.path(), &protector)?;
    let settings = AppSettings {
        values: SettingsBackupSnapshot {
            saved_passwords_json: codec.serialize(&share_values())?,
            ..Default::default()
        },
        ..Default::default()
    };

    let captured = SettingsBackupService::capture(&settings, &store, &codec, protector.as_ref())?;
    assert!(captured.settings.saved_passwords_json.starts_with('{'));
    let encrypted = SettingsBackupService::encrypt(&captured, "fixture-backup-password")?;
    let restored = SettingsBackupService::decrypt(&encrypted, "fixture-backup-password", &codec)?;
    assert_eq!(
        codec
            .deserialize(Some(&restored.settings.saved_passwords_json))?
            .get("https://one.example/s/key")
            .map(String::as_str),
        Some("fixture")
    );
    Ok(())
}

#[test]
fn backup_apply_invalid_cache_is_rejected_before_changing_settings() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let protector = protector()?;
    let codec = codec(&protector);
    let store = store(directory.path(), &protector)?;
    let mut settings = AppSettings {
        values: SettingsBackupSnapshot {
            last_sync_folder_path: "fixture-before".to_owned(),
            ..Default::default()
        },
        ..Default::default()
    };
    let document = SettingsBackupDocument {
        settings: SettingsBackupSnapshot {
            last_sync_folder_path: "fixture-after".to_owned(),
            saved_passwords_json: "not-json".to_owned(),
            ..Default::default()
        },
        ..Default::default()
    };

    let result =
        SettingsBackupService::apply(&document, &mut settings, &store, &codec, protector.as_ref());
    assert!(matches!(
        result,
        Err(SettingsBackupError::InvalidShareCredentialCache(_))
    ));
    assert_eq!(settings.values.last_sync_folder_path, "fixture-before");
    Ok(())
}

#[test]
fn backup_apply_clamps_values_and_protects_secrets() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let protector = protector()?;
    let codec = codec(&protector);
    let store = store(directory.path(), &protector)?;
    let mut settings = AppSettings::default();
    let document = SettingsBackupDocument {
        settings: SettingsBackupSnapshot {
            last_sync_folder_path: "fixture-after".to_owned(),
            saved_passwords_json: codec
                .to_portable_json(Some(&codec.serialize(&share_values())?))?,
            overwrite_mode: 99,
            maximum_downloads: 0,
            maximum_segments_per_file: 99,
            maximum_downloads_per_host: 99,
            retry_delay: -5,
            retry_max: 1000,
            check_file_size_error: 7.5,
            flare_solverr_timeout_seconds: 1,
            connect_timeout_seconds: 1,
            bandwidth_limit_kib_per_second: -1,
            theme_mode: 99,
            dns_provider: 99,
            dns_transport: 99,
            proxy_mode: 99,
            archive_password: "archive-secret".to_owned(),
            proxy_password: "proxy-secret".to_owned(),
            ..Default::default()
        },
        ..Default::default()
    };

    SettingsBackupService::apply(&document, &mut settings, &store, &codec, protector.as_ref())?;

    assert_eq!(settings.values.last_sync_folder_path, "fixture-after");
    assert_eq!(settings.values.overwrite_mode, 3);
    assert_eq!(settings.values.maximum_downloads, 1);
    assert_eq!(settings.values.maximum_segments_per_file, 8);
    assert_eq!(settings.values.maximum_downloads_per_host, 32);
    assert_eq!(settings.values.retry_delay, 0);
    assert_eq!(settings.values.retry_max, 100);
    assert_eq!(settings.values.check_file_size_error, 1.0);
    assert_eq!(settings.values.flare_solverr_timeout_seconds, 5);
    assert_eq!(settings.values.connect_timeout_seconds, 5);
    assert_eq!(settings.values.bandwidth_limit_kib_per_second, 0);
    assert_eq!(settings.values.theme_mode, 0);
    assert_eq!(settings.values.dns_provider, 0);
    assert_eq!(settings.values.dns_transport, 0);
    assert_eq!(settings.values.proxy_mode, 1);
    assert_eq!(
        codec.deserialize(Some(&settings.values.saved_passwords_json))?,
        share_values()
    );
    assert_eq!(
        unprotect_or_empty(
            protector.as_ref(),
            PROXY_SECRET_PURPOSE,
            &settings.protected_archive_password
        ),
        "archive-secret"
    );
    assert_eq!(
        unprotect_or_empty(
            protector.as_ref(),
            PROXY_SECRET_PURPOSE,
            &settings.protected_proxy_password
        ),
        "proxy-secret"
    );
    Ok(())
}

#[test]
fn backup_apply_restores_accounts_into_the_store() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let protector = protector()?;
    let codec = codec(&protector);
    let store = store(directory.path(), &protector)?;
    let mut settings = AppSettings::default();
    let account = CloudAccountProfile {
        provider: CloudAccountProvider::YANDEX_DISK,
        display_name: "Restored".to_owned(),
        secret: "restored-secret".to_owned(),
        is_active: true,
        ..CloudAccountProfile::default()
    };
    let document = SettingsBackupDocument {
        settings: SettingsBackupSnapshot {
            saved_passwords_json: codec.to_portable_json(None)?,
            ..Default::default()
        },
        accounts: vec![account],
        ..Default::default()
    };

    SettingsBackupService::apply(&document, &mut settings, &store, &codec, protector.as_ref())?;

    let restored = store.get_all()?;
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].display_name, "Restored");
    assert_eq!(restored[0].secret, "restored-secret");
    Ok(())
}

#[test]
fn proxy_rules_require_a_known_route_and_valid_custom_proxy() -> Result<(), Box<dyn Error>> {
    let unknown = PortableProxyRule {
        route_key: "Unknown".to_owned(),
        ..Default::default()
    };
    assert!(unknown.validate().is_err());

    let valid = PortableProxyRule {
        route_key: "Mega".to_owned(),
        mode: 1,
        ..Default::default()
    };
    assert!(valid.validate().is_ok());

    let invalid_proxy = PortableProxyRule {
        route_key: "Mega".to_owned(),
        mode: 2,
        proxy_url: "http://user:pass@127.0.0.1:8080".to_owned(),
        ..Default::default()
    };
    assert!(invalid_proxy.validate().is_err());
    Ok(())
}

#[test]
fn backup_multibyte_custom_dot_endpoint_does_not_panic() -> Result<(), Box<dyn Error>> {
    // Regression: byte index 6 of "abcde€/path" is inside a multi-byte char;
    // parsing a custom DNS-over-TLS endpoint must return an error, never panic.
    let directory = tempfile::tempdir()?;
    let protector = protector()?;
    let codec = codec(&protector);
    let store = store(directory.path(), &protector)?;
    let mut settings = AppSettings::default();
    let document = SettingsBackupDocument {
        settings: SettingsBackupSnapshot {
            dns_provider: 5,
            dns_transport: 2,
            custom_dns_server: "abcde\u{20AC}/path".to_owned(),
            ..Default::default()
        },
        ..Default::default()
    };

    let result =
        SettingsBackupService::apply(&document, &mut settings, &store, &codec, protector.as_ref());
    assert!(matches!(result, Err(SettingsBackupError::Network(_))));
    Ok(())
}

#[test]
fn backup_password_length_counts_utf16_units_like_csharp() -> Result<(), Box<dyn Error>> {
    // C# string.Length counts UTF-16 code units: four emoji are 8 units and pass.
    let document = SettingsBackupDocument::default();
    let encrypted = SettingsBackupService::encrypt(&document, "🔑🔑🔑🔑")?;
    assert!(!encrypted.is_empty());
    assert!(matches!(
        SettingsBackupService::encrypt(&document, "🔑🔑🔑"),
        Err(SettingsBackupError::PasswordTooShort)
    ));
    Ok(())
}

#[test]
fn backup_payload_tolerates_null_lists_entries_and_strings() -> Result<(), Box<dyn Error>> {
    // The C# service normalizes null lists to empty, skips null entries and
    // null strings to empty instead of rejecting the whole payload.
    let null_accounts: SettingsBackupDocument =
        serde_json::from_str(r#"{"SchemaVersion":1,"Accounts":null,"ProviderProxyRules":null}"#)?;
    assert!(null_accounts.accounts.is_empty());
    assert!(null_accounts.provider_proxy_rules.is_empty());

    let null_entries: SettingsBackupDocument = serde_json::from_str(
        r#"{"SchemaVersion":1,"Accounts":[null,{"DisplayName":"Kept","Secret":null,"UserName":null}],"ProviderProxyRules":[null,{"RouteKey":"Mega","Password":null,"ProxyUrl":null}]}"#,
    )?;
    assert_eq!(null_entries.accounts.len(), 1);
    assert_eq!(null_entries.accounts[0].display_name, "Kept");
    assert_eq!(null_entries.accounts[0].secret, "");
    assert_eq!(null_entries.accounts[0].user_name, "");
    assert_eq!(null_entries.provider_proxy_rules.len(), 1);
    assert_eq!(null_entries.provider_proxy_rules[0].password, "");
    assert_eq!(null_entries.provider_proxy_rules[0].proxy_url, "");

    let null_strings: SettingsBackupDocument = serde_json::from_str(
        r#"{"SchemaVersion":1,"Settings":{"MegaPassword":null,"ProxyPassword":null}}"#,
    )?;
    assert_eq!(null_strings.settings.mega_password, "");
    assert_eq!(null_strings.settings.proxy_password, "");
    Ok(())
}

#[test]
fn backup_decrypt_rejects_null_settings_payload() -> Result<(), Box<dyn Error>> {
    // C# ValidateDocument rejects a payload whose Settings is null, while a
    // payload without a Settings key keeps the default snapshot.
    assert!(
        serde_json::from_str::<SettingsBackupDocument>(r#"{"SchemaVersion":1,"Settings":null}"#)
            .is_err()
    );
    let missing: SettingsBackupDocument = serde_json::from_str(r#"{"SchemaVersion":1}"#)?;
    assert_eq!(missing.settings.mega_password, "");
    Ok(())
}

#[test]
fn backup_decrypt_rejects_invalid_payload_before_apply() -> Result<(), Box<dyn Error>> {
    // Ported from SecondPassAuditTests.Backup_DecryptRejectsInvalidPayloadBeforeApply
    // (the NaN variant; the settings-null variant is covered above).
    let protector = protector()?;
    let codec = codec(&protector);
    let directory = tempfile::tempdir()?;
    let store = store(directory.path(), &protector)?;
    let mut settings = AppSettings {
        values: SettingsBackupSnapshot {
            last_sync_folder_path: "fixture-before".to_owned(),
            ..Default::default()
        },
        ..Default::default()
    };
    let document = SettingsBackupDocument {
        settings: SettingsBackupSnapshot {
            check_file_size_error: f64::NAN,
            ..Default::default()
        },
        ..Default::default()
    };

    let encrypted = SettingsBackupService::encrypt(&document, "correct horse")?;
    assert!(matches!(
        SettingsBackupService::decrypt(&encrypted, "correct horse", &codec),
        Err(SettingsBackupError::InvalidPayload)
    ));
    assert!(matches!(
        SettingsBackupService::apply(&document, &mut settings, &store, &codec, protector.as_ref()),
        Err(SettingsBackupError::InvalidFileSizeTolerance)
    ));
    assert_eq!(settings.values.last_sync_folder_path, "fixture-before");
    Ok(())
}

#[test]
fn backup_decrypt_rejects_invalid_global_network_configuration() -> Result<(), Box<dyn Error>> {
    // Ported from SecondPassAuditTests.Backup_DecryptRejectsInvalidGlobalNetworkConfiguration.
    let protector = protector()?;
    let codec = codec(&protector);

    let invalid_proxy = SettingsBackupDocument {
        settings: SettingsBackupSnapshot {
            proxy_mode: 2,
            proxy_url: "invalid://proxy".to_owned(),
            ..Default::default()
        },
        ..Default::default()
    };
    let encrypted = SettingsBackupService::encrypt(&invalid_proxy, "correct horse")?;
    assert!(matches!(
        SettingsBackupService::decrypt(&encrypted, "correct horse", &codec),
        Err(SettingsBackupError::Network(_))
    ));

    let invalid_dns = SettingsBackupDocument {
        settings: SettingsBackupSnapshot {
            dns_provider: 5,
            custom_dns_server: "invalid DNS server".to_owned(),
            ..Default::default()
        },
        ..Default::default()
    };
    let encrypted = SettingsBackupService::encrypt(&invalid_dns, "correct horse")?;
    assert!(matches!(
        SettingsBackupService::decrypt(&encrypted, "correct horse", &codec),
        Err(SettingsBackupError::Network(_))
    ));
    Ok(())
}

#[test]
fn backup_invalid_proxy_rule_does_not_change_settings() -> Result<(), Box<dyn Error>> {
    // Ported from SecondPassAuditTests.Backup_InvalidProxyRuleDoesNotChangeSettings.
    let directory = tempfile::tempdir()?;
    let protector = protector()?;
    let codec = codec(&protector);
    let store = store(directory.path(), &protector)?;
    let before = SettingsBackupSnapshot {
        last_sync_folder_path: "fixture-before".to_owned(),
        ..Default::default()
    };
    let mut settings = AppSettings {
        values: before.clone(),
        ..Default::default()
    };
    let document = SettingsBackupDocument {
        settings: SettingsBackupSnapshot {
            last_sync_folder_path: "must-not-be-applied".to_owned(),
            ..Default::default()
        },
        provider_proxy_rules: vec![PortableProxyRule {
            route_key: "Mega".to_owned(),
            mode: 2,
            proxy_url: "invalid://proxy".to_owned(),
            ..Default::default()
        }],
        ..Default::default()
    };

    let result =
        SettingsBackupService::apply(&document, &mut settings, &store, &codec, protector.as_ref());
    assert!(matches!(result, Err(SettingsBackupError::Network(_))));
    assert_eq!(settings.values, before);
    Ok(())
}

#[test]
fn backup_apply_dedupes_proxy_rules_case_insensitively_keeping_last() -> Result<(), Box<dyn Error>>
{
    // ProviderProxyRuleStore.Save groups by route key (OrdinalIgnoreCase),
    // keeps the last rule, and sorts by route key.
    let directory = tempfile::tempdir()?;
    let protector = protector()?;
    let codec = codec(&protector);
    let store = store(directory.path(), &protector)?;
    let mut settings = AppSettings::default();
    let rule = |route_key: &str, username: &str, password: &str| PortableProxyRule {
        route_key: route_key.to_owned(),
        mode: 1,
        username: username.to_owned(),
        password: password.to_owned(),
        ..Default::default()
    };
    let document = SettingsBackupDocument {
        provider_proxy_rules: vec![
            rule("WebDav", "webdav-user", "webdav-pass"),
            rule("Mega", "old-user", "old-pass"),
            rule("mega", "new-user", "new-pass"),
        ],
        ..Default::default()
    };

    SettingsBackupService::apply(&document, &mut settings, &store, &codec, protector.as_ref())?;

    let route_keys: Vec<&str> = settings
        .provider_proxy_rules
        .iter()
        .map(|rule| rule.route_key.as_str())
        .collect();
    // The last rule in the group wins, including its route-key casing.
    assert_eq!(route_keys, ["mega", "WebDav"]);
    assert_eq!(settings.provider_proxy_rules[0].username, "new-user");
    assert_eq!(
        settings.provider_proxy_rules[0].password(protector.as_ref()),
        "new-pass"
    );
    Ok(())
}

#[test]
fn backup_envelope_hides_secrets_and_matches_csharp_layout() -> Result<(), Box<dyn Error>> {
    // Ported assertions from NetworkingTests
    // .SettingsBackupEncryption_RoundTripsAndHidesSecrets, plus the envelope
    // layout shared with the C# implementation (magic|version|salt|nonce|tag|len|cipher).
    let account = CloudAccountProfile {
        display_name: "fixture".to_owned(),
        secret: "account-super-secret".to_owned(),
        ..CloudAccountProfile::default()
    };
    let document = SettingsBackupDocument {
        settings: SettingsBackupSnapshot {
            mega_password: "mega-super-secret".to_owned(),
            proxy_password: "proxy-super-secret".to_owned(),
            archive_password: "archive-super-secret".to_owned(),
            ..Default::default()
        },
        accounts: vec![account],
        ..Default::default()
    };

    let encrypted = SettingsBackupService::encrypt(&document, "correct horse")?;
    let plain_text = String::from_utf8_lossy(&encrypted);
    for secret in [
        "mega-super-secret",
        "proxy-super-secret",
        "archive-super-secret",
        "account-super-secret",
    ] {
        assert!(!plain_text.contains(secret), "envelope leaks {secret}");
    }
    assert_eq!(&encrypted[..8], b"CFBACKUP");
    assert_eq!(encrypted[8], 1);
    let cipher_length = i32::from_le_bytes(encrypted[53..57].try_into()?);
    assert_eq!(cipher_length as usize, encrypted.len() - 57);
    Ok(())
}

#[test]
fn backup_types_redact_secrets_in_debug_output() -> Result<(), Box<dyn Error>> {
    let snapshot = SettingsBackupSnapshot {
        mega_password: "mega-do-not-print".to_owned(),
        yandex_access_token: "yandex-do-not-print".to_owned(),
        mega_login_token: "login-token-do-not-print".to_owned(),
        archive_password: "archive-do-not-print".to_owned(),
        proxy_password: "proxy-do-not-print".to_owned(),
        ..Default::default()
    };
    let rendered = format!("{snapshot:?}");
    for secret in [
        "mega-do-not-print",
        "yandex-do-not-print",
        "login-token-do-not-print",
        "archive-do-not-print",
        "proxy-do-not-print",
    ] {
        assert!(!rendered.contains(secret), "{rendered}");
    }

    let rule = PortableProxyRule {
        password: "rule-do-not-print".to_owned(),
        ..Default::default()
    };
    assert!(!format!("{rule:?}").contains("rule-do-not-print"));

    let settings = AppSettings {
        protected_archive_password: "protected-archive-do-not-print".to_owned(),
        protected_proxy_password: "protected-proxy-do-not-print".to_owned(),
        ..Default::default()
    };
    let rendered = format!("{settings:?}");
    assert!(
        !rendered.contains("protected-archive-do-not-print"),
        "{rendered}"
    );
    assert!(
        !rendered.contains("protected-proxy-do-not-print"),
        "{rendered}"
    );

    let runtime_rule = ProviderProxyRule {
        protected_password: "runtime-rule-do-not-print".to_owned(),
        ..Default::default()
    };
    assert!(!format!("{runtime_rule:?}").contains("runtime-rule-do-not-print"));
    Ok(())
}

#[test]
fn shared_provider_routes_keep_settings_backup_json_compatible() -> Result<(), Box<dyn Error>> {
    let accounts_keys: Vec<_> = cfb_accounts::ProviderRouteCatalog::OPTIONS
        .iter()
        .map(|(key, _)| *key)
        .collect();
    let net_keys: Vec<_> = cfb_net::ProviderRouteCatalog::OPTIONS
        .iter()
        .map(|(key, _)| *key)
        .collect();
    assert_eq!(accounts_keys, net_keys);
    assert_eq!(
        cfb_accounts::ProviderRouteCatalog::get_display_name("mega"),
        "MEGA"
    );

    let backup = SettingsBackupDocument {
        provider_proxy_rules: vec![PortableProxyRule {
            route_key: "Mega".to_owned(),
            mode: 2,
            proxy_url: "http://127.0.0.1:8080".to_owned(),
            username: "user".to_owned(),
            password: "backup-only-password".to_owned(),
            bypass_local: false,
        }],
        ..Default::default()
    };
    let json = serde_json::to_string(&backup)?;
    let reparsed: SettingsBackupDocument = serde_json::from_str(&json)?;
    assert_eq!(reparsed.provider_proxy_rules[0].route_key, "Mega");
    assert_eq!(reparsed.provider_proxy_rules[0].mode, 2);
    assert_eq!(
        reparsed.provider_proxy_rules[0].password,
        "backup-only-password"
    );
    assert!(json.contains(r#""ProviderProxyRules""#));
    assert!(json.contains(r#""Mode":2"#));
    Ok(())
}

#[test]
fn dot_endpoint_preserves_the_server_name() -> Result<(), Box<dyn Error>> {
    let cloudflare = dot_endpoint(DnsProviderMode::Cloudflare, "")?;
    assert_eq!(cloudflare.host, "1.1.1.1");
    assert_eq!(cloudflare.port, 853);
    assert_eq!(cloudflare.server_name, "one.one.one.one");

    let custom = dot_endpoint(DnsProviderMode::Custom, "dns.example.com:853")?;
    assert_eq!(custom.host, "dns.example.com");
    assert_eq!(custom.server_name, "dns.example.com");

    let prefixed = dot_endpoint(DnsProviderMode::Custom, "TLS://dns.example.com")?;
    assert_eq!(prefixed.host, "dns.example.com");
    assert_eq!(prefixed.port, 853);

    // Multi-byte input straddling byte 6 must error, not panic.
    assert!(dot_endpoint(DnsProviderMode::Custom, "abcde\u{20AC}/path").is_err());
    Ok(())
}

#[test]
fn backup_capture_rejects_a_legacy_dpapi_proxy_password() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let protector = protector()?;
    let codec = codec(&protector);
    let store = store(directory.path(), &protector)?;
    let mut blob = vec![
        0x01, 0x00, 0x00, 0x00, 0xd0, 0x8c, 0x9d, 0xdf, 0x01, 0x15, 0xd1, 0x11, 0x8c, 0x7a, 0x00,
        0xc0, 0x4f, 0xc2, 0x97, 0xeb,
    ];
    blob.extend_from_slice(b"dpapi-payload");
    let settings = AppSettings {
        protected_proxy_password: BASE64.encode(blob),
        ..Default::default()
    };

    let result = SettingsBackupService::capture(&settings, &store, &codec, protector.as_ref());
    assert!(matches!(
        result,
        Err(SettingsBackupError::Secret(SecretError::LegacyDpapiSecret))
    ));
    Ok(())
}
