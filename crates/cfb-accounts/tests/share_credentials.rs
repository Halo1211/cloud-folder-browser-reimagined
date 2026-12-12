//! Ported from `CloudFolderBrowser.Tests/ShareCredentialAuditTests.cs`.

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use cfb_accounts::{
    AesGcmSecretProtector, SecretError, SecretProtector, ShareCredentialCache,
    ShareCredentialCacheCodec, ShareCredentialError,
};
use url::Url;

fn codec() -> Result<ShareCredentialCacheCodec, Box<dyn Error>> {
    let protector: Arc<dyn SecretProtector> = Arc::new(AesGcmSecretProtector::new(&[9_u8; 32])?);
    Ok(ShareCredentialCacheCodec::new(protector))
}

fn values(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
        .collect()
}

#[test]
fn saved_share_credentials_are_encrypted_at_rest_and_round_trip() -> Result<(), Box<dyn Error>> {
    let codec = codec()?;
    let input = values(&[("https://one.example/s/key", "fixture-secret-value")]);
    let saved = codec.serialize(&input)?;
    assert!(!saved.contains("fixture-secret-value"));
    assert_eq!(codec.deserialize(Some(&saved))?, input);
    Ok(())
}

#[test]
fn saved_share_credentials_are_scoped_to_authority() -> Result<(), Box<dyn Error>> {
    let mut cache = ShareCredentialCache::new();
    cache.remember(&Url::parse("https://one.example/s/key")?, "key", "fixture");
    for other in [
        "https://two.example/s/key",
        "http://one.example/s/key",
        "https://one.example:444/s/key",
    ] {
        assert!(cache.get(&Url::parse(other)?, "key").is_empty(), "{other}");
    }
    Ok(())
}

#[test]
fn legacy_unscoped_credentials_are_not_automatically_sent_to_another_host()
-> Result<(), Box<dyn Error>> {
    let cache = ShareCredentialCache::from_values(values(&[("key", "fixture")]));
    assert!(
        cache
            .get(&Url::parse("https://new.example/s/key")?, "key")
            .is_empty()
    );
    Ok(())
}

#[test]
fn saved_share_credentials_ignore_null_values() -> Result<(), Box<dyn Error>> {
    assert!(codec()?.deserialize(Some("{\"key\":null}"))?.is_empty());
    Ok(())
}

#[test]
fn saved_share_credentials_preserve_same_authority_and_share_identity() -> Result<(), Box<dyn Error>>
{
    let mut cache = ShareCredentialCache::new();
    cache.remember(
        &Url::parse("https://ONE.example/s/Key?path=/a")?,
        "Key",
        "fixture",
    );
    assert_eq!(
        cache.get(&Url::parse("https://one.example/s/Key?path=/b")?, "Key"),
        "fixture"
    );
    assert!(
        cache
            .get(&Url::parse("https://one.example/s/key")?, "key")
            .is_empty()
    );
    Ok(())
}

#[test]
fn portable_cache_encrypts_for_the_current_user_after_restore() -> Result<(), Box<dyn Error>> {
    let codec = codec()?;
    let input = values(&[("https://one.example/s/key", "fixture")]);
    let portable = codec.to_portable_json(Some(&codec.serialize(&input)?))?;
    assert!(portable.starts_with('{'));
    let restored = codec.serialize(&codec.deserialize(Some(&portable))?)?;
    assert!(ShareCredentialCacheCodec::is_protected(&restored));
    assert_eq!(codec.deserialize(Some(&restored))?, input);
    Ok(())
}

#[test]
fn saved_share_credentials_reject_tampered_ciphertext() -> Result<(), Box<dyn Error>> {
    let codec = codec()?;
    let cache = codec.serialize(&values(&[("key", "fixture")]))?;
    let separator = cache.rfind(':').ok_or("protected cache has no separator")? + 1;
    let mut cipher = BASE64.decode(&cache[separator..])?;
    if let Some(last) = cipher.last_mut() {
        *last ^= 1;
    }
    let tampered = format!("{}{}", &cache[..separator], BASE64.encode(cipher));
    assert!(codec.deserialize(Some(&tampered)).is_err());
    Ok(())
}

#[test]
fn plain_json_legacy_cache_is_still_readable() -> Result<(), Box<dyn Error>> {
    let parsed = codec()?.deserialize(Some("{\"https://one.example/s/key\":\"legacy\"}"))?;
    assert_eq!(
        parsed.get("https://one.example/s/key").map(String::as_str),
        Some("legacy")
    );
    Ok(())
}

#[test]
fn empty_or_missing_cache_deserializes_to_an_empty_map() -> Result<(), Box<dyn Error>> {
    let codec = codec()?;
    assert!(codec.deserialize(None)?.is_empty());
    assert!(codec.deserialize(Some("  "))?.is_empty());
    assert!(codec.deserialize(Some("null"))?.is_empty());
    Ok(())
}

#[test]
fn share_credential_cache_debug_redacts_values() {
    let cache = ShareCredentialCache::from_values(values(&[(
        "https://one.example/s/key",
        "cache-do-not-print",
    )]));
    let rendered = format!("{cache:?}");
    assert!(!rendered.contains("cache-do-not-print"), "{rendered}");
    assert!(rendered.contains("<redacted>"), "{rendered}");
}

#[test]
fn legacy_dpapi_share_cache_is_reported_distinctly() -> Result<(), Box<dyn Error>> {
    // A cache written by the C# application holds a DPAPI blob under the
    // same prefix. Reading it must fail with the distinct legacy error,
    // not a generic decryption failure.
    let codec = codec()?;
    let mut blob = vec![
        0x01, 0x00, 0x00, 0x00, 0xd0, 0x8c, 0x9d, 0xdf, 0x01, 0x15, 0xd1, 0x11, 0x8c, 0x7a, 0x00,
        0xc0, 0x4f, 0xc2, 0x97, 0xeb,
    ];
    blob.extend_from_slice(b"dpapi-payload");
    let value = format!("cfb-share-credentials:v1:{}", BASE64.encode(blob));

    let result = codec.deserialize(Some(&value));
    assert!(matches!(
        result,
        Err(ShareCredentialError::Secret(SecretError::LegacyDpapiSecret))
    ));
    Ok(())
}

#[test]
fn scope_key_escapes_the_share_key() -> Result<(), Box<dyn Error>> {
    let source = Url::parse("https://one.example/base")?;
    assert_eq!(
        ShareCredentialCacheCodec::scope_key(&source, "a b/c"),
        "https://one.example/s/a%20b%2Fc"
    );
    Ok(())
}
