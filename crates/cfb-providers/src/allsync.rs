use std::{collections::BTreeMap, sync::Arc, time::Duration};

use cfb_accounts::ShareCredentialCacheCodec;
use cfb_model::{CloudFile, CloudFolder, min_datetime, paths::get_safe_path_name};
use cfb_net::{CloudflareSession, FlareSolverrClient};
use tokio_util::sync::CancellationToken;
use url::Url;
use webdav_client::{Client as WebDavClient, Item};

use crate::{
    BoxFuture, CloudFolderProviderV2, CloudProviderCapabilities, CloudProviderDescriptor,
    CloudProviderExecutionMode, CloudProviderHealthDefinition, CloudProviderLoadContext,
    CloudProviderV2, CloudServiceType, CredentialBroker, CredentialKind, CredentialPrompt,
    DownloadCredential, ProgressCallback, ProviderError, ProviderLoad,
};

pub type AllsyncPreload =
    dyn Fn(String, bool) -> BoxFuture<'static, Result<bool, ProviderError>> + Send + Sync;
pub type AllsyncLoad = dyn Fn(String, String, Option<ProgressCallback>) -> BoxFuture<'static, Result<i32, ProviderError>>
    + Send
    + Sync;
pub type AllsyncShareId = dyn Fn() -> String + Send + Sync;
pub type AllsyncSavedPassword = dyn Fn() -> String + Send + Sync;
pub type AllsyncLog = dyn Fn(String) + Send + Sync;
pub type AllsyncPasswordLoader = dyn Fn() -> BTreeMap<String, String> + Send + Sync;
pub type AllsyncPasswordSaver =
    dyn Fn(&BTreeMap<String, String>) -> Result<(), ProviderError> + Send + Sync;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllsyncLoadResult {
    pub success: bool,
    pub cancelled: bool,
    pub status_code: u16,
    pub error_message: Option<String>,
}

impl AllsyncLoadResult {
    fn completed() -> Self {
        Self {
            success: true,
            cancelled: false,
            status_code: 200,
            error_message: None,
        }
    }

    fn aborted() -> Self {
        Self {
            success: false,
            cancelled: true,
            status_code: 401,
            error_message: None,
        }
    }

    fn failed(status_code: u16, error_message: Option<String>) -> Self {
        Self {
            success: false,
            cancelled: false,
            status_code,
            error_message,
        }
    }
}

/// UI-independent authentication retry state machine from the legacy host
/// integration. The portable provider below performs WebDAV calls directly.
pub struct AllsyncAuthenticationService {
    preload: Arc<AllsyncPreload>,
    load: Arc<AllsyncLoad>,
    share_id: Arc<AllsyncShareId>,
    saved_password: Arc<AllsyncSavedPassword>,
    log: Option<Arc<AllsyncLog>>,
}

impl AllsyncAuthenticationService {
    pub fn new(
        preload: Arc<AllsyncPreload>,
        load: Arc<AllsyncLoad>,
        share_id: Arc<AllsyncShareId>,
        saved_password: Arc<AllsyncSavedPassword>,
        log: Option<Arc<AllsyncLog>>,
    ) -> Self {
        Self {
            preload,
            load,
            share_id,
            saved_password,
            log,
        }
    }

    pub async fn load_async(
        &self,
        url: &str,
        only_check: bool,
        broker: &dyn CredentialBroker,
        progress: Option<ProgressCallback>,
        cancellation: &CancellationToken,
    ) -> Result<AllsyncLoadResult, ProviderError> {
        if cancellation.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }
        let preloaded = (self.preload)(url.to_owned(), only_check).await?;
        if cancellation.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }
        if !preloaded {
            return Ok(AllsyncLoadResult::failed(0, None));
        }
        if only_check {
            return Ok(AllsyncLoadResult::completed());
        }
        let share_id = (self.share_id)();
        let mut password = (self.saved_password)();
        let mut status = (self.load)(share_id.clone(), password.clone(), progress.clone()).await?;
        let mut attempt = 0_u32;
        let mut saved_rejected = status == 401 && !password.is_empty();
        while status == 401 {
            if cancellation.is_cancelled() {
                return Err(ProviderError::Cancelled);
            }
            attempt = attempt.saturating_add(1);
            if let Some(log) = &self.log {
                log(format!(
                    "AllSync password rejected for {share_id}; requesting credential attempt {attempt}."
                ));
            }
            let prompt = CredentialPrompt {
                provider: "AllSync / Qloud".to_owned(),
                share: share_id.clone(),
                kind: CredentialKind::Password,
                attempt,
                saved_credential_rejected: saved_rejected,
            };
            let response = broker.request(prompt, cancellation).await;
            if cancellation.is_cancelled() {
                return Err(ProviderError::Cancelled);
            }
            password = response.map_or_else(String::new, |credentials| credentials.password);
            if password.is_empty() {
                return Ok(AllsyncLoadResult::aborted());
            }
            status = (self.load)(share_id.clone(), password.clone(), progress.clone()).await?;
            saved_rejected = false;
        }
        let status_code = u16::try_from(status).unwrap_or_default();
        Ok(match status {
            200 => AllsyncLoadResult::completed(),
            403 => AllsyncLoadResult::failed(
                status_code,
                Some("Failed to load folder: Forbidden".to_owned()),
            ),
            500 => AllsyncLoadResult::failed(
                status_code,
                Some("Failed to load folder: Server Error. Try later?".to_owned()),
            ),
            504 => AllsyncLoadResult::failed(
                status_code,
                Some("Failed to load folder: Connection Timeout".to_owned()),
            ),
            _ => AllsyncLoadResult::failed(
                status_code,
                Some(format!("Failed to load folder (error {status}).")),
            ),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllsyncAddress {
    pub source: Url,
    pub authority: String,
    pub share_id: String,
    pub requested_path: String,
}

pub fn parse_allsync_address(value: &str) -> Result<AllsyncAddress, ProviderError> {
    let source =
        Url::parse(value).map_err(|error| ProviderError::invalid_url(error.to_string()))?;
    if !matches!(source.scheme(), "http" | "https") {
        return Err(ProviderError::invalid_input("Invalid AllSync URL."));
    }
    // C# splits with RemoveEmptyEntries, so `https://host/s//key` still
    // yields the share key even though `path_segments()` keeps the empty one.
    let segments: Vec<_> = source
        .path_segments()
        .map(|segments| segments.filter(|segment| !segment.is_empty()).collect())
        .unwrap_or_default();
    let Some(marker) = segments
        .iter()
        .position(|segment| segment.eq_ignore_ascii_case("s"))
    else {
        return Err(ProviderError::invalid_input(
            "The AllSync URL has no public share key.",
        ));
    };
    let share_id = segments
        .get(marker + 1)
        .map(|id| percent_decode(id))
        .unwrap_or_default();
    if share_id.is_empty() {
        return Err(ProviderError::invalid_input(
            "The AllSync URL has no public share key.",
        ));
    }
    let mut path = source
        .query_pairs()
        .find(|(key, _)| key.eq_ignore_ascii_case("path"))
        .map_or_else(|| "/".to_owned(), |(_, value)| value.into_owned())
        .replace('\\', "/");
    if !path.starts_with('/') {
        path.insert(0, '/');
    }
    if !path.ends_with('/') {
        path.push('/');
    }
    let authority = source.origin().ascii_serialization();
    Ok(AllsyncAddress {
        source,
        authority,
        share_id,
        requested_path: path,
    })
}

#[derive(Clone)]
pub struct AllsyncPublicShareProvider {
    load_passwords: Arc<AllsyncPasswordLoader>,
    save_passwords: Arc<AllsyncPasswordSaver>,
    http: Option<reqwest::Client>,
}

impl Default for AllsyncPublicShareProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl AllsyncPublicShareProvider {
    pub fn new() -> Self {
        Self {
            load_passwords: Arc::new(BTreeMap::new),
            save_passwords: Arc::new(|_| Ok(())),
            http: None,
        }
    }

    pub fn with_password_store(
        load: Arc<AllsyncPasswordLoader>,
        save: Arc<AllsyncPasswordSaver>,
    ) -> Self {
        Self {
            load_passwords: load,
            save_passwords: save,
            http: None,
        }
    }

    /// Adapts the account crate's encrypted share-cache codec to an application
    /// settings store. Invalid/legacy cache payloads intentionally load as an
    /// empty map, so a failed cache read never leaks a password to another share.
    pub fn with_encrypted_password_store(
        codec: ShareCredentialCacheCodec,
        load_serialized: Arc<dyn Fn() -> Option<String> + Send + Sync>,
        save_serialized: Arc<dyn Fn(String) + Send + Sync>,
    ) -> Self {
        let load_codec = codec.clone();
        // A cache that exists but cannot be decoded must not be treated as
        // empty: the next save would replace every stored password.
        let cache_unreadable = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let load_unreadable = Arc::clone(&cache_unreadable);
        let load_passwords = Arc::new(move || {
            let serialized = load_serialized();
            match load_codec.deserialize(serialized.as_deref()) {
                Ok(values) => values,
                Err(_) => {
                    load_unreadable.store(true, std::sync::atomic::Ordering::SeqCst);
                    BTreeMap::new()
                }
            }
        });
        // C# `SavePasswords` lets codec exceptions propagate, so a failed
        // save is reported instead of silently discarding the password.
        let save_unreadable = cache_unreadable;
        let save_passwords = Arc::new(move |values: &BTreeMap<String, String>| {
            if save_unreadable.load(std::sync::atomic::Ordering::SeqCst) {
                // Leave the unreadable file untouched for a later migration.
                return Ok(());
            }
            let serialized = codec.serialize(values).map_err(|error| {
                ProviderError::Request(format!("failed to save AllSync share passwords: {error}"))
            })?;
            save_serialized(serialized);
            Ok(())
        });
        Self {
            load_passwords,
            save_passwords,
            http: None,
        }
    }

    pub fn with_http_client(mut self, http: reqwest::Client) -> Self {
        self.http = Some(http);
        self
    }

    fn http_client(&self, context: &CloudProviderLoadContext) -> reqwest::Client {
        crate::contracts::resolve_http_client(
            context,
            self.http.as_ref(),
            Duration::from_secs(600),
            false,
        )
    }
}

impl crate::CloudProviderDescriptor for AllsyncPublicShareProvider {
    fn id(&self) -> &str {
        "allsync"
    }
    fn display_name(&self) -> &str {
        "AllSync"
    }
    fn service_type(&self) -> CloudServiceType {
        CloudServiceType::Allsync
    }
    fn contract_version(&self) -> i32 {
        2
    }
    fn capabilities(&self) -> CloudProviderCapabilities {
        CloudProviderCapabilities::BROWSE
            | CloudProviderCapabilities::DIRECT_DOWNLOAD
            | CloudProviderCapabilities::RESUME
            | CloudProviderCapabilities::AUTHENTICATION
            | CloudProviderCapabilities::HEALTH_CHECK
    }
    fn execution_mode(&self) -> CloudProviderExecutionMode {
        CloudProviderExecutionMode::Portable
    }
    fn health_check(&self) -> Option<CloudProviderHealthDefinition> {
        crate::contracts::health("Allsync", "AllSync", "https://allsync.com/")
    }
    fn can_handle(&self, uri: &Url) -> bool {
        matches!(uri.scheme(), "http" | "https")
            && uri.host_str().is_some_and(|host| {
                host.eq_ignore_ascii_case("allsync.com")
                    || host.to_ascii_lowercase().ends_with(".allsync.com")
            })
    }
}

impl CloudProviderV2 for AllsyncPublicShareProvider {}

impl CloudFolderProviderV2 for AllsyncPublicShareProvider {
    fn load<'a>(
        &'a self,
        context: &'a CloudProviderLoadContext,
        value: &'a str,
        progress: Option<ProgressCallback>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ProviderLoad, ProviderError>> {
        Box::pin(async move {
            let share = parse_allsync_address(value)?;
            let cloudflare =
                create_cloudflare_session(context, &share.source, cancellation).await?;
            let scope = ShareCredentialCacheCodec::scope_key(&share.source, &share.share_id);
            let passwords = (self.load_passwords)();
            let mut password = passwords.get(&scope).cloned().unwrap_or_default();
            // Existing values may be migrated from the legacy plaintext cache;
            // preserve the previous successful-login write-through behavior.
            let mut remember_password = !password.is_empty();
            let mut attempt = 0_u32;
            let http = self.http_client(context);
            loop {
                if cancellation.is_cancelled() {
                    return Err(ProviderError::Cancelled);
                }
                let credentials_password = if password.is_empty() {
                    "null"
                } else {
                    &password
                };
                let client = WebDavClient::new(&share.authority)
                    .map_err(ProviderError::from)?
                    .with_base_path("/public.php/webdav/")
                    .with_credentials(&share.share_id, credentials_password)
                    .with_http_client(http.clone())
                    .with_header("X-Requested-With", "XMLHttpRequest")
                    .map_err(ProviderError::from)?
                    .with_header("Accept", "*/*")
                    .map_err(ProviderError::from)?
                    .with_header("Accept-Language", "en-US,en;q=0.5")
                    .map_err(ProviderError::from)?;
                let mut client = client;
                let user_agent = cloudflare.as_ref().map_or(
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) CloudFolderBrowser/1.0",
                    |s| s.user_agent.as_str(),
                );
                client = client
                    .with_user_agent(user_agent)
                    .map_err(ProviderError::from)?;
                if let Some(session) = &cloudflare {
                    let cookie_target = Url::parse(&format!(
                        "{}/public.php/webdav{}",
                        share.authority, share.requested_path
                    ))
                    .map_err(|error| ProviderError::invalid_url(error.to_string()))?;
                    let cookie = session.cookie_header(&cookie_target);
                    if !cookie.is_empty() {
                        client = client
                            .with_header("Cookie", &cookie)
                            .map_err(ProviderError::from)?;
                    }
                }
                let listing = tokio::select! {
                    _ = cancellation.cancelled() => return Err(ProviderError::Cancelled),
                    result = client.list_shared(&share.requested_path, Some(999)) => result,
                };
                match listing {
                    Ok(items) => {
                        if cancellation.is_cancelled() {
                            return Err(ProviderError::Cancelled);
                        }
                        if (!password.is_empty() && remember_password)
                            || (!remember_password && passwords.contains_key(&scope))
                        {
                            // Merge into the current cache instead of writing
                            // back the snapshot taken at load start: another
                            // share load may have saved its password since.
                            let mut latest = (self.load_passwords)();
                            if !password.is_empty() && remember_password {
                                latest.insert(scope.clone(), password.clone());
                            } else {
                                // A wrong saved password was rejected and the
                                // user chose not to remember the replacement:
                                // clear the stale saved secret so the next load
                                // does not retry it.
                                latest.remove(&scope);
                            }
                            (self.save_passwords)(&latest)?;
                        }
                        if let Some(report) = &progress {
                            report(1);
                        }
                        let folder = build_tree(&share, &items)?;
                        if let Some(report) = &progress {
                            report(2);
                        }
                        return Ok(ProviderLoad {
                            folder,
                            mega_nodes: Vec::new(),
                            download_credential: Some(DownloadCredential {
                                username: share.share_id.clone(),
                                password: if password.is_empty() {
                                    "null".to_owned()
                                } else {
                                    password
                                },
                            }),
                            cloudflare_session: cloudflare,
                        });
                    }
                    Err(error) if error.http_status() == Some(401) => {
                        attempt = attempt.saturating_add(1);
                        let Some(broker) = context.credential_broker() else {
                            return Err(ProviderError::Request(
                                "This AllSync share requires a password and no credential broker was supplied.".to_owned(),
                            ));
                        };
                        let prompt = CredentialPrompt {
                            provider: self.display_name().to_owned(),
                            share: share.share_id.clone(),
                            kind: CredentialKind::Password,
                            attempt,
                            saved_credential_rejected: attempt == 1 && !password.is_empty(),
                        };
                        let response = broker.request(prompt, cancellation).await;
                        if cancellation.is_cancelled() {
                            return Err(ProviderError::Cancelled);
                        }
                        let Some(credentials) = response else {
                            return Err(ProviderError::CredentialCancelled);
                        };
                        remember_password = credentials.remember;
                        password = credentials.password;
                        if password.is_empty() {
                            return Err(ProviderError::CredentialCancelled);
                        }
                    }
                    Err(error) => return Err(ProviderError::from(error)),
                }
            }
        })
    }
}

async fn create_cloudflare_session(
    context: &CloudProviderLoadContext,
    source: &Url,
    cancellation: &CancellationToken,
) -> Result<Option<CloudflareSession>, ProviderError> {
    let Some((endpoint, timeout)) = context.flare_solverr_config() else {
        return Ok(None);
    };
    let client = crate::contracts::resolve_http_client(
        context,
        None,
        timeout.saturating_add(Duration::from_secs(10)),
        true,
    );
    let solver = FlareSolverrClient::new(endpoint, *timeout, client)
        .map_err(|error| ProviderError::Request(error.to_string()))?;
    solver
        .get_session(source, cancellation)
        .await
        .map(Some)
        .map_err(|error| ProviderError::Request(error.to_string()))
}

fn build_tree(share: &AllsyncAddress, items: &[Item]) -> Result<CloudFolder, ProviderError> {
    // The server controls folder nesting; the tree is walked recursively.
    const MAX_FOLDER_DEPTH: usize = 256;
    let root_name = if share.requested_path == "/" {
        share.share_id.clone()
    } else {
        get_safe_path_name(
            share
                .requested_path
                .trim_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or_default(),
        )
    };
    let mut root = CloudFolder::new(root_name, min_datetime(), min_datetime(), 0);
    root.path = share.requested_path.clone();
    root.original_string = Some(share.source.to_string());
    root.public_key = Some(share.share_id.clone());
    let root_path = normalize_folder_path(&root.path);
    let mut folders: BTreeMap<String, CloudFolder> = BTreeMap::new();
    // Insertion order of first sighting, like the C# Dictionary: subfolders
    // attach in this order, not lexicographic path order.
    let mut folder_order: Vec<String> = vec![root_path.clone()];
    folders.insert(root_path.clone(), root);
    for item in items.iter().filter(|item| item.is_collection) {
        let Some(path) = decode_item_path(share, &item.href) else {
            return Err(ProviderError::invalid_data(format!(
                "AllSync listing contains an unusable folder href: {}",
                item.href
            )));
        };
        let path = normalize_folder_path(&path);
        if folders.contains_key(&path) {
            continue;
        }
        let name = item.display_name.as_deref().unwrap_or_else(|| {
            path.trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or_default()
        });
        let mut folder = CloudFolder::new(
            get_safe_path_name(name),
            min_datetime(),
            item.last_modified.unwrap_or_else(min_datetime),
            0,
        );
        folder.path.clone_from(&path);
        folder_order.push(path.clone());
        folders.insert(path, folder);
    }
    for item in items.iter().filter(|item| !item.is_collection) {
        let Some(path) = decode_item_path(share, &item.href) else {
            return Err(ProviderError::invalid_data(format!(
                "AllSync listing contains an unusable file href: {}",
                item.href
            )));
        };
        let parent = parent_path(&path);
        let Some(parent_folder) = folders.get_mut(&parent) else {
            // Dropping the file would present a silently incomplete share.
            return Err(ProviderError::invalid_data(format!(
                "AllSync listing has a file without its parent folder: {path}"
            )));
        };
        let name = item
            .display_name
            .as_deref()
            .unwrap_or_else(|| path.rsplit('/').next().unwrap_or_default());
        let mut file = CloudFile::new(
            get_safe_path_name(name),
            min_datetime(),
            item.last_modified.unwrap_or_else(min_datetime),
            i64::try_from(item.content_length.unwrap_or(0)).unwrap_or(i64::MAX),
        );
        file.path = path.clone();
        // Build a fresh URL from the authority like C# does, so a fragment
        // on the share link cannot leak into downloads and spaces encode
        // as %20 instead of '+'.
        let direct = format!(
            "{}/s/{}/download?path={}",
            share.authority.trim_end_matches('/'),
            escape_component(&share.share_id),
            escape_component(&path)
        );
        file.public_url = Some(
            Url::parse(&direct)
                .map(|url| url.to_string())
                .unwrap_or(direct),
        );
        file.has_known_size = item.content_length.is_some();
        parent_folder.size_top_directory_only = parent_folder
            .size_top_directory_only
            .saturating_add(file.size);
        parent_folder.add_file(file);
    }
    fn attach_children(
        path: &str,
        folders: &mut BTreeMap<String, CloudFolder>,
        order: &[String],
        depth: usize,
    ) -> Result<CloudFolder, ProviderError> {
        if depth > MAX_FOLDER_DEPTH {
            return Err(ProviderError::invalid_data(
                "The AllSync share is nested too deeply.",
            ));
        }
        let child_paths: Vec<String> = order
            .iter()
            .filter(|candidate| *candidate != path && parent_path(candidate) == path)
            .cloned()
            .collect();
        let mut children = Vec::new();
        for child_path in child_paths {
            let child = attach_children(&child_path, folders, order, depth + 1)?;
            children.push(child);
        }
        let mut folder = folders.remove(path).unwrap_or_default();
        folder.subfolders = children;
        Ok(folder)
    }
    let mut root = attach_children(&root_path, &mut folders, &folder_order, 0)?;
    root.calculate_folder_size();
    Ok(root)
}

fn decode_item_path(share: &AllsyncAddress, href: &str) -> Option<String> {
    let dav_root = Url::parse(&format!("{}/public.php/webdav/", share.authority)).ok()?;
    let resolved = dav_root.join(href).ok()?;
    if resolved.origin() != dav_root.origin() || !resolved.path().starts_with(dav_root.path()) {
        return None;
    }
    let suffix = &resolved.path()[dav_root.path().len()..];
    Some(format!("/{}", percent_decode(suffix)))
}

fn normalize_folder_path(path: &str) -> String {
    let trimmed = path.trim_matches('/').trim();
    if trimmed.is_empty() {
        "/".to_owned()
    } else {
        format!("/{trimmed}/")
    }
}

fn parent_path(path: &str) -> String {
    let normalized = format!("/{}", path.trim_matches('/'));
    match normalized.rfind('/') {
        Some(slash) if slash > 0 => normalized[..=slash].to_owned(),
        _ => "/".to_owned(),
    }
}

fn percent_decode(value: &str) -> String {
    cfb_model::paths::percent_decode(value)
}

fn escape_component(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[test]
    fn an_unreadable_password_cache_is_not_overwritten() {
        let protector: Arc<dyn cfb_accounts::SecretProtector> = Arc::new(
            cfb_accounts::AesGcmSecretProtector::new(&[7; 32])
                .unwrap_or_else(|error| panic!("protector: {error}")),
        );
        let codec = ShareCredentialCacheCodec::new(protector);
        let saved: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let saved_for_callback = Arc::clone(&saved);
        let provider = AllsyncPublicShareProvider::with_encrypted_password_store(
            codec,
            Arc::new(|| Some("this is not a share-credential cache".to_owned())),
            Arc::new(move |value| {
                if let Ok(mut saved) = saved_for_callback.lock() {
                    saved.push(value);
                }
            }),
        );

        let loaded = (provider.load_passwords)();
        assert!(loaded.is_empty());
        assert!((provider.save_passwords)(&loaded).is_ok());

        assert!(
            saved.lock().map(|saved| saved.is_empty()).unwrap_or(false),
            "the unreadable cache must be left untouched"
        );
    }
}
