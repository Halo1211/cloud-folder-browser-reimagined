use std::collections::HashMap;
use std::io;
use std::sync::Arc;

use reqwest::Url;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use webdav_client::{Client, Item, WebDavError, parse_multistatus};

const EMPTY_MULTISTATUS: &str = r#"<d:multistatus xmlns:d="DAV:" />"#;
const ROOT_RESPONSE: &str = r#"<d:multistatus xmlns:d="DAV:">
  <d:response><d:href>/dav/</d:href><d:propstat><d:prop>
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
            response.push_str(body);
            stream
                .write_all(response.as_bytes())
                .await
                .unwrap_or_else(|error| panic!("test response is writable: {error}"));
        }
        captured
    });
    Ok((format!("http://{address}"), handle))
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
    let (server, requests) = must(
        mock_server(vec![(207, ROOT_RESPONSE), (200, "123")]).await,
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
