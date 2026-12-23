use mega_client::{
    MegaError,
    crypto::{encrypt_attributes, extract_file_key_parts},
    download::{decrypt_download_data, encrypt_download_data},
    encoding::encode_base64_url,
    transport::{MegaClient, MegaTransport, SessionToken},
};
use std::{cell::RefCell, collections::VecDeque, fmt::Debug};

struct FakeTransport {
    responses: RefCell<VecDeque<String>>,
    downloads: RefCell<VecDeque<Vec<u8>>>,
    requested_urls: RefCell<Vec<String>>,
    request_bodies: RefCell<Vec<String>>,
}

impl FakeTransport {
    fn new(
        responses: impl IntoIterator<Item = String>,
        downloads: impl IntoIterator<Item = Vec<u8>>,
    ) -> Self {
        Self {
            responses: RefCell::new(responses.into_iter().collect()),
            downloads: RefCell::new(downloads.into_iter().collect()),
            requested_urls: RefCell::new(Vec::new()),
            request_bodies: RefCell::new(Vec::new()),
        }
    }
}

impl MegaTransport for FakeTransport {
    fn post_json(&self, url: &str, body: &str) -> mega_client::Result<String> {
        self.requested_urls.borrow_mut().push(url.to_owned());
        self.request_bodies.borrow_mut().push(body.to_owned());
        self.responses
            .borrow_mut()
            .pop_front()
            .ok_or_else(|| MegaError::new("mock response queue was empty"))
    }

    fn get_bytes(&self, url: &str) -> mega_client::Result<Vec<u8>> {
        self.requested_urls.borrow_mut().push(url.to_owned());
        self.downloads
            .borrow_mut()
            .pop_front()
            .ok_or_else(|| MegaError::new("mock download queue was empty"))
    }
}

#[test]
fn download_encryption_round_trips_and_rejects_tampered_mac() {
    let file_key: Vec<u8> = (1..=16).collect();
    let iv: Vec<u8> = (17..=24).collect();
    let plaintext: Vec<u8> = (0..=255).cycle().take(131_089).collect();
    let encrypted = must(encrypt_download_data(&plaintext, &file_key, &iv));

    assert_eq!(
        must(decrypt_download_data(
            &encrypted.ciphertext,
            &file_key,
            &iv,
            &encrypted.meta_mac
        )),
        plaintext
    );
    let mut invalid_mac = encrypted.meta_mac;
    invalid_mac[0] ^= 0x80;
    assert!(decrypt_download_data(&encrypted.ciphertext, &file_key, &iv, &invalid_mac).is_err());
}

#[test]
fn empty_download_skips_mac_verification_like_the_csharp_stream() {
    let file_key: Vec<u8> = (1..=16).collect();
    let iv: Vec<u8> = (17..=24).collect();

    let encrypted = must(encrypt_download_data(&[], &file_key, &iv));

    assert!(encrypted.ciphertext.is_empty());
    assert_eq!(encrypted.meta_mac, [0; 8]);
    assert_eq!(
        must(decrypt_download_data(&[], &file_key, &iv, &[0xA5; 8])),
        Vec::<u8>::new()
    );
}

#[test]
fn client_downloads_a_file_link_through_the_injected_transport() {
    let key: Vec<u8> = (1..=16).collect();
    let iv: Vec<u8> = (17..=24).collect();
    let plaintext = b"offline MEGA download fixture";
    let encrypted = must(encrypt_download_data(plaintext, &key, &iv));
    let mut full_key = vec![0_u8; 32];
    for index in 0..8 {
        full_key[index] = key[index] ^ iv[index];
        full_key[index + 16] = iv[index];
    }
    for index in 8..16 {
        full_key[index] = key[index] ^ encrypted.meta_mac[index - 8];
        full_key[index + 16] = encrypted.meta_mac[index - 8];
    }
    let transport = FakeTransport::new(
        [format!(
            r#"[{{"g":"https://download.invalid/object","s":{}}}]"#,
            plaintext.len()
        )],
        [encrypted.ciphertext],
    );
    let mut client = MegaClient::new(transport);
    must(client.login_with_session_token(must(SessionToken::new("session-fixture", vec![0; 16]))));
    let link = format!(
        "https://mega.nz/file/file1#{}",
        encode_base64_url(&full_key)
    );

    assert_eq!(must(client.download_file_link(&link)), plaintext);
    let transport = client.into_transport();
    assert!(transport.requested_urls.borrow()[0].contains("sid=session-fixture"));
    let request: serde_json::Value =
        must(serde_json::from_str(&transport.request_bodies.borrow()[0]));
    assert_eq!(request[0]["a"], "g");
    assert_eq!(request[0]["g"], 1);
    // A plain file link addresses the public handle, not the account node.
    assert_eq!(request[0]["p"], "file1");
    assert_eq!(request[0]["n"], serde_json::Value::Null);
    assert_eq!(
        transport.requested_urls.borrow()[1],
        "https://download.invalid/object"
    );
}

#[test]
fn client_reads_file_metadata_offline_and_includes_session_in_api_call() {
    let full_key: Vec<u8> = (1..=32).collect();
    let (key, _, _) = must(extract_file_key_parts(&full_key));
    let attributes = must(encrypt_attributes("file-from-share.txt", &key));
    let response = format!(
        r#"[{{"g":"https://download.invalid/file","s":123,"at":"{}"}}]"#,
        encode_base64_url(&attributes)
    );
    let transport = FakeTransport::new([response], []);
    let mut client = MegaClient::new(transport);
    must(client.login_with_session_token(must(SessionToken::new("offline-session", vec![0; 16]))));
    let link = format!(
        "https://mega.nz/file/file1#{}",
        encode_base64_url(&full_key)
    );

    let info = must(client.get_file_info_from_folder_share(&link, Some("share1")));
    assert_eq!(info.id, "file1");
    assert_eq!(info.name, "file-from-share.txt");
    assert_eq!(info.size, 123);
    assert!(client.transport().requested_urls.borrow()[0].contains("sid=offline-session"));
    assert!(client.transport().requested_urls.borrow()[0].contains("n=share1"));
    let request: serde_json::Value = must(serde_json::from_str(
        &client.transport().request_bodies.borrow()[0],
    ));
    assert_eq!(request[0]["g"], 1);
    assert_eq!(request[0]["n"], "file1");
}

#[test]
fn client_requires_a_session_before_any_network_request() {
    let transport = FakeTransport::new([], []);
    let mut client = MegaClient::new(transport);

    assert!(
        client
            .get_nodes_from_link("https://mega.nz/folder/share#AQIDBAUGBwgJCgsMDQ4PEA")
            .is_err()
    );
    assert!(client.transport().requested_urls.borrow().is_empty());
}

#[test]
fn logout_sends_the_session_request_and_clears_the_token() {
    let transport = FakeTransport::new([r#"[0]"#.to_owned()], []);
    let mut client = MegaClient::new(transport);
    must(client.login_with_session_token(must(SessionToken::new("offline-session", vec![0; 16]))));

    must(client.logout());

    assert!(!client.is_logged_in());
    assert!(client.session_token().is_none());
    let request: serde_json::Value = must(serde_json::from_str(
        &client.transport().request_bodies.borrow()[0],
    ));
    // "sml" is the logout command; "s" is not.
    assert_eq!(request[0]["a"], "sml");
}

#[test]
fn transport_errors_do_not_include_the_request_url() {
    let transport = mega_client::transport::ReqwestTransport::default();
    let error = transport
        .post_json("http://127.0.0.1:1/cs?sid=SUPERSECRET", "[]")
        .err()
        .unwrap_or_else(|| panic!("connection to port 1 should fail"));
    assert!(!error.to_string().contains("SUPERSECRET"), "{error}");
}

#[test]
fn a_null_api_response_is_retried() {
    let transport = FakeTransport::new(["null".to_owned(), r#"[0]"#.to_owned()], []);
    let mut client = MegaClient::new(transport);
    must(client.login_with_session_token(must(SessionToken::new("offline-session", vec![0; 16]))));

    must(client.logout());

    assert!(!client.is_logged_in());
    assert_eq!(client.transport().request_bodies.borrow().len(), 2);
}

#[test]
fn a_failed_logout_still_clears_the_local_session() {
    let transport = FakeTransport::new([r#"[-18]"#.to_owned()], []);
    let mut client = MegaClient::new(transport);
    must(client.login_with_session_token(must(SessionToken::new("offline-session", vec![0; 16]))));

    assert!(client.logout().is_err());

    assert!(!client.is_logged_in());
    assert!(client.session_token().is_none());
}

#[test]
fn session_tokens_preserve_the_csharp_json_property_names() {
    let token = must(SessionToken::new("serialized-session", vec![7; 16]));
    let encoded = must(serde_json::to_value(&token));

    assert_eq!(encoded["SessionId"], "serialized-session");
    assert_eq!(encoded["MasterKey"].as_array().map(Vec::len), Some(16));
}

fn must<T, E: Debug>(result: std::result::Result<T, E>) -> T {
    result.unwrap_or_else(|error| panic!("unexpected error: {error:?}"))
}
