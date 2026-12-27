use std::collections::HashMap;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use reqwest::Url;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use webdav_client::{Client, Item, WebDavError, parse_multistatus};

const EMPTY_MULTISTATUS: &str = r#"<d:multistatus xmlns:d="DAV:" />"#;
const ROOT_RESPONSE: &str = r#"<d:multistatus xmlns:d="DAV:">
  <d:response><d:href>/dav/</d:href><d:propstat><d:prop>
    <d:resourcetype><d:collection /></d:resourcetype>
  </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
</d:multistatus>"#;
const ROOT_RESPONSE_WITHOUT_TRAILING_SLASH: &str = r#"<d:multistatus xmlns:d="DAV:">
  <d:response><d:href>/dav</d:href><d:propstat><d:prop>
    <d:resourcetype><d:collection /></d:resourcetype>
  </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
</d:multistatus>"#;
const ROOT_RESPONSE_WITH_SPACE: &str = r#"<d:multistatus xmlns:d="DAV:">
  <d:response><d:href>/dav/My%20Share/</d:href><d:propstat><d:prop>
    <d:resourcetype><d:collection /></d:resourcetype>
  </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
</d:multistatus>"#;

fn must<T, E: std::fmt::Debug>(result: Result<T, E>, context: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{context}: {error:?}"),
    }
}

#[derive(Debug)]
struct CapturedRequest {
    line: String,
    headers: HashMap<String, String>,
}

type MockResponse = (u16, &'static str, Vec<(String, String)>);
type MockResponseBytes = (u16, Vec<u8>, Vec<(String, String)>);

async fn mock_server(
    responses: Vec<(u16, &'static str)>,
) -> io::Result<(String, tokio::task::JoinHandle<Vec<CapturedRequest>>)> {
    mock_server_with_headers(
        responses
            .into_iter()
            .map(|(status, body)| (status, body, Vec::new()))
            .collect(),
    )
    .await
}

async fn mock_server_with_headers(
    responses: Vec<MockResponse>,
) -> io::Result<(String, tokio::task::JoinHandle<Vec<CapturedRequest>>)> {
    mock_server_with_body_bytes(
        responses
            .into_iter()
            .map(|(status, body, headers)| (status, body.as_bytes().to_vec(), headers))
            .collect(),
    )
    .await
}

async fn mock_server_with_body_bytes(
    responses: Vec<MockResponseBytes>,
) -> io::Result<(String, tokio::task::JoinHandle<Vec<CapturedRequest>>)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let handle = tokio::spawn(async move {
        let mut captured = Vec::new();
        for (status, body, response_headers) in responses {
            let (mut stream, _) = must(listener.accept().await, "test listener accepts client");
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            loop {
                let count = must(stream.read(&mut buffer).await, "request is readable");
                if count == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..count]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    break;
                }
            }
            let text = String::from_utf8_lossy(&request);
            let mut lines = text.split("\r\n");
            let line = lines.next().unwrap_or_default().to_owned();
            let headers = lines
                .take_while(|line| !line.is_empty())
                .filter_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    Some((key.to_ascii_lowercase(), value.trim().to_owned()))
                })
                .collect();
            captured.push(CapturedRequest { line, headers });
            let reason = match status {
                200 => "OK",
                207 => "Multi-Status",
                401 => "Unauthorized",
                404 => "Not Found",
                500 => "Internal Server Error",
                _ => "Test Response",
            };
            let mut response = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            for (name, value) in response_headers {
                response.push_str(&format!("{name}: {value}\r\n"));
            }
            response.push_str("\r\n");
            stream
                .write_all(response.as_bytes())
                .await
                .unwrap_or_else(|error| panic!("test response headers are writable: {error}"));
            // A cancelled streaming download may drop the connection before
            // the whole body is written; a broken pipe here is expected.
            let _ = stream.write_all(&body).await;
        }
        captured
    });
    Ok((format!("http://{address}"), handle))
}

#[tokio::test]
async fn large_webdav_listing_returns_every_item() -> Result<(), Box<dyn std::error::Error>> {
    use std::fmt::Write as _;
    let mut xml = String::from(r#"<d:multistatus xmlns:d="DAV:">"#);
    for index in 0..12_000 {
        write!(
            xml,
            "<d:response><d:href>/share/{index}.txt</d:href></d:response>"
        )?;
    }
    xml.push_str("</d:multistatus>");
    let (base, server) =
        mock_server_with_body_bytes(vec![(207, xml.into_bytes(), Vec::new())]).await?;
    let items = Client::new(base)?
        .with_base_path("/share/")
        .list_shared("", Some(1))
        .await?;
    server.await?;
    assert_eq!(items.len(), 12_000);
    assert_eq!(items[11_999].href, "/share/11999.txt");
    Ok(())
}

#[tokio::test]
async fn webdav_listing_rejects_a_body_above_its_limit() -> Result<(), Box<dyn std::error::Error>> {
    let body = vec![b' '; 32 * 1024 * 1024 + 1];
    let (base, server) = mock_server_with_body_bytes(vec![(207, body, Vec::new())]).await?;
    let response = Client::new(base)?
        .with_base_path("/share/")
        .list_shared("", Some(1))
        .await;
    server.await?;
    assert!(
        matches!(response, Err(WebDavError::InvalidResponse(message)) if message.contains("byte limit"))
    );
    Ok(())
}

#[test]
fn well_formed_html_is_rejected_as_a_dav_listing() {
    assert!(matches!(
        parse_multistatus("<html><body>Sign in</body></html>"),
        Err(WebDavError::InvalidXml(_))
    ));
}

#[test]
fn parser_preserves_successful_metadata_and_skips_failed_properties() {
    let xml = r#"
        <d:multistatus xmlns:d="DAV:">
          <d:response>
            <d:href>/root/folder/</d:href>
            <d:propstat><d:prop>
              <d:displayname>Folder</d:displayname>
              <d:resourcetype><d:collection /></d:resourcetype>
              <d:getcontentlength>12</d:getcontentlength>
              <d:getetag>"folder-tag"</d:getetag>
              <d:hidden>1</d:hidden>
              <d:creationdate>2024-01-02T03:04:05Z</d:creationdate>
            </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
            <d:propstat><d:prop><d:displayname>Wrong</d:displayname></d:prop>
              <d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>
          </d:response>
          <d:response><d:href>/root/file%23name.txt</d:href>
            <d:propstat><d:prop><d:getcontenttype>text/plain</d:getcontenttype>
              <d:getcontentlength>7</d:getcontentlength></d:prop>
              <d:status>HTTP/1.1 200 OK</d:status></d:propstat>
          </d:response>
        </d:multistatus>
    "#;
    let items = must(parse_multistatus(xml), "well-formed DAV XML parses");

    assert_eq!(items.len(), 2);
    assert_eq!(items[0].href, "/root/folder/");
    assert_eq!(items[0].display_name.as_deref(), Some("Folder"));
    assert!(items[0].is_collection);
    assert_eq!(items[0].content_length, Some(12));
    assert_eq!(items[0].etag.as_deref(), Some("\"folder-tag\""));
    assert!(items[0].is_hidden);
    assert!(items[0].creation_date.is_some());
    assert_eq!(items[1].href, "/root/file%23name.txt");
    assert_eq!(items[1].content_type.as_deref(), Some("text/plain"));
    assert_eq!(items[1].content_length, Some(7));
}

#[test]
fn parser_rejects_malformed_xml() {
    assert!(matches!(
        parse_multistatus("<d:multistatus"),
        Err(WebDavError::InvalidXml(_))
    ));
}

#[test]
fn parser_treats_timezone_free_dates_as_utc() {
    let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response><d:href>/file</d:href><d:propstat><d:prop>
        <d:creationdate>2024-01-02T03:04:05</d:creationdate>
        <d:getlastmodified>2024-01-02 03:04:05</d:getlastmodified>
      </d:prop></d:propstat></d:response>
    </d:multistatus>"#;

    let items = must(parse_multistatus(xml), "timezone-free dates parse");
    let item = &items[0];
    assert_eq!(
        item.creation_date.map(|date| date.to_rfc3339()),
        Some("2024-01-02T03:04:05+00:00".to_owned())
    );
    assert_eq!(
        item.last_modified.map(|date| date.to_rfc3339()),
        Some("2024-01-02T03:04:05+00:00".to_owned())
    );
}

#[test]
fn parser_keeps_valid_date_when_a_later_duplicate_is_malformed() {
    let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response><d:href>/file</d:href>
        <d:propstat><d:prop>
          <d:creationdate>2024-01-02T03:04:05Z</d:creationdate>
          <d:getlastmodified>2024-01-02T03:04:05Z</d:getlastmodified>
        </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
        <d:propstat><d:prop>
          <d:creationdate>garbage</d:creationdate>
          <d:getlastmodified>also garbage</d:getlastmodified>
        </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>
      </d:response>
    </d:multistatus>"#;

    let items = must(parse_multistatus(xml), "duplicate date properties parse");
    assert_eq!(
        items[0].creation_date.map(|date| date.to_rfc3339()),
        Some("2024-01-02T03:04:05+00:00".to_owned())
    );
    assert_eq!(
        items[0].last_modified.map(|date| date.to_rfc3339()),
        Some("2024-01-02T03:04:05+00:00".to_owned())
    );
}

#[test]
fn parser_skips_response_without_href_independently() {
    let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response><d:propstat><d:prop><d:getcontentlength>1</d:getcontentlength></d:prop></d:propstat></d:response>
      <d:response><d:href>/valid</d:href></d:response>
    </d:multistatus>"#;

    let items = must(parse_multistatus(xml), "responses without href are skipped");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].href, "/valid");
}

#[test]
fn parser_treats_missing_propstat_status_as_success() {
    let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response><d:href>/file</d:href><d:propstat><d:prop>
        <d:getcontentlength>4</d:getcontentlength>
      </d:prop></d:propstat></d:response>
    </d:multistatus>"#;

    let items = must(
        parse_multistatus(xml),
        "missing propstat status is successful",
    );
    assert_eq!(items[0].content_length, Some(4));
}

#[test]
fn parser_treats_hidden_zero_as_false_and_preserves_plus_in_name() {
    // Mirrors WebDavListing_PreservesPlusAndHonorsHiddenFalse in the C# suite.
    let xml = r#"<d:multistatus xmlns:d="DAV:">
      <d:response><d:href>/a+b.bin</d:href><d:propstat><d:prop>
        <d:ishidden>0</d:ishidden><d:getcontentlength>4</d:getcontentlength>
      </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    </d:multistatus>"#;

    let items = must(parse_multistatus(xml), "hidden zero parses");
    assert!(!items[0].is_hidden);
    assert_eq!(items[0].display_name.as_deref(), Some("a+b.bin"));
    assert_eq!(items[0].content_length, Some(4));
}

#[tokio::test]
async fn shared_listing_encodes_utf8_path_and_sends_basic_credentials() {
    let responses = vec![(207, EMPTY_MULTISTATUS)];
    let (server, requests) = must(mock_server(responses).await, "mock server starts");
    let client = Client::new(server)
        .unwrap_or_else(|error| panic!("valid server URL: {error}"))
        .with_base_path("/public.php/webdav/")
        .with_credentials("share", "päss_日本");

    let items = client
        .list_shared("/Library+A/日本/", Some(1))
        .await
        .unwrap_or_else(|error| panic!("shared folder listing succeeds: {error}"));
    assert!(items.is_empty());

    let requests = must(requests.await, "mock server exits");
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].line,
        "PROPFIND /public.php/webdav/Library%2BA/%E6%97%A5%E6%9C%AC/ HTTP/1.1"
    );
    assert_eq!(
        requests[0].headers.get("authorization").map(String::as_str),
        Some("Basic c2hhcmU6cMOkc3Nf5pel5pys")
    );
    assert_eq!(
        requests[0].headers.get("depth").map(String::as_str),
        Some("1")
    );
}

#[tokio::test]
async fn shared_listing_excludes_the_requested_parent_collection() {
    const LISTING: &str = r#"<d:multistatus xmlns:d="DAV:">
      <d:response><d:href>/public.php/webdav/Library%2BA/</d:href>
        <d:propstat><d:prop><d:resourcetype><d:collection /></d:resourcetype></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
      <d:response><d:href>/public.php/webdav/Library+A/child/</d:href>
        <d:propstat><d:prop><d:resourcetype><d:collection /></d:resourcetype></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    </d:multistatus>"#;
    let (server, requests) = must(
        mock_server(vec![(207, LISTING)]).await,
        "mock server starts",
    );
    let client = Client::new(server)
        .unwrap_or_else(|error| panic!("valid server URL: {error}"))
        .with_base_path("/public.php/webdav/");

    let items = client
        .list_shared("/Library+A/", Some(1))
        .await
        .unwrap_or_else(|error| panic!("shared folder listing succeeds: {error}"));

    assert_eq!(items.len(), 1);
    assert!(items[0].href.ends_with("/child/"));
    let _ = must(requests.await, "mock server exits");
}

#[tokio::test]
async fn listing_a_relative_path_under_an_escaped_base_path_encodes_once() {
    let (server, requests) = must(
        mock_server(vec![
            (207, ROOT_RESPONSE_WITH_SPACE),
            (207, EMPTY_MULTISTATUS),
        ])
        .await,
        "mock server starts",
    );
    let client = Client::new(server)
        .unwrap_or_else(|error| panic!("valid server URL: {error}"))
        .with_base_path("/dav/My Share/");

    let items = client
        .list("sub", Some(1))
        .await
        .unwrap_or_else(|error| panic!("listing succeeds: {error}"));

    assert!(items.is_empty());
    let requests = must(requests.await, "mock server exits");
    // The base path's escape must not become %2520.
    assert_eq!(requests[1].line, "PROPFIND /dav/My%20Share/sub/ HTTP/1.1");
}

#[tokio::test]
async fn partial_download_rejects_a_body_shorter_than_the_requested_range() {
    let (server, requests) = must(
        mock_server(vec![(207, ROOT_RESPONSE), (206, "ab")]).await,
        "mock server starts",
    );
    let client = Client::new(server)
        .unwrap_or_else(|error| panic!("valid server URL: {error}"))
        .with_base_path("/dav/");

    let result = client.download_partial("file.bin", 0, 2).await;

    assert!(
        matches!(result, Err(WebDavError::InvalidResponse(_))),
        "{result:?}"
    );
    let _ = must(requests.await, "mock server exits");
}

#[tokio::test]
async fn listing_only_treats_base_path_prefix_as_same_segment() {
    let (server, requests) = must(
        mock_server(vec![
            (207, ROOT_RESPONSE_WITHOUT_TRAILING_SLASH),
            (207, EMPTY_MULTISTATUS),
        ])
        .await,
        "mock server starts",
    );
    let client = Client::new(server)
        .unwrap_or_else(|error| panic!("valid server URL: {error}"))
        .with_base_path("/dav/");

    let items = client
        .list("/dav2/x", Some(1))
        .await
        .unwrap_or_else(|error| panic!("listing succeeds: {error}"));

    assert!(items.is_empty());
    let requests = must(requests.await, "mock server exits");
    assert_eq!(requests[1].line, "PROPFIND /dav/dav2/x/ HTTP/1.1");
}

#[tokio::test]
async fn listing_returns_http_status_for_server_errors() {
    let (server, requests) = must(
        mock_server(vec![(207, ROOT_RESPONSE), (500, "failure")]).await,
        "mock server starts",
    );
    let client = Client::new(server)
        .unwrap_or_else(|error| panic!("valid server URL: {error}"))
        .with_base_path("/dav/");

    let result = client.list("/", Some(1)).await;
    assert!(matches!(
        result,
        Err(WebDavError::HttpStatus { status: 500, .. })
    ));
    let _ = must(requests.await, "mock server exits");
}

#[tokio::test]
async fn partial_download_sends_the_requested_range_header() {
    // A range request is answered with 206; a 200 would be the whole file.
    let (server, requests) = must(
        mock_server(vec![(207, ROOT_RESPONSE), (206, "123")]).await,
        "mock server starts",
    );
    let client = Client::new(server)
        .unwrap_or_else(|error| panic!("valid server URL: {error}"))
        .with_base_path("/dav/");

    let content = client
        .download_partial("file.bin", 3, 5)
        .await
        .unwrap_or_else(|error| panic!("partial download succeeds: {error}"));
    assert_eq!(content, b"123");

    let requests = must(requests.await, "mock server exits");
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].line, "GET /dav/file.bin HTTP/1.1");
    assert_eq!(
        requests[1].headers.get("range").map(String::as_str),
        Some("bytes=3-5")
    );
    assert_eq!(
        requests[1].headers.get("translate").map(String::as_str),
        Some("f")
    );
}

#[tokio::test]
async fn streaming_download_writes_bytes_reports_progress_and_sends_range() {
    let (server, requests) = must(
        mock_server(vec![(207, ROOT_RESPONSE), (206, "123")]).await,
        "mock server starts",
    );
    let client = Client::new(server)
        .unwrap_or_else(|error| panic!("valid server URL: {error}"))
        .with_base_path("/dav/");
    let mut output = Vec::new();
    let mut progress = Vec::new();

    client
        .download_to_writer(
            "file.bin",
            &mut output,
            Some((3, 5)),
            |downloaded, total| progress.push((downloaded, total)),
            CancellationToken::new(),
        )
        .await
        .unwrap_or_else(|error| panic!("streaming download succeeds: {error}"));

    assert_eq!(output, b"123");
    assert_eq!(progress, vec![(3, Some(3))]);
    let requests = must(requests.await, "mock server exits");
    assert_eq!(
        requests[1].headers.get("range").map(String::as_str),
        Some("bytes=3-5")
    );
}

#[tokio::test]
async fn streaming_download_honors_a_cancelled_token_before_requesting() {
    let (server, requests) = must(mock_server(vec![]).await, "mock server starts");
    let client = Client::new(server)
        .unwrap_or_else(|error| panic!("valid server URL: {error}"))
        .with_base_path("/dav/");
    let token = CancellationToken::new();
    token.cancel();
    let mut output = Vec::new();

    let result = client
        .download_to_writer("file.bin", &mut output, None, |_, _| {}, token)
        .await;

    assert!(matches!(result, Err(WebDavError::Cancelled)));
    assert!(output.is_empty());
    assert!(must(requests.await, "mock server exits").is_empty());
}

#[tokio::test]
async fn streaming_download_stops_when_cancelled_after_progress() {
    let responses = vec![
        (207, ROOT_RESPONSE.as_bytes().to_vec(), Vec::new()),
        (200, vec![b'x'; 1024 * 1024], Vec::new()),
    ];
    let (server, requests) = must(
        mock_server_with_body_bytes(responses).await,
        "mock server starts",
    );
    let client = Client::new(server)
        .unwrap_or_else(|error| panic!("valid server URL: {error}"))
        .with_base_path("/dav/");
    let token = CancellationToken::new();
    let progress_token = token.clone();
    let mut output = Vec::new();

    let result = client
        .download_to_writer(
            "file.bin",
            &mut output,
            None,
            move |_, _| progress_token.cancel(),
            token,
        )
        .await;

    assert!(matches!(result, Err(WebDavError::Cancelled)));
    assert!(!output.is_empty());
    assert!(output.len() < 1024 * 1024);
    let requests = must(requests.await, "mock server exits");
    assert_eq!(requests.len(), 2);
}

#[tokio::test]
async fn streaming_download_cancellation_interrupts_base_discovery() {
    let listener = must(
        TcpListener::bind("127.0.0.1:0").await,
        "test listener binds",
    );
    let address = must(listener.local_addr(), "test listener has an address");
    let (accepted_tx, accepted_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut stream, _) = must(listener.accept().await, "client connects");
        let mut request = Vec::new();
        let mut buffer = [0; 1024];
        loop {
            let count = must(stream.read(&mut buffer).await, "request is readable");
            if count == 0 {
                break;
            }
            request.extend_from_slice(&buffer[..count]);
            if request.windows(4).any(|window| window == b"\r\n\r\n") {
                break;
            }
        }
        assert!(accepted_tx.send(()).is_ok());
        let _ = release_rx.await;
    });
    let client = Client::new(format!("http://{address}"))
        .unwrap_or_else(|error| panic!("valid server URL: {error}"))
        .with_base_path("/dav/");
    let token = CancellationToken::new();
    let request_token = token.clone();
    let request = tokio::spawn(async move {
        let mut output = Vec::new();
        client
            .download_to_writer("file.bin", &mut output, None, |_, _| {}, request_token)
            .await
    });

    must(accepted_rx.await, "base discovery request starts");
    token.cancel();
    let result = tokio::time::timeout(Duration::from_secs(1), request).await;
    let _ = release_tx.send(());
    must(server.await, "test server exits");

    let joined = must(
        must(result, "cancellation completes promptly"),
        "streaming download task exits",
    );
    assert!(matches!(joined, Err(WebDavError::Cancelled)));
}

#[tokio::test]
async fn downloads_automatically_decompress_gzip_and_deflate() {
    let gzip = vec![
        31, 139, 8, 0, 3, 228, 27, 107, 2, 255, 75, 206, 207, 45, 40, 74, 45, 46, 78, 77, 81, 40,
        72, 172, 204, 201, 79, 76, 1, 0, 36, 26, 216, 213, 18, 0, 0, 0,
    ];
    let deflate = vec![
        120, 156, 75, 206, 207, 45, 40, 74, 45, 46, 78, 77, 81, 40, 72, 172, 204, 201, 79, 76, 1,
        0, 69, 197, 7, 64,
    ];

    for (encoding, body) in [("gzip", gzip), ("deflate", deflate)] {
        let responses = vec![
            (207, ROOT_RESPONSE.as_bytes().to_vec(), Vec::new()),
            (
                200,
                body,
                vec![("Content-Encoding".to_owned(), encoding.to_owned())],
            ),
        ];
        let (server, requests) = must(
            mock_server_with_body_bytes(responses).await,
            "mock server starts",
        );
        let client = Client::new(server)
            .unwrap_or_else(|error| panic!("valid server URL: {error}"))
            .with_base_path("/dav/");

        let downloaded = client
            .download("file.bin")
            .await
            .unwrap_or_else(|error| panic!("compressed download succeeds: {error}"));

        assert_eq!(downloaded, b"compressed payload");
        let requests = must(requests.await, "mock server exits");
        assert_eq!(requests.len(), 2);
        assert!(
            requests[1]
                .headers
                .get("accept-encoding")
                .is_some_and(|header| header.contains(encoding))
        );
    }
}

#[tokio::test]
async fn non_shared_listing_excludes_the_requested_parent_collection() {
    const LISTING: &str = r#"<d:multistatus xmlns:d="DAV:">
      <d:response><d:href>/dav/folder/</d:href>
        <d:propstat><d:prop><d:resourcetype><d:collection /></d:resourcetype></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
      <d:response><d:href>/dav/folder/child/</d:href>
        <d:propstat><d:prop><d:resourcetype><d:collection /></d:resourcetype></d:prop>
          <d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
    </d:multistatus>"#;
    let (server, requests) = must(
        mock_server(vec![(207, ROOT_RESPONSE), (207, LISTING)]).await,
        "mock server starts",
    );
    let client = Client::new(server)
        .unwrap_or_else(|error| panic!("valid server URL: {error}"))
        .with_base_path("/dav/");

    let items = client
        .list("folder", Some(1))
        .await
        .unwrap_or_else(|error| panic!("folder listing succeeds: {error}"));

    assert_eq!(items.len(), 1);
    assert_eq!(items[0].href, "/dav/folder/child/");
    let _ = must(requests.await, "mock server exits");
}

#[tokio::test]
async fn partial_upload_sends_an_inclusive_content_range_for_the_body() {
    let (server, requests) = must(
        mock_server(vec![(207, ROOT_RESPONSE), (201, "")]).await,
        "mock server starts",
    );
    let client = Client::new(server)
        .unwrap_or_else(|error| panic!("valid server URL: {error}"))
        .with_base_path("/dav/");

    let uploaded = client
        .upload_partial("folder", b"hello", "f.bin", 0, 5)
        .await
        .unwrap_or_else(|error| panic!("partial upload succeeds: {error}"));
    assert!(uploaded);

    let requests = must(requests.await, "mock server exits");
    assert_eq!(requests[1].line, "PUT /dav/folder/f.bin HTTP/1.1");
    assert_eq!(
        requests[1].headers.get("content-range").map(String::as_str),
        Some("bytes 0-4/*")
    );
    assert_eq!(
        requests[1]
            .headers
            .get("content-length")
            .map(String::as_str),
        Some("5")
    );
}

#[tokio::test]
async fn create_directory_maps_conflict_to_conflict_error() {
    let (server, requests) = must(
        mock_server(vec![(207, ROOT_RESPONSE), (409, "conflict")]).await,
        "mock server starts",
    );
    let client = Client::new(server)
        .unwrap_or_else(|error| panic!("valid server URL: {error}"))
        .with_base_path("/dav/");

    let result = client.create_dir("folder", "child").await;
    assert!(matches!(
        result,
        Err(WebDavError::Conflict { status: 409, .. })
    ));

    let requests = must(requests.await, "mock server exits");
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].line, "MKCOL /dav/folder/child HTTP/1.1");
}

#[tokio::test]
async fn shared_listing_does_not_forward_basic_credentials_to_redirected_origin() {
    let (foreign, foreign_requests) = must(
        mock_server(vec![(401, "unauthorized")]).await,
        "foreign mock server starts",
    );
    let (source, source_requests) = must(
        mock_server_with_headers(vec![(
            307,
            "",
            vec![("Location".to_owned(), format!("{foreign}/foreign"))],
        )])
        .await,
        "source mock server starts",
    );
    let client = Client::new(source)
        .unwrap_or_else(|error| panic!("valid server URL: {error}"))
        .with_credentials("fixture", "fixture-secret");

    let result = client.list_shared("/", Some(1)).await;
    assert!(
        matches!(result, Err(WebDavError::HttpStatus { status: 401, .. })),
        "{result:?}"
    );

    let source_requests = must(source_requests.await, "source server exits");
    let foreign_requests = must(foreign_requests.await, "foreign server exits");
    assert_eq!(source_requests.len(), 1);
    assert_eq!(foreign_requests.len(), 1);
    assert!(source_requests[0].headers.contains_key("authorization"));
    assert!(!foreign_requests[0].headers.contains_key("authorization"));
}

#[tokio::test]
async fn redirect_cookie_is_scoped_to_its_path() {
    let (server, requests) = must(
        mock_server_with_headers(vec![
            (
                307,
                "",
                vec![("Location".to_owned(), "/public/".to_owned())],
            ),
            (207, EMPTY_MULTISTATUS, Vec::new()),
        ])
        .await,
        "mock server starts",
    );
    let parsed_server = must(Url::parse(&server), "mock server URL parses");
    let jar = Arc::new(reqwest::cookie::Jar::default());
    jar.add_cookie_str(
        "clearance=fixture; Domain=127.0.0.1; Path=/private",
        &parsed_server,
    );
    let http = must(
        reqwest::Client::builder().cookie_provider(jar).build(),
        "configured HTTP client builds",
    );
    let client = Client::new(server)
        .unwrap_or_else(|error| panic!("valid server URL: {error}"))
        .with_http_client(http);

    let result = client.list_shared("/private/", Some(1)).await;
    assert!(result.is_ok());

    let requests = must(requests.await, "mock server exits");
    assert_eq!(requests.len(), 2);
    assert!(
        requests[0]
            .headers
            .get("cookie")
            .is_some_and(|cookie| cookie.contains("clearance=fixture"))
    );
    assert!(!requests[1].headers.contains_key("cookie"));
}

#[test]
fn item_defaults_match_empty_dav_properties() {
    let item = Item::default();
    assert_eq!(item.href, "");
    assert!(!item.is_collection);
    assert!(!item.is_hidden);
}
