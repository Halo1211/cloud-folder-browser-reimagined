use mega_client::crypto::{
    aes_cbc_decrypt, aes_cbc_encrypt, decrypt_attributes, decrypt_key, encrypt_attributes,
    encrypt_key, extract_file_key_parts, generate_auth_infos,
};
use std::fmt::Debug;

#[test]
fn aes_cbc_matches_the_nist_block_vector() {
    let key = hex("2b7e151628aed2a6abf7158809cf4f3c");
    let iv = hex("000102030405060708090a0b0c0d0e0f");
    let plaintext = hex("6bc1bee22e409f96e93d7e117393172a");
    let expected = hex("7649abac8119b246cee98e9b12e9197d");

    assert_eq!(must(aes_cbc_encrypt(&plaintext, &key, &iv)), expected);
    assert_eq!(must(aes_cbc_decrypt(&expected, &key, &iv)), plaintext);
}

#[test]
fn encrypted_attributes_round_trip_and_reject_a_wrong_key() {
    let key: Vec<u8> = (1..=16).collect();
    let wrong_key: Vec<u8> = (41..=56).collect();
    let encrypted = must(encrypt_attributes("real-file.txt", &key));

    assert_eq!(
        must(decrypt_attributes(&encrypted, &key)).name,
        "real-file.txt"
    );
    assert!(decrypt_attributes(&encrypted, &wrong_key).is_err());
}

#[test]
fn file_key_parts_match_mega_link_layout() {
    let full_key: Vec<u8> = (1..=32).collect();
    let (key, iv, meta_mac) = must(extract_file_key_parts(&full_key));

    assert_eq!(key.len(), 16);
    assert_eq!(iv, (17..=24).collect::<Vec<u8>>());
    assert_eq!(meta_mac, (25..=32).collect::<Vec<u8>>());
    assert_eq!(
        key,
        (0..16)
            .map(|index| full_key[index] ^ full_key[index + 16])
            .collect::<Vec<_>>()
    );
}

#[test]
fn attributes_ciphertext_matches_the_csharp_fixture_vector() {
    let key: Vec<u8> = (1..=16).collect();
    let encrypted = must(encrypt_attributes("real-file.txt", &key));

    assert_eq!(
        mega_client::encoding::encode_base64_url(&encrypted),
        "F4DblLtGyyQJhBDcJRhFpELwrwrWpC3XjgWydYvaR1M"
    );
}

#[test]
fn node_key_ciphertext_matches_the_csharp_fixture_vector() {
    let node_key: Vec<u8> = (81..=96).collect();
    let share_key: Vec<u8> = (1..=16).collect();
    let encrypted = must(encrypt_key(&node_key, &share_key));

    assert_eq!(
        mega_client::encoding::encode_base64_url(&encrypted),
        "YjjYTrP7biDtnUSt_0hgGA"
    );
    assert_eq!(must(decrypt_key(&encrypted, &share_key)), node_key);
}

#[test]
fn authentication_key_derivation_is_case_insensitive_for_email() {
    let upper = must(generate_auth_infos("USER@example.org", "password"));
    let lower = must(generate_auth_infos("user@example.org", "password"));

    assert_eq!(upper.password_hash, lower.password_hash);
    assert_eq!(upper.password_aes_key.len(), 16);
    assert_eq!(upper.email, "USER@example.org");
    let serialized = must(serde_json::to_value(&upper));
    assert!(serialized.get("Email").is_some());
    assert!(serialized.get("Hash").is_some());
    assert!(serialized.get("PasswordAesKey").is_some());
}

/// Known answer derived independently from the C# algorithm
/// (`PrepareKey` encrypts the rotating `pkey` with each zero-padded password
/// block as the AES key; `GenerateHash` then iterates 16384 times), using a
/// standalone Python AES-128 validated against the NIST SP 800-38A vectors —
/// not by running this crate.
#[test]
fn authentication_key_and_hash_match_the_csharp_known_answer() {
    let auth = must(generate_auth_infos("USER@example.org", "password"));

    assert_eq!(
        auth.password_aes_key,
        hex("640339725E6EBD13A25F0052129F7CB1")
    );
    assert_eq!(auth.password_hash, "kZCVurgWq0s");
}

#[test]
fn decrypt_attributes_decodes_the_fingerprint_modification_time() {
    let key: Vec<u8> = (1..=16).collect();
    let mut fingerprint = vec![0; 16];
    fingerprint.extend_from_slice(&[4, 0xD2, 0x02, 0x96, 0x49]);
    let json = must(serde_json::to_vec(&serde_json::json!({
        "n": "dated-file.txt",
        "c": mega_client::encoding::encode_base64_url(&fingerprint)
    })));
    let mut plaintext = b"MEGA".to_vec();
    plaintext.extend_from_slice(&json);
    plaintext.resize(plaintext.len().div_ceil(16) * 16, 0);
    let ciphertext = must(aes_cbc_encrypt(&plaintext, &key, &[0; 16]));

    let attributes = must(decrypt_attributes(&ciphertext, &key));

    assert_eq!(attributes.modification_time, Some(1_234_567_890));
}

#[test]
fn decrypt_attributes_rejects_malformed_fingerprints_like_the_csharp_deserializer() {
    let key: Vec<u8> = (1..=16).collect();
    // C# DeserializeToLong rejects a byte count above sizeof(UInt64) and a
    // fingerprint too short to hold the declared value bytes.
    for fingerprint in [
        [vec![0; 16], vec![9, 1, 2, 3, 4, 5, 6, 7, 8, 9]].concat(),
        vec![0; 16],
        [vec![0; 16], vec![5, 1, 2]].concat(),
    ] {
        let json = must(serde_json::to_vec(&serde_json::json!({
            "n": "dated-file.txt",
            "c": mega_client::encoding::encode_base64_url(&fingerprint)
        })));
        let mut plaintext = b"MEGA".to_vec();
        plaintext.extend_from_slice(&json);
        plaintext.resize(plaintext.len().div_ceil(16) * 16, 0);
        let ciphertext = must(aes_cbc_encrypt(&plaintext, &key, &[0; 16]));

        assert!(decrypt_attributes(&ciphertext, &key).is_err());
    }
}

fn hex(input: &str) -> Vec<u8> {
    input
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            let text = std::str::from_utf8(pair)
                .unwrap_or_else(|error| panic!("test vector must be valid ASCII: {error}"));
            u8::from_str_radix(text, 16)
                .unwrap_or_else(|error| panic!("test vector must be hexadecimal: {error}"))
        })
        .collect()
}

fn must<T, E: Debug>(result: Result<T, E>) -> T {
    result.unwrap_or_else(|error| panic!("unexpected error: {error:?}"))
}
