//! Ported from `CloudFolderBrowser.Tests/AccountAndProviderTests.cs`
//! (the `CloudAccountStore` cases).

use std::error::Error;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use cfb_accounts::{
    AesGcmSecretProtector, CloudAccountProfile, CloudAccountProvider, CloudAccountStore,
    SecretProtector,
};

fn protector() -> Result<Arc<dyn SecretProtector>, Box<dyn Error>> {
    Ok(Arc::new(AesGcmSecretProtector::new(&[7_u8; 32])?))
}

fn profile(
    provider: CloudAccountProvider,
    display_name: &str,
    secret: &str,
) -> CloudAccountProfile {
    CloudAccountProfile {
        provider,
        display_name: display_name.to_owned(),
        secret: secret.to_owned(),
        ..CloudAccountProfile::default()
    }
}

#[test]
fn account_store_encrypts_secrets_and_switches_active_profile() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("accounts.json");
    let store = CloudAccountStore::new(&path, protector()?)?;
    let mut first = profile(
        CloudAccountProvider::YANDEX_DISK,
        "Personal",
        "token-that-must-not-be-plaintext",
    );
    let mut second = profile(
        CloudAccountProvider::YANDEX_DISK,
        "Archive",
        "another-secret",
    );

    store.upsert(&mut first, true)?;
    store.upsert(&mut second, true)?;

    let persisted = std::fs::read_to_string(&path)?;
    assert!(!persisted.contains(&first.secret));
    assert!(!persisted.contains(&second.secret));
    assert_eq!(
        store
            .get_active(CloudAccountProvider::YANDEX_DISK)?
            .map(|p| p.id),
        Some(second.id)
    );
    assert_eq!(
        store
            .get_all()?
            .into_iter()
            .find(|p| p.id == first.id)
            .map(|p| p.secret),
        Some(first.secret.clone())
    );

    store.set_active(CloudAccountProvider::YANDEX_DISK, first.id)?;
    assert_eq!(
        store
            .get_active(CloudAccountProvider::YANDEX_DISK)?
            .map(|p| p.id),
        Some(first.id)
    );
    Ok(())
}

#[test]
fn upserting_empty_secret_preserves_the_existing_secret() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let store = CloudAccountStore::new(root.path().join("accounts.json"), protector()?)?;
    let mut account = profile(CloudAccountProvider::MEGA, "Account", "stored secret");
    store.upsert(&mut account, true)?;

    account.secret.clear();
    store.upsert(&mut account, true)?;

    assert_eq!(store.get_all()?[0].secret, "stored secret");
    Ok(())
}

#[test]
fn account_store_removing_active_profile_promotes_newest_replacement() -> Result<(), Box<dyn Error>>
{
    let root = tempfile::tempdir()?;
    let store = CloudAccountStore::new(root.path().join("accounts.json"), protector()?)?;
    let mut first = profile(CloudAccountProvider::MEGA, "A", "a");
    let mut second = profile(CloudAccountProvider::MEGA, "B", "b");
    store.upsert(&mut first, true)?;
    store.upsert(&mut second, true)?;

    store.remove(second.id)?;

    assert_eq!(
        store.get_active(CloudAccountProvider::MEGA)?.map(|p| p.id),
        Some(first.id)
    );
    Ok(())
}

#[test]
fn account_store_preserves_corrupt_file_before_next_write() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let path = root.path().join("accounts.json");
    std::fs::write(&path, "{not-json")?;
    let store = CloudAccountStore::new(&path, protector()?)?;

    assert!(store.get_all()?.is_empty());
    assert_eq!(count_corrupt_files(root.path())?, 1);

    let mut recovered = profile(
        CloudAccountProvider::WEB_DAV,
        "Recovered account",
        "password",
    );
    store.upsert(&mut recovered, true)?;

    assert_eq!(store.get_all()?.len(), 1);
    assert_eq!(count_corrupt_files(root.path())?, 1);
    Ok(())
}

#[test]
fn account_store_requires_a_display_name() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let store = CloudAccountStore::new(root.path().join("accounts.json"), protector()?)?;
    let mut invalid = profile(CloudAccountProvider::MEGA, "   ", "secret");
    assert!(store.upsert(&mut invalid, true).is_err());
    Ok(())
}

#[test]
fn account_store_rejects_activating_an_unknown_account() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    let store = CloudAccountStore::new(root.path().join("accounts.json"), protector()?)?;
    let missing = uuid::Uuid::new_v4();
    assert!(
        store
            .set_active(CloudAccountProvider::MEGA, missing)
            .is_err()
    );
    Ok(())
}

#[test]
fn provider_names_match_the_csharp_switch() {
    assert_eq!(CloudAccountProvider::MEGA.provider_name(), "MEGA");
    assert_eq!(
        CloudAccountProvider::YANDEX_DISK.provider_name(),
        "Yandex Disk"
    );
    assert_eq!(
        CloudAccountProvider::WEB_DAV.provider_name(),
        "WebDAV / Nextcloud"
    );
    assert_eq!(
        CloudAccountProvider::REAL_DEBRID.provider_name(),
        "Real-Debrid"
    );
    assert_eq!(CloudAccountProvider::from_raw(42).provider_name(), "42");
    assert!(!CloudAccountProvider::from_raw(42).is_known());
}

#[test]
fn account_store_null_encrypted_secret_does_not_crash_loading() -> Result<(), Box<dyn Error>> {
    // Ported from SecondPassAuditTests.AccountStore_NullEncryptedSecretDoesNotCrashLoading:
    // a null ProtectedSecret normalizes to an empty secret, the account is kept.
    let root = tempfile::tempdir()?;
    let path = root.path().join("accounts.json");
    std::fs::write(
        &path,
        "[{\"Provider\":0,\"DisplayName\":\"Recovered account\",\"ProtectedSecret\":null}]",
    )?;
    let store = CloudAccountStore::new(&path, protector()?)?;

    let accounts = store.get_all()?;
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].display_name, "Recovered account");
    assert_eq!(accounts[0].secret, "");
    assert_eq!(count_corrupt_files(root.path())?, 0);
    Ok(())
}

#[test]
fn account_store_null_optional_fields_are_normalized() -> Result<(), Box<dyn Error>> {
    // Ported from SecondPassAuditTests.AccountStore_NullOptionalFieldsAreNormalized:
    // null optional fields become empty strings, a null SecretKind becomes "token".
    let root = tempfile::tempdir()?;
    let path = root.path().join("accounts.json");
    std::fs::write(
        &path,
        "[{\"DisplayName\":\"Account\",\"UserName\":null,\"ServerUrl\":null,\"SecretKind\":null,\"ProtectedSecret\":null}]",
    )?;
    let store = CloudAccountStore::new(&path, protector()?)?;

    let accounts = store.get_all()?;
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].user_name, "");
    assert_eq!(accounts[0].server_url, "");
    assert_eq!(accounts[0].secret_kind, "token");
    assert_eq!(accounts[0].secret, "");
    Ok(())
}

#[test]
fn account_store_ignores_null_entries() -> Result<(), Box<dyn Error>> {
    // Accounts part of PersistenceTests.Persistence_IgnoresNullEntriesInOtherwiseValidJson.
    let root = tempfile::tempdir()?;
    let path = root.path().join("accounts.json");
    std::fs::write(
        &path,
        "[null,{\"Provider\":2,\"DisplayName\":\"Kept\",\"ProtectedSecret\":\"\"},null]",
    )?;
    let store = CloudAccountStore::new(&path, protector()?)?;

    let accounts = store.get_all()?;
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].display_name, "Kept");
    Ok(())
}

#[test]
fn account_store_failed_write_does_not_change_caller_profile() -> Result<(), Box<dyn Error>> {
    // Ported from SeventhPassAuditTests.AccountStore_FailedWriteDoesNotChangeCallerProfile:
    // the destination is a directory, so the write must fail without mutating the profile.
    let root = tempfile::tempdir()?;
    let path = root.path().join("accounts.json");
    std::fs::create_dir(&path)?;
    let store = CloudAccountStore::new(&path, protector()?)?;
    let mut profile = profile(CloudAccountProvider::MEGA, "fixture", "fixture-only");
    let updated_before = profile.updated_utc;

    assert!(store.upsert(&mut profile, true).is_err());
    assert!(!profile.is_active);
    assert_eq!(profile.updated_utc, updated_before);
    // An unreadable store is an error, not an empty store: reporting it as
    // empty would let the next save drop every account.
    assert!(store.get_all().is_err());
    Ok(())
}

#[test]
fn accounts_upserting_active_without_auto_activation_keeps_one_active() -> Result<(), Box<dyn Error>>
{
    // Ported from TenthPassAuditTests
    // .Accounts_UpsertingAnActiveProfileWithoutAutoActivationKeepsOneActiveAccount.
    let root = tempfile::tempdir()?;
    let store = CloudAccountStore::new(root.path().join("accounts.json"), protector()?)?;
    let mut first = profile(CloudAccountProvider::WEB_DAV, "first", "");
    store.upsert(&mut first, true)?;
    let mut second = profile(CloudAccountProvider::WEB_DAV, "second", "");
    second.is_active = true;
    store.upsert(&mut second, false)?;

    let active: Vec<_> = store
        .get_all()?
        .into_iter()
        .filter(|account| account.is_active)
        .collect();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, second.id);
    Ok(())
}

#[test]
fn account_store_flags_a_legacy_dpapi_secret() -> Result<(), Box<dyn Error>> {
    // A ProtectedSecret written by the C# application is a DPAPI blob.
    // This build cannot read it: the secret comes back empty but flagged,
    // instead of being silently indistinguishable from "no secret stored".
    let root = tempfile::tempdir()?;
    let path = root.path().join("accounts.json");
    let mut blob = vec![
        0x01, 0x00, 0x00, 0x00, 0xd0, 0x8c, 0x9d, 0xdf, 0x01, 0x15, 0xd1, 0x11, 0x8c, 0x7a, 0x00,
        0xc0, 0x4f, 0xc2, 0x97, 0xeb,
    ];
    blob.extend_from_slice(b"dpapi-payload");
    std::fs::write(
        &path,
        format!(
            "[{{\"Provider\":0,\"DisplayName\":\"Legacy\",\"ProtectedSecret\":\"{}\"}}]",
            BASE64.encode(blob)
        ),
    )?;
    let store = CloudAccountStore::new(&path, protector()?)?;

    let accounts = store.get_all()?;
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].secret, "");
    assert!(accounts[0].legacy_dpapi_secret);
    assert_eq!(count_corrupt_files(root.path())?, 0);
    Ok(())
}

#[test]
fn cloud_account_profile_debug_redacts_the_secret() {
    let profile = profile(
        CloudAccountProvider::MEGA,
        "fixture",
        "do-not-print-this-secret",
    );
    let rendered = format!("{profile:?}");
    assert!(!rendered.contains("do-not-print-this-secret"), "{rendered}");
    assert!(rendered.contains("<redacted>"), "{rendered}");
}

fn count_corrupt_files(directory: &std::path::Path) -> Result<usize, Box<dyn Error>> {
    let mut count = 0;
    for entry in std::fs::read_dir(directory)? {
        let name = entry?.file_name();
        if name.to_string_lossy().starts_with("accounts.json.corrupt-") {
            count += 1;
        }
    }
    Ok(count)
}
