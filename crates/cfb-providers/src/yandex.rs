use std::collections::HashSet;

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
            if first.resource_type == Some(ResourceType::File) {
                let name = first
                    .name
                    .as_deref()
                    .filter(|name| !name.trim().is_empty())
                    .ok_or_else(|| {
                        ProviderError::invalid_data(
                            "Yandex Disk returned a public file without a name",
                        )
                    })?;
                let link = tokio::select! {
                    _ = cancellation.cancelled() => return Err(ProviderError::Cancelled),
                    result = client.get_public_resource_download_link(public_key, None) => result.map_err(ProviderError::from)?,
                };
                let url = link
                    .href
                    .and_then(|href| Url::parse(&href).ok())
                    .filter(|url| matches!(url.scheme(), "https" | "http"))
                    .ok_or_else(|| {
                        ProviderError::invalid_data("Yandex Disk returned no usable download link")
                    })?;
                let size = first.size.filter(|size| *size >= 0);
                let mut file =
                    CloudFile::new(name, root.created, root.modified, size.unwrap_or_default());
                file.path = format!("/{name}");
                file.public_url = Some(url.to_string());
                file.has_known_size = size.is_some();
                root.path = "/".to_owned();
                root.is_single_file_share = true;
                root.size_top_directory_only = file.size;
                root.add_file(file);
                root.calculate_folder_size();
                if let Some(report) = &progress {
                    report(2);
                }
                return Ok(ProviderLoad::new(root));
            }
            let mut seen_paths = HashSet::from([root.path.clone()]);
            append_pages(
                &client,
                public_key,
                None,
                first,
                &mut root,
                &mut seen_paths,
                cancellation,
            )
            .await?;
            let mut pending: Vec<_> = root
                .subfolders
                .iter_mut()
                .map(|folder| (folder, 1))
                .collect();
            while let Some((folder, depth)) = pending.pop() {
                validate_folder_depth(depth)?;
                let path = folder.path.clone();
                let first = get_page(&client, public_key, Some(&path), 0, cancellation).await?;
                folder.size_top_directory_only = 0;
                append_pages(
                    &client,
                    public_key,
                    Some(&path),
                    first,
                    folder,
                    &mut seen_paths,
                    cancellation,
                )
                .await?;
                pending.extend(folder.subfolders.iter_mut().map(|child| (child, depth + 1)));
            }
            root.calculate_folder_size();
            if cancellation.is_cancelled() {
                return Err(ProviderError::Cancelled);
            }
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
    first: ResourceList,
    folder: &mut CloudFolder,
    seen_paths: &mut HashSet<String>,
    cancellation: &CancellationToken,
) -> Result<(), ProviderError> {
    let mut page = first;
    let mut offset = 0_u32;
    let mut total = 0_u64;
    loop {
        total = total.max(page.total);
        if page.items.is_empty() && u64::from(offset) < total {
            // A short page means the listing is incomplete; returning the
            // partial folder as success would silently hide files.
            return Err(ProviderError::invalid_data(format!(
                "Yandex Disk listing stopped after {offset} of {total} items"
            )));
        }
        if total > u64::from(u32::MAX) {
            return Err(ProviderError::invalid_data(
                "Yandex Disk listing exceeds the pagination limit",
            ));
        }
        let page_len = u32::try_from(page.items.len()).ok();
        offset = page_len
            .and_then(|len| offset.checked_add(len))
            .ok_or_else(|| {
                ProviderError::invalid_data("Yandex Disk listing exceeds the pagination limit")
            })?;
        add_resources(folder, &page.items, seen_paths)?;
        if u64::from(offset) >= total {
            return Ok(());
        }
        page = get_page(client, public_key, path, offset, cancellation).await?;
    }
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
    folder.path = list
        .path
        .as_deref()
        .filter(|path| !path.trim().is_empty())
        .unwrap_or("/")
        .to_owned();
    folder.original_string = Some(source.to_string());
    folder.public_key = list
        .public_key
        .clone()
        .or_else(|| Some(public_key.to_owned()));
    folder
}

fn add_resources(
    folder: &mut CloudFolder,
    resources: &[Resource],
    seen_paths: &mut HashSet<String>,
) -> Result<(), ProviderError> {
    for item in resources {
        let path = item
            .path
            .as_deref()
            .filter(|path| !path.trim().is_empty())
            .ok_or_else(|| {
                ProviderError::invalid_data("Yandex Disk returned an item without a path")
            })?;
        if !seen_paths.insert(path.to_owned()) {
            return Err(ProviderError::invalid_data(
                "Yandex Disk returned a duplicate item path",
            ));
        }
        if item.resource_type == Some(ResourceType::Dir) {
            // C# keeps resource names verbatim (CloudFolder(Resource));
            // sanitization happens later at download time.
            let mut child = CloudFolder::new(
                &item.name,
                parse_date(item.created.as_deref()),
                parse_date(item.modified.as_deref()),
                item.size,
            );
            child.path = path.to_owned();
            child.public_key = item.public_key.clone();
            folder.subfolders.push(child);
        } else {
            let mut file = CloudFile::new(
                &item.name,
                parse_date(item.created.as_deref()),
                parse_date(item.modified.as_deref()),
                item.size,
            );
            file.path = path.to_owned();
            file.public_url.clone_from(&item.public_url);
            folder.size_top_directory_only =
                folder.size_top_directory_only.saturating_add(file.size);
            folder.add_file(file);
        }
    }
    Ok(())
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
