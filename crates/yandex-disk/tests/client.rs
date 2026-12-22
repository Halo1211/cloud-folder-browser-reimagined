use serde_json::json;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};
use yandex_disk::{ClientError, RestClient};

#[tokio::test]
async fn get_resource_encodes_path_and_sends_oauth_header() -> Result<(), Box<dyn std::error::Error>>
{
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/disk/resources"))
        .and(query_param("path", "disk:/A file/é"))
        .and(query_param("limit", "3"))
        .and(header("authorization", "OAuth test-token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "name": "file.bin",
            "path": "disk:/A file/é",
            "size": 73,
            "type": "file"
        })))
        .mount(&server)
        .await;

    let client = RestClient::with_base_url("test-token", server.uri())?;
    let resource = client
        .get_resource("disk:/A file/é", None, Some(3), None, None, None, false)
        .await?;

    assert_eq!(resource.name, "file.bin");
    assert_eq!(resource.size, 73);
    Ok(())
}

#[tokio::test]
async fn get_public_resource_does_not_send_oauth_header() -> Result<(), Box<dyn std::error::Error>>
{
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/disk/public/resources"))
        .and(query_param("public_key", "public/key"))
        .and(query_param("path", "/Folder/file.bin"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "public_key": "public/key",
            "path": "/",
            "total": 0,
            "_embedded": {"items": []}
        })))
        .mount(&server)
        .await;

    let client = RestClient::with_base_url("secret", server.uri())?;
    client
        .get_public_resource(
            "public/key",
            Some("/Folder/file.bin"),
            None,
            None,
            None,
            None,
            None,
            false,
        )
        .await?;
    Ok(())
}

#[tokio::test]
async fn api_error_body_is_preserved_in_typed_error() -> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/disk/resources"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({
            "message": "Resource not found",
            "description": "The requested path does not exist.",
            "error": "DiskNotFoundError"
        })))
        .mount(&server)
        .await;

    let client = RestClient::with_base_url("token", server.uri())?;
    let result = client
        .get_resource("/missing", None, None, None, None, None, false)
        .await;

    assert!(matches!(
        result,
        Err(ClientError::Api(ref error))
            if error.message.as_deref() == Some("Resource not found")
                && error.error.as_deref() == Some("DiskNotFoundError")
    ));
    Ok(())
}

#[tokio::test]
async fn delete_resource_accepts_a_no_content_response() -> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path("/v1/disk/resources"))
        .and(query_param("path", "disk:/gone"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&server)
        .await;

    let client = RestClient::with_base_url("token", server.uri())?;
    let link = client.delete_resource("disk:/gone", false, None).await?;

    assert_eq!(link.href, None);
    assert_eq!(link.method, None);
    Ok(())
}

#[tokio::test]
async fn disk_request_supports_fields_query() -> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/disk/"))
        .and(query_param("fields", "total_space,used_space"))
        .and(header("authorization", "OAuth token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "total_space": 1000, "used_space": 200
        })))
        .mount(&server)
        .await;

    let client = RestClient::with_base_url("token", server.uri())?;
    let disk = client
        .get_disk(Some(&["total_space", "used_space"]))
        .await?;

    assert_eq!(disk.total_space, 1000);
    assert_eq!(disk.used_space, 200);
    Ok(())
}

#[tokio::test]
async fn operation_status_uses_encoded_operations_endpoint_without_query()
-> Result<(), Box<dyn std::error::Error>> {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status": "success"})))
        .mount(&server)
        .await;

    let client = RestClient::with_base_url("token", server.uri())?;
    let operation = client.get_operation_status("op/ id?").await?;
    let requests = server
        .received_requests()
        .await
        .ok_or("mock server did not receive a request")?;

    assert_eq!(
        operation.status,
        yandex_disk::models::OperationStatus::Success
    );
    assert_eq!(requests[0].url.path(), "/v1/disk/operations/op%2F%20id%3F");
    assert_eq!(requests[0].url.query(), None);
    Ok(())
}
