use cfb_model::{CloudFile, CloudFolder, min_datetime};
use chrono::{DateTime, Utc};
use tokio_util::sync::CancellationToken;
use url::Url;
use yandex_disk::{
    RestClient,
    models::{Resource, ResourceList, ResourceType},
};

use crate::{
    BoxFuture, CloudFolderProviderV2, CloudProviderCapabilities, CloudProviderDescriptor,
    CloudProviderHealthDefinition, CloudProviderLoadContext, CloudProviderV2, CloudServiceType,
    ProgressCallback, ProviderError, ProviderLoad,
};

const PAGE_SIZE: u32 = 200;
const MAX_FOLDER_DEPTH: usize = 1024;
const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(100);
const API_BASE_URL: &str = "https://cloud-api.yandex.net/";

pub struct YandexPublicFolderProvider {
    client: Option<RestClient>,
}

impl Default for YandexPublicFolderProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl YandexPublicFolderProvider {
    pub fn new() -> Self {
        Self { client: None }
    }
    pub fn with_client(client: RestClient) -> Self {
        Self {
            client: Some(client),
        }
    }
}

impl crate::CloudProviderDescriptor for YandexPublicFolderProvider {
    fn id(&self) -> &str {
        "yandex"
    }
    fn display_name(&self) -> &str {
        "Yandex Disk"
    }
    fn service_type(&self) -> CloudServiceType {
        CloudServiceType::Yadisk
    }
    fn contract_version(&self) -> i32 {
        2
    }
    fn capabilities(&self) -> CloudProviderCapabilities {
        CloudProviderCapabilities::BROWSE
            | CloudProviderCapabilities::DIRECT_DOWNLOAD
            | CloudProviderCapabilities::IMPORT
            | CloudProviderCapabilities::AUTHENTICATION
            | CloudProviderCapabilities::HEALTH_CHECK
    }
    fn account_provider(&self) -> Option<crate::CloudAccountProvider> {
        Some(crate::CloudAccountProvider::YANDEX_DISK)
    }
    fn health_check(&self) -> Option<CloudProviderHealthDefinition> {
        crate::contracts::health(
            "Yadisk",
            "Yandex Disk",
            "https://cloud-api.yandex.net/v1/disk",
        )
    }
    fn can_handle(&self, uri: &Url) -> bool {
        matches!(uri.scheme(), "http" | "https")
            && uri.host_str().is_some_and(|host| {
                host.eq_ignore_ascii_case("yadi.sk")
                    || host.eq_ignore_ascii_case("disk.yandex.com")
                    || host.to_ascii_lowercase().ends_with(".yandex.ru")
            })
    }
}

impl CloudProviderV2 for YandexPublicFolderProvider {}

impl CloudFolderProviderV2 for YandexPublicFolderProvider {
    fn load<'a>(
        &'a self,
        context: &'a CloudProviderLoadContext,
        value: &'a str,
        progress: Option<ProgressCallback>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ProviderLoad, ProviderError>> {
        Box::pin(async move {
            let source =
                Url::parse(value).map_err(|error| ProviderError::invalid_url(error.to_string()))?;
            if !self.can_handle(&source) {
                return Err(ProviderError::invalid_input(
                    "This is not a supported Yandex Disk public link.",
                ));
            }
            if cancellation.is_cancelled() {
                return Err(ProviderError::Cancelled);
            }
            if let Some(report) = &progress {
                report(0);
            }
            let http = crate::contracts::resolve_http_client(
                context,
                self.client.as_ref().map(RestClient::http_client),
                REQUEST_TIMEOUT,
                true,
            );
            let client = if let Some(client) = &self.client {
                client.with_http_client_override(http)
            } else {
                RestClient::with_http_client(http, None, API_BASE_URL)
                    .map_err(ProviderError::from)?
            };
            let public_key = source.as_str();
            let first = get_page(&client, public_key, None, 0, cancellation).await?;
            let mut root = folder_from_resource_list(&first, public_key, &source);
            append_pages(&client, public_key, None, &first, &mut root, cancellation).await?;
            let mut pending: Vec<(String, usize)> = root
                .subfolders
                .iter()
                .map(|folder| (folder.path.clone(), 1))
                .collect();
            while let Some((path, depth)) = pending.pop() {
                validate_folder_depth(depth)?;
                let first = get_page(&client, public_key, Some(&path), 0, cancellation).await?;
                let Some(folder) = find_folder_mut(&mut root, &path) else {
                    return Err(ProviderError::invalid_data(
                        "Yandex Disk folder path disappeared during loading",
                    ));
                };
                folder.subfolders.clear();
                folder.files.clear();
                folder.size_top_directory_only = 0;
                add_resources(folder, &first.items);
                append_pages(
                    &client,
                    public_key,
                    Some(&path),
                    &first,
                    folder,
                    cancellation,
                )
                .await?;
                pending.extend(
                    folder
                        .subfolders
                        .iter()
                        .map(|child| (child.path.clone(), depth + 1)),
                );
            }
            root.calculate_folder_size();
            if let Some(report) = &progress {
                report(2);
            }
            Ok(ProviderLoad::new(root))
        })
    }
}

async fn get_page(
    client: &RestClient,
    public_key: &str,
    path: Option<&str>,
    offset: u32,
    cancellation: &CancellationToken,
) -> Result<ResourceList, ProviderError> {
    tokio::select! {
        _ = cancellation.cancelled() => Err(ProviderError::Cancelled),
        result = client.get_public_resource(public_key, path, None, Some(PAGE_SIZE), Some(offset), None, None, false) =>
            result.map_err(ProviderError::from),
    }
}

async fn append_pages(
    client: &RestClient,
    public_key: &str,
    path: Option<&str>,
    first: &ResourceList,
    folder: &mut CloudFolder,
    cancellation: &CancellationToken,
) -> Result<(), ProviderError> {
    let mut offset = u32::try_from(first.items.len()).unwrap_or(u32::MAX);
    let mut total = first.total;
    while u64::from(offset) < total {
        let page = get_page(client, public_key, path, offset, cancellation).await?;
        if page.items.is_empty() {
            // A short page means the listing is incomplete; returning the
            // partial folder as success would silently hide files.
            return Err(ProviderError::invalid_data(format!(
                "Yandex Disk listing stopped after {offset} of {total} items"
            )));
        }
        total = total.max(page.total);
        add_resources(folder, &page.items);
        offset = offset.saturating_add(u32::try_from(page.items.len()).unwrap_or(u32::MAX));
    }
    Ok(())
}

fn find_folder_mut<'a>(root: &'a mut CloudFolder, path: &str) -> Option<&'a mut CloudFolder> {
    let mut pending = vec![root];
    while let Some(folder) = pending.pop() {
        if folder.path == path {
            return Some(folder);
        }
        pending.extend(folder.subfolders.iter_mut());
    }
    None
}

fn validate_folder_depth(depth: usize) -> Result<(), ProviderError> {
    if depth > MAX_FOLDER_DEPTH {
        Err(ProviderError::invalid_data(
            "Yandex Disk folder tree exceeds maximum depth",
        ))
    } else {
        Ok(())
    }
}

fn folder_from_resource_list(list: &ResourceList, public_key: &str, source: &Url) -> CloudFolder {
    let mut folder = CloudFolder::new(
        list.name.as_deref().unwrap_or_default(),
        parse_date(list.created.as_deref()),
        parse_date(list.modified.as_deref()),
        0,
    );
    folder
        .path
        .clone_from(&list.path.as_deref().unwrap_or_default().to_owned());
    folder.original_string = Some(source.to_string());
    folder.public_key = list
        .public_key
        .clone()
        .or_else(|| Some(public_key.to_owned()));
    add_resources(&mut folder, &list.items);
    folder
}

fn add_resources(folder: &mut CloudFolder, resources: &[Resource]) {
    for item in resources {
        if item.resource_type == Some(ResourceType::Dir) {
            // C# keeps resource names verbatim (CloudFolder(Resource));
            // sanitization happens later at download time.
            let mut child = CloudFolder::new(
                &item.name,
                parse_date(item.created.as_deref()),
                parse_date(item.modified.as_deref()),
                item.size,
            );
            child
                .path
                .clone_from(&item.path.as_deref().unwrap_or_default().to_owned());
            child.public_key = item.public_key.clone();
            folder.subfolders.push(child);
        } else {
            let mut file = CloudFile::new(
                &item.name,
                parse_date(item.created.as_deref()),
                parse_date(item.modified.as_deref()),
                item.size,
            );
            file.path
                .clone_from(&item.path.as_deref().unwrap_or_default().to_owned());
            file.public_url.clone_from(&item.public_url);
            folder.size_top_directory_only =
                folder.size_top_directory_only.saturating_add(file.size);
            folder.files.push(file);
        }
    }
}

fn parse_date(value: Option<&str>) -> DateTime<Utc> {
    value
        .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
        .map(|date| date.with_timezone(&Utc))
        .unwrap_or_else(min_datetime)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yandex_folder_depth_limit_accepts_limit_and_rejects_next_level() {
        assert!(validate_folder_depth(MAX_FOLDER_DEPTH).is_ok());
        assert!(matches!(
            validate_folder_depth(MAX_FOLDER_DEPTH + 1),
            Err(ProviderError::InvalidData(message)) if message.contains("maximum depth")
        ));
    }
}
