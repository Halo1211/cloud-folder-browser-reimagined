use std::sync::Arc;

use cfb_model::{CloudFile, CloudFolder, min_datetime, paths::get_safe_path_name};
use reqwest::{Client, header::CONTENT_DISPOSITION};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::{
    BoxFuture, CloudFolderProvider, CloudFolderProviderV2, CloudProviderCapabilities,
    CloudProviderDescriptor, CloudProviderHealthDefinition, CloudProviderLoadContext,
    CloudProviderV2, CloudServiceType, ProgressCallback, ProviderError, ProviderLoad,
};

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) CloudFolderBrowser/1.0";

pub trait PublicFileProvider: Send + Sync {
    fn id(&self) -> &str;
    fn display_name(&self) -> &str;
    fn service_type(&self) -> CloudServiceType;
    fn account_provider(&self) -> Option<crate::CloudAccountProvider> {
        None
    }
    fn health_check(&self) -> Option<CloudProviderHealthDefinition> {
        None
    }
    fn can_handle(&self, source: &Url) -> bool;
    fn get_download_uri(&self, source: &Url) -> Result<Url, ProviderError>;
    fn fallback_name(&self, source: &Url) -> String;
}

pub struct PublicFileProviderBase {
    implementation: Arc<dyn PublicFileProvider>,
    http: Option<Client>,
}

impl PublicFileProviderBase {
    pub fn new(implementation: Arc<dyn PublicFileProvider>) -> Self {
        Self {
            implementation,
            http: None,
        }
    }

    pub fn with_http_client(mut self, http: Client) -> Self {
        self.http = Some(http);
        self
    }

    pub fn get_download_uri(&self, source: &Url) -> Result<Url, ProviderError> {
        self.implementation.get_download_uri(source)
    }

    pub fn can_handle(&self, source: &Url) -> bool {
        self.implementation.can_handle(source)
    }

    fn http_client(&self, context: &CloudProviderLoadContext) -> Client {
        crate::contracts::resolve_http_client(
            context,
            self.http.as_ref(),
            std::time::Duration::from_secs(25),
            true,
        )
    }

    fn load_inner<'a>(
        &'a self,
        context: CloudProviderLoadContext,
        value: &'a str,
        progress: Option<ProgressCallback>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ProviderLoad, ProviderError>> {
        Box::pin(async move {
            let source =
                Url::parse(value).map_err(|error| ProviderError::invalid_url(error.to_string()))?;
            if !self.implementation.can_handle(&source) {
                return Err(ProviderError::invalid_input(format!(
                    "This is not a supported {} link.",
                    self.implementation.display_name()
                )));
            }
            if cancellation.is_cancelled() {
                return Err(ProviderError::Cancelled);
            }
            if let Some(report) = &progress {
                report(0);
            }
            let mut download = self.implementation.get_download_uri(&source)?;
            let fallback = self.implementation.fallback_name(&source);
            let client = self.http_client(&context);
            let response = tokio::select! {
                _ = cancellation.cancelled() => return Err(ProviderError::Cancelled),
                result = client
                    .get(download.clone())
                    .header(reqwest::header::USER_AGENT, USER_AGENT)
                    .send() => result.ok(),
            };
            let mut name = fallback;
            let mut size = 0_i64;
            let mut known_size = false;
            if let Some(response) = response.filter(|response| response.status().as_u16() == 200) {
                let final_url = response.url().clone();
                let content_type = response
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or_default()
                    .split(';')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase();
                let response_name = response
                    .headers()
                    .get(CONTENT_DISPOSITION)
                    .and_then(|value| value.to_str().ok())
                    .and_then(content_disposition_name)
                    .unwrap_or_else(|| name.clone());
                // `Path.GetExtension` returns "" for a dotless name, so a
                // response literally named `html` is not an HTML file.
                let html_file = matches!(file_extension(&response_name).as_str(), "html" | "htm");
                if content_type != "text/html" || html_file {
                    if let Some(length) = response.content_length() {
                        size = i64::try_from(length).unwrap_or(i64::MAX).max(0);
                        known_size = true;
                    }
                    name = response_name;
                    download = final_url;
                }
            }
            // C# trims spaces and trailing dots before the emptiness check,
            // so a name of only dots still gets the download fallback.
            if name
                .trim_matches(|character: char| character.is_whitespace() || character == '.')
                .is_empty()
            {
                name = format!("{} download", self.implementation.display_name());
            }
            name = sanitize_filename(&name);
            let mut root = CloudFolder::new(
                format!("{} share", self.implementation.display_name()),
                min_datetime(),
                min_datetime(),
                0,
            );
            root.path = "/".to_owned();
            root.original_string = Some(source.to_string());
            let mut file = CloudFile::new(name.clone(), min_datetime(), min_datetime(), size);
            file.path = format!("/{}", escape_component(&name));
            file.public_url = Some(download.to_string());
            file.has_known_size = known_size;
            root.size_top_directory_only = file.size;
            root.add_file(file);
            root.calculate_folder_size();
            if let Some(report) = &progress {
                report(2);
            }
            Ok(ProviderLoad::new(root))
        })
    }
}

impl CloudProviderDescriptor for PublicFileProviderBase {
    fn id(&self) -> &str {
        self.implementation.id()
    }
    fn display_name(&self) -> &str {
        self.implementation.display_name()
    }
    fn service_type(&self) -> CloudServiceType {
        self.implementation.service_type()
    }
    fn contract_version(&self) -> i32 {
        2
    }
    fn capabilities(&self) -> CloudProviderCapabilities {
        CloudProviderCapabilities::BROWSE
            | CloudProviderCapabilities::DIRECT_DOWNLOAD
            | CloudProviderCapabilities::RESUME
            | CloudProviderCapabilities::AUTHENTICATION
            | if self.health_check().is_some() {
                CloudProviderCapabilities::HEALTH_CHECK
            } else {
                CloudProviderCapabilities::NONE
            }
    }
    fn account_provider(&self) -> Option<crate::CloudAccountProvider> {
        self.implementation.account_provider()
    }
    fn health_check(&self) -> Option<CloudProviderHealthDefinition> {
        self.implementation.health_check()
    }
    fn can_handle(&self, uri: &Url) -> bool {
        self.implementation.can_handle(uri)
    }
}

impl CloudProviderV2 for PublicFileProviderBase {}

impl CloudFolderProvider for PublicFileProviderBase {
    fn load<'a>(
        &'a self,
        value: &'a str,
        progress: Option<ProgressCallback>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ProviderLoad, ProviderError>> {
        self.load_inner(
            CloudProviderLoadContext::default(),
            value,
            progress,
            cancellation,
        )
    }
}

impl CloudFolderProviderV2 for PublicFileProviderBase {
    fn load<'a>(
        &'a self,
        context: &'a CloudProviderLoadContext,
        value: &'a str,
        progress: Option<ProgressCallback>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ProviderLoad, ProviderError>> {
        self.load_inner(context.clone(), value, progress, cancellation)
    }
}

macro_rules! file_provider {
    ($ty:ty, $id:literal, $name:literal, $service:expr, $account:expr, $health:expr) => {
        impl crate::CloudProviderDescriptor for $ty {
            fn id(&self) -> &str {
                $id
            }
            fn display_name(&self) -> &str {
                $name
            }
            fn service_type(&self) -> CloudServiceType {
                $service
            }
            fn contract_version(&self) -> i32 {
                2
            }
            fn capabilities(&self) -> CloudProviderCapabilities {
                CloudProviderCapabilities::BROWSE
                    | CloudProviderCapabilities::DIRECT_DOWNLOAD
                    | CloudProviderCapabilities::RESUME
                    | CloudProviderCapabilities::AUTHENTICATION
                    | if $health.is_some() {
                        CloudProviderCapabilities::HEALTH_CHECK
                    } else {
                        CloudProviderCapabilities::NONE
                    }
            }
            fn account_provider(&self) -> Option<crate::CloudAccountProvider> {
                $account
            }
            fn health_check(&self) -> Option<CloudProviderHealthDefinition> {
                $health
            }
            fn can_handle(&self, uri: &Url) -> bool {
                self.base.can_handle(uri)
            }
        }
        impl CloudProviderV2 for $ty {}
        impl CloudFolderProvider for $ty {
            fn load<'a>(
                &'a self,
                value: &'a str,
                progress: Option<ProgressCallback>,
                cancellation: &'a CancellationToken,
            ) -> BoxFuture<'a, Result<ProviderLoad, ProviderError>> {
                self.base.load_inner(
                    CloudProviderLoadContext::default(),
                    value,
                    progress,
                    cancellation,
                )
            }
        }
        impl CloudFolderProviderV2 for $ty {
            fn load<'a>(
                &'a self,
                context: &'a CloudProviderLoadContext,
                value: &'a str,
                progress: Option<ProgressCallback>,
                cancellation: &'a CancellationToken,
            ) -> BoxFuture<'a, Result<ProviderLoad, ProviderError>> {
                self.base
                    .load_inner(context.clone(), value, progress, cancellation)
            }
        }
    };
}

pub struct DropboxPublicFileProvider {
    base: PublicFileProviderBase,
}

impl Default for DropboxPublicFileProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl DropboxPublicFileProvider {
    pub fn new() -> Self {
        Self {
            base: PublicFileProviderBase::new(Arc::new(DropboxImpl)),
        }
    }

    pub fn with_http_client(mut self, http: Client) -> Self {
        self.base = self.base.with_http_client(http);
        self
    }

    pub fn get_download_uri(&self, source: &Url) -> Result<Url, ProviderError> {
        self.base.get_download_uri(source)
    }
}

impl PublicFileProvider for DropboxPublicFileProvider {
    fn id(&self) -> &str {
        self.base.implementation.id()
    }
    fn display_name(&self) -> &str {
        self.base.implementation.display_name()
    }
    fn service_type(&self) -> CloudServiceType {
        self.base.implementation.service_type()
    }
    fn account_provider(&self) -> Option<crate::CloudAccountProvider> {
        self.base.implementation.account_provider()
    }
    fn health_check(&self) -> Option<CloudProviderHealthDefinition> {
        self.base.implementation.health_check()
    }
    fn can_handle(&self, source: &Url) -> bool {
        self.base.implementation.can_handle(source)
    }
    fn get_download_uri(&self, source: &Url) -> Result<Url, ProviderError> {
        self.base.implementation.get_download_uri(source)
    }
    fn fallback_name(&self, source: &Url) -> String {
        self.base.implementation.fallback_name(source)
    }
}

struct DropboxImpl;
impl PublicFileProvider for DropboxImpl {
    fn id(&self) -> &str {
        "dropbox"
    }
    fn display_name(&self) -> &str {
        "Dropbox"
    }
    fn service_type(&self) -> CloudServiceType {
        CloudServiceType::Dropbox
    }
    fn account_provider(&self) -> Option<crate::CloudAccountProvider> {
        Some(crate::CloudAccountProvider::DROPBOX)
    }
    fn health_check(&self) -> Option<CloudProviderHealthDefinition> {
        crate::contracts::health(
            "Dropbox",
            "Dropbox",
            "https://api.dropboxapi.com/2/check/user",
        )
    }
    fn can_handle(&self, uri: &Url) -> bool {
        uri.host_str().is_some_and(|host| {
            host.eq_ignore_ascii_case("dropbox.com")
                || host.to_ascii_lowercase().ends_with(".dropbox.com")
                || host.eq_ignore_ascii_case("dropboxusercontent.com")
                || host
                    .to_ascii_lowercase()
                    .ends_with(".dropboxusercontent.com")
        }) && matches!(uri.scheme(), "http" | "https")
    }
    fn get_download_uri(&self, source: &Url) -> Result<Url, ProviderError> {
        if source.host_str().is_some_and(|host| {
            host.to_ascii_lowercase()
                .ends_with("dropboxusercontent.com")
        }) {
            return Ok(source.clone());
        }
        let mut target = source.clone();
        let pairs: Vec<_> = source
            .query_pairs()
            .filter(|(k, _)| !k.eq_ignore_ascii_case("raw") && !k.eq_ignore_ascii_case("dl"))
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        target.set_query(None);
        {
            let mut query = target.query_pairs_mut();
            for (k, v) in pairs {
                query.append_pair(&k, &v);
            }
            query.append_pair("dl", "1");
        }
        Ok(target)
    }
    fn fallback_name(&self, source: &Url) -> String {
        if source.path().to_ascii_lowercase().contains("/scl/fo/")
            || source.path().to_ascii_lowercase().contains("/sh/")
        {
            return "Dropbox share.zip".into();
        }
        let name = last_path_name(source);
        if name.rsplit_once('.').is_some() {
            name
        } else {
            "Dropbox download".into()
        }
    }
}

file_provider!(
    DropboxPublicFileProvider,
    "dropbox",
    "Dropbox",
    CloudServiceType::Dropbox,
    Some(crate::CloudAccountProvider::DROPBOX),
    crate::contracts::health(
        "Dropbox",
        "Dropbox",
        "https://api.dropboxapi.com/2/check/user"
    )
);

pub struct GoogleDrivePublicFileProvider {
    base: PublicFileProviderBase,
}

impl Default for GoogleDrivePublicFileProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl GoogleDrivePublicFileProvider {
    pub fn new() -> Self {
        Self {
            base: PublicFileProviderBase::new(Arc::new(GoogleDriveImpl)),
        }
    }
    pub fn with_http_client(mut self, http: Client) -> Self {
        self.base = self.base.with_http_client(http);
        self
    }
    pub fn get_download_uri(&self, source: &Url) -> Result<Url, ProviderError> {
        self.base.get_download_uri(source)
    }
}

impl PublicFileProvider for GoogleDrivePublicFileProvider {
    fn id(&self) -> &str {
        self.base.implementation.id()
    }
    fn display_name(&self) -> &str {
        self.base.implementation.display_name()
    }
    fn service_type(&self) -> CloudServiceType {
        self.base.implementation.service_type()
    }
    fn account_provider(&self) -> Option<crate::CloudAccountProvider> {
        self.base.implementation.account_provider()
    }
    fn health_check(&self) -> Option<CloudProviderHealthDefinition> {
        self.base.implementation.health_check()
    }
    fn can_handle(&self, source: &Url) -> bool {
        self.base.implementation.can_handle(source)
    }
    fn get_download_uri(&self, source: &Url) -> Result<Url, ProviderError> {
        self.base.implementation.get_download_uri(source)
    }
    fn fallback_name(&self, source: &Url) -> String {
        self.base.implementation.fallback_name(source)
    }
}

struct GoogleDriveImpl;
impl PublicFileProvider for GoogleDriveImpl {
    fn id(&self) -> &str {
        "google-drive"
    }
    fn display_name(&self) -> &str {
        "Google Drive"
    }
    fn service_type(&self) -> CloudServiceType {
        CloudServiceType::GoogleDrive
    }
    fn account_provider(&self) -> Option<crate::CloudAccountProvider> {
        Some(crate::CloudAccountProvider::GOOGLE_DRIVE)
    }
    fn health_check(&self) -> Option<CloudProviderHealthDefinition> {
        crate::contracts::health(
            "GoogleDrive",
            "Google Drive",
            "https://www.googleapis.com/drive/v3/about",
        )
    }
    fn can_handle(&self, uri: &Url) -> bool {
        matches!(uri.scheme(), "http" | "https")
            && uri.host_str().is_some_and(|host| {
                host.eq_ignore_ascii_case("drive.google.com")
                    || host.eq_ignore_ascii_case("docs.google.com")
                    || host
                        .to_ascii_lowercase()
                        .ends_with(".googleusercontent.com")
            })
    }
    fn get_download_uri(&self, source: &Url) -> Result<Url, ProviderError> {
        let path = source.path();
        if path.to_ascii_lowercase().contains("/folders/") {
            return Err(ProviderError::not_supported(
                "Google Drive folder browsing needs a configured Google OAuth account. Public file links are supported now.",
            ));
        }
        let segments: Vec<_> = path.split('/').filter(|part| !part.is_empty()).collect();
        let kind_position = segments.iter().position(|part| {
            ["file", "document", "spreadsheets", "presentation"]
                .iter()
                .any(|expected| part.eq_ignore_ascii_case(expected))
        });
        // C# matches `/(file|document|spreadsheets|presentation)/d/([^/]+)`
        // and falls back to `?id=` whenever that pattern does not match - a
        // kind segment alone is not enough.
        let matched = kind_position.and_then(|position| {
            let is_document = segments
                .get(position + 1)
                .is_some_and(|part| part.eq_ignore_ascii_case("d"));
            let id = segments.get(position + 2)?;
            is_document.then(|| (Some(segments[position].to_owned()), Some((*id).to_owned())))
        });
        let (kind, id) = matched.unwrap_or_else(|| {
            (
                None,
                // C# NameValueCollection keys are case-insensitive.
                source
                    .query_pairs()
                    .find(|(key, _)| key.eq_ignore_ascii_case("id"))
                    .map(|(_, value)| value.into_owned()),
            )
        });
        let Some(id) = id.filter(|id| !id.trim().is_empty()) else {
            if source
                .host_str()
                .is_some_and(|host| host.to_ascii_lowercase().ends_with("googleusercontent.com"))
            {
                return Ok(source.clone());
            }
            return Err(ProviderError::not_supported(
                "Could not find a Google Drive file ID in this link.",
            ));
        };
        if source
            .host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case("docs.google.com"))
        {
            let format = match kind
                .as_deref()
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "document" => "docx",
                "spreadsheets" => "xlsx",
                "presentation" => "pptx",
                _ => "pdf",
            };
            return Url::parse(&format!(
                "https://docs.google.com/{}/d/{}/export?format={format}",
                kind.unwrap_or_default(),
                escape_component(&id)
            ))
            .map_err(|error| ProviderError::invalid_url(error.to_string()));
        }
        Url::parse(&format!(
            "https://drive.google.com/uc?export=download&id={}",
            escape_component(&id)
        ))
        .map_err(|error| ProviderError::invalid_url(error.to_string()))
    }
    fn fallback_name(&self, source: &Url) -> String {
        // C# only maps document/spreadsheet/presentation names on
        // docs.google.com; drive.google.com links get the generic name.
        if !source
            .host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case("docs.google.com"))
        {
            return "Google Drive download".into();
        }
        let segments: Vec<_> = source
            .path()
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();
        let kind = segments
            .iter()
            .position(|p| {
                ["document", "spreadsheets", "presentation"]
                    .contains(&p.to_ascii_lowercase().as_str())
            })
            .map(|i| segments[i]);
        match kind.map(str::to_ascii_lowercase).as_deref() {
            Some("document") => "Google document.docx".into(),
            Some("spreadsheets") => "Google spreadsheet.xlsx".into(),
            Some("presentation") => "Google presentation.pptx".into(),
            _ => "Google Drive download".into(),
        }
    }
}

file_provider!(
    GoogleDrivePublicFileProvider,
    "google-drive",
    "Google Drive",
    CloudServiceType::GoogleDrive,
    Some(crate::CloudAccountProvider::GOOGLE_DRIVE),
    crate::contracts::health(
        "GoogleDrive",
        "Google Drive",
        "https://www.googleapis.com/drive/v3/about"
    )
);

pub struct GenericHttpFileProvider {
    base: PublicFileProviderBase,
}

impl Default for GenericHttpFileProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl GenericHttpFileProvider {
    pub fn new() -> Self {
        Self {
            base: PublicFileProviderBase::new(Arc::new(GenericImpl)),
        }
    }
    pub fn with_http_client(mut self, http: Client) -> Self {
        self.base = self.base.with_http_client(http);
        self
    }
}

struct GenericImpl;
impl PublicFileProvider for GenericImpl {
    fn id(&self) -> &str {
        "generic-http"
    }
    fn display_name(&self) -> &str {
        "Web link"
    }
    fn service_type(&self) -> CloudServiceType {
        CloudServiceType::Other
    }
    fn can_handle(&self, uri: &Url) -> bool {
        matches!(uri.scheme(), "http" | "https")
    }
    fn get_download_uri(&self, source: &Url) -> Result<Url, ProviderError> {
        Ok(source.clone())
    }
    fn fallback_name(&self, source: &Url) -> String {
        let name = last_path_name(source);
        if name.is_empty() {
            "Web download".into()
        } else {
            name
        }
    }
}
file_provider!(
    GenericHttpFileProvider,
    "generic-http",
    "Web link",
    CloudServiceType::Other,
    None,
    None::<CloudProviderHealthDefinition>
);

impl GenericHttpFileProvider {
    pub fn get_download_uri(&self, source: &Url) -> Result<Url, ProviderError> {
        self.base.get_download_uri(source)
    }
}

const TERABOX_HOSTS: &[&str] = &[
    "terabox.com",
    "teraboxapp.com",
    "terabox.app",
    "1024tera.com",
    "1024terabox.com",
    "dubox.com",
    "4funbox.com",
    "mirrobox.com",
    "gibibox.com",
];

pub struct TeraBoxPublicShareProvider;
impl Default for TeraBoxPublicShareProvider {
    fn default() -> Self {
        Self
    }
}
impl TeraBoxPublicShareProvider {
    pub fn new() -> Self {
        Self
    }
}

impl crate::CloudProviderDescriptor for TeraBoxPublicShareProvider {
    fn id(&self) -> &str {
        "terabox"
    }
    fn display_name(&self) -> &str {
        "TeraBox"
    }
    fn service_type(&self) -> CloudServiceType {
        CloudServiceType::TeraBox
    }
    fn contract_version(&self) -> i32 {
        2
    }
    fn capabilities(&self) -> CloudProviderCapabilities {
        CloudProviderCapabilities::BROWSE
            | CloudProviderCapabilities::RESUME
            | CloudProviderCapabilities::HEALTH_CHECK
    }
    fn health_check(&self) -> Option<CloudProviderHealthDefinition> {
        crate::contracts::health("TeraBox", "TeraBox", "https://www.terabox.com/")
    }
    fn can_handle(&self, uri: &Url) -> bool {
        matches!(uri.scheme(), "http" | "https")
            && uri.host_str().is_some_and(|host| {
                TERABOX_HOSTS.iter().any(|domain| {
                    host.eq_ignore_ascii_case(domain)
                        || host.to_ascii_lowercase().ends_with(&format!(".{domain}"))
                })
            })
    }
}
impl CloudProviderV2 for TeraBoxPublicShareProvider {}
impl CloudFolderProvider for TeraBoxPublicShareProvider {
    fn load<'a>(
        &'a self,
        value: &'a str,
        progress: Option<ProgressCallback>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ProviderLoad, ProviderError>> {
        Box::pin(async move {
            if cancellation.is_cancelled() {
                return Err(ProviderError::Cancelled);
            }
            let source =
                Url::parse(value).map_err(|e| ProviderError::invalid_url(e.to_string()))?;
            if !self.can_handle(&source) {
                return Err(ProviderError::invalid_input(
                    "This is not a supported TeraBox share link.",
                ));
            }
            if let Some(report) = &progress {
                report(0)
            }
            let mut root = CloudFolder::new("TeraBox share", min_datetime(), min_datetime(), 0);
            root.path = "/".into();
            root.original_string = Some(source.to_string());
            let mut file = CloudFile::new("TeraBox share.zip", min_datetime(), min_datetime(), 0);
            file.path = "/TeraBox share.zip".into();
            file.public_url = Some(source.to_string());
            file.requires_link_resolver = true;
            file.has_known_size = false;
            root.add_file(file);
            root.calculate_folder_size();
            if let Some(report) = &progress {
                report(2)
            }
            Ok(ProviderLoad::new(root))
        })
    }
}
impl CloudFolderProviderV2 for TeraBoxPublicShareProvider {
    fn load<'a>(
        &'a self,
        _context: &'a CloudProviderLoadContext,
        value: &'a str,
        progress: Option<ProgressCallback>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ProviderLoad, ProviderError>> {
        CloudFolderProvider::load(self, value, progress, cancellation)
    }
}

fn last_path_name(source: &Url) -> String {
    source
        .path()
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .map(percent_decode)
        .unwrap_or_default()
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut result = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(a), Some(b)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            result.push((a << 4) | b);
            i += 3;
            continue;
        }
        result.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&result).into_owned()
}
fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
fn escape_component(value: &str) -> String {
    let mut result = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            result.push(char::from(byte))
        } else {
            result.push_str(&format!("%{byte:02X}"))
        }
    }
    result
}
/// Extension (without dot, lower-cased) like `Path.GetExtension`: a dotless
/// name has no extension at all.
fn file_extension(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default()
}

fn content_disposition_name(value: &str) -> Option<String> {
    // C# prefers `FileNameStar` over `FileName` regardless of order. The
    // split respects quoted strings, so a `;` inside quotes stays intact.
    let mut filename: Option<String> = None;
    let mut filename_star: Option<String> = None;
    for part in split_disposition_params(value) {
        let Some((key, raw)) = part.split_once('=') else {
            continue;
        };
        let decoded = unquote_param(raw.trim());
        if key.trim().eq_ignore_ascii_case("filename*") {
            if filename_star.is_none() {
                filename_star = Some(decode_rfc5987(&decoded));
            }
        } else if key.trim().eq_ignore_ascii_case("filename") && filename.is_none() {
            filename = Some(decoded);
        }
    }
    match filename_star {
        Some(star) if !star.trim().is_empty() => Some(star),
        _ => filename.filter(|name| !name.trim().is_empty()),
    }
}

fn split_disposition_params(value: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_quote = false;
    let mut escaped = false;
    for ch in value.chars() {
        match ch {
            '\\' if in_quote && !escaped => {
                escaped = true;
                current.push(ch);
            }
            '"' if !escaped => {
                in_quote = !in_quote;
                current.push(ch);
                escaped = false;
            }
            ';' if !in_quote => {
                parts.push(std::mem::take(&mut current));
                escaped = false;
            }
            _ => {
                escaped = false;
                current.push(ch);
            }
        }
    }
    parts.push(current);
    parts
}

fn unquote_param(value: &str) -> String {
    let value = value.trim();
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        let inner = &value[1..value.len() - 1];
        let mut output = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some(escaped) => output.push(escaped),
                    None => output.push('\\'),
                }
            } else {
                output.push(ch);
            }
        }
        output
    } else {
        value.to_owned()
    }
}

fn decode_rfc5987(value: &str) -> String {
    // RFC 5987: charset'language'percent-encoded-value (language may be
    // non-empty, e.g. UTF-8'en'%E2%82%AC.txt).
    let mut parts = value.splitn(3, '\'');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(_), Some(_), Some(encoded)) => percent_decode(encoded),
        _ => percent_decode(value),
    }
}
fn sanitize_filename(value: &str) -> String {
    get_safe_path_name(
        &value
            .chars()
            .map(|ch| {
                if ch == '/' || ch == '\\' || (ch as u32) < 32 {
                    '_'
                } else {
                    ch
                }
            })
            .collect::<String>(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_disposition_prefers_filename_star_regardless_of_order() {
        assert_eq!(
            content_disposition_name(
                "attachment; filename=\"plain.bin\"; filename*=UTF-8''star%20name.bin"
            )
            .as_deref(),
            Some("star name.bin")
        );
        assert_eq!(
            content_disposition_name(
                "attachment; filename*=UTF-8''star%20name.bin; filename=\"plain.bin\""
            )
            .as_deref(),
            Some("star name.bin")
        );
    }

    #[test]
    fn content_disposition_decodes_rfc5987_language_and_quoted_semicolons() {
        assert_eq!(
            content_disposition_name("attachment; filename*=UTF-8'en'%E2%82%AC%20rates.txt")
                .as_deref(),
            Some("€ rates.txt")
        );
        assert_eq!(
            content_disposition_name("attachment; filename=\"a;b.bin\"").as_deref(),
            Some("a;b.bin")
        );
        assert_eq!(
            content_disposition_name("attachment; filename=plain.bin").as_deref(),
            Some("plain.bin")
        );
        assert_eq!(content_disposition_name("attachment"), None);
    }

    #[test]
    fn dotless_names_have_no_extension() {
        assert_eq!(file_extension("html"), "");
        assert_eq!(file_extension("page.HTML"), "html");
        assert_eq!(file_extension("archive.tar.gz"), "gz");
    }
}
