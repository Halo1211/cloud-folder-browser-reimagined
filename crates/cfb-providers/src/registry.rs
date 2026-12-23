use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, OnceLock, RwLock},
};

use cfb_accounts::{CloudAccountProfile, CloudAccountProvider, ShareCredentialCacheCodec};
use cfb_net::{DebridLinkResolver, DebridProvider, DownloadLinkResolver};
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::{
    AllsyncPublicShareProvider, BoxFuture, CloudFolderProvider, CloudFolderProviderV2,
    CloudProviderCapabilities, CloudProviderDescriptor, CloudProviderExecutionMode,
    CloudProviderHealthDefinition, CloudProviderLoadContext, CloudProviderV2,
    DropboxPublicFileProvider, GenericHttpFileProvider, GoogleDrivePublicFileProvider,
    H5AiIndexProvider, MegaPublicFolderProvider, ProviderError, ProviderLoad,
    TeraBoxPublicShareProvider, TheTroveIndexProvider, YandexPublicFolderProvider,
};

struct RegisteredProvider {
    descriptor: Arc<dyn CloudProviderDescriptor>,
    api_v2: Option<Arc<dyn CloudProviderV2>>,
    folder_v1: Option<Arc<dyn CloudFolderProvider>>,
    folder_v2: Option<Arc<dyn CloudFolderProviderV2>>,
}

/// Thread-safe provider registry. Providers are newest-first and link
/// matchers are isolated so a faulty plugin cannot prevent fallback routing.
///
/// Cloning a registry shares the same underlying provider list; this backs
/// the shared [`CloudProviderRegistry::default`] instance (the C# singleton
/// `CloudProviderRegistry.Default`), so registrations made through one
/// default handle are visible through every other.
#[derive(Clone)]
pub struct CloudProviderRegistry {
    providers: Arc<RwLock<Vec<RegisteredProvider>>>,
}

impl Default for CloudProviderRegistry {
    fn default() -> Self {
        static DEFAULT: OnceLock<CloudProviderRegistry> = OnceLock::new();
        DEFAULT.get_or_init(Self::create_default).clone()
    }
}

impl CloudProviderRegistry {
    pub fn new() -> Self {
        Self {
            providers: Arc::new(RwLock::new(Vec::new())),
        }
    }

    pub fn create_default() -> Self {
        Self::create_default_with_allsync(AllsyncPublicShareProvider::new())
    }

    /// Like [`Self::create_default`], but the built-in AllSync provider uses
    /// the supplied persistent share-password store (mirrors the C# default
    /// constructor loading `savedPasswordsJson`). Without this, saved
    /// AllSync passwords are never sent because the default provider's store
    /// is empty and `ensure_unique` forbids registering a second `"allsync"`.
    pub fn create_default_with_allsync_password_store(
        load: Arc<crate::AllsyncPasswordLoader>,
        save: Arc<crate::AllsyncPasswordSaver>,
    ) -> Self {
        Self::create_default_with_allsync(AllsyncPublicShareProvider::with_password_store(
            load, save,
        ))
    }

    /// Like [`Self::create_default_with_allsync_password_store`], backed by
    /// the encrypted share-credential cache codec.
    pub fn create_default_with_encrypted_allsync_password_store(
        codec: ShareCredentialCacheCodec,
        load_serialized: Arc<dyn Fn() -> Option<String> + Send + Sync>,
        save_serialized: Arc<dyn Fn(String) + Send + Sync>,
    ) -> Self {
        Self::create_default_with_allsync(
            AllsyncPublicShareProvider::with_encrypted_password_store(
                codec,
                load_serialized,
                save_serialized,
            ),
        )
    }

    fn create_default_with_allsync(allsync: AllsyncPublicShareProvider) -> Self {
        let registry = Self::new();
        let builtins: Vec<Arc<dyn CloudProviderDescriptor>> = vec![
            Arc::new(TeraBoxPublicShareProvider::new()),
            Arc::new(DropboxPublicFileProvider::new()),
            Arc::new(GoogleDrivePublicFileProvider::new()),
            Arc::new(MegaPublicFolderProvider::new()),
            Arc::new(YandexPublicFolderProvider::new()),
            Arc::new(H5AiIndexProvider::new()),
            Arc::new(TheTroveIndexProvider::new()),
            Arc::new(allsync.clone()),
            Arc::new(HostIntegratedProvider::qloud()),
            Arc::new(DebridCloudProvider::new(
                CloudAccountProvider::ALL_DEBRID,
                "alldebrid",
                "AllDebrid",
                "https://api.alldebrid.com/v4/user",
            )),
            Arc::new(DebridCloudProvider::new(
                CloudAccountProvider::REAL_DEBRID,
                "real-debrid",
                "Real-Debrid",
                "https://api.real-debrid.com/rest/1.0/user",
            )),
            Arc::new(DebridCloudProvider::new(
                CloudAccountProvider::DEBRID_LINK,
                "debrid-link",
                "Debrid-Link",
                "https://debrid-link.com/api/v2/account/infos",
            )),
            Arc::new(DebridCloudProvider::new(
                CloudAccountProvider::PREMIUMIZE,
                "premiumize",
                "Premiumize.me",
                "https://www.premiumize.me/api/account/info",
            )),
            Arc::new(DebridCloudProvider::new(
                CloudAccountProvider::TOR_BOX,
                "torbox",
                "TorBox",
                "https://api.torbox.app/v1/api/user/me",
            )),
            Arc::new(GenericHttpFileProvider::new()),
        ];
        if let Ok(mut providers) = registry.providers.write() {
            providers.extend(builtins.into_iter().map(|descriptor| RegisteredProvider {
                descriptor,
                api_v2: None,
                folder_v1: None,
                folder_v2: None,
            }));
            for entry in providers.iter_mut() {
                if entry.descriptor.contract_version() == 2 {
                    entry.api_v2 = Some(v2_marker(entry.descriptor.clone()));
                }
            }
        }
        // The entries need concrete loading trait objects, so register the
        // built-ins through a second pass instead of depending on reflection.
        registry.install_builtin_loaders(&allsync);
        registry
    }

    fn install_builtin_loaders(&self, allsync: &AllsyncPublicShareProvider) {
        let mut providers = match self.providers.write() {
            Ok(guard) => guard,
            Err(_) => return,
        };
        for entry in providers.iter_mut() {
            match entry.descriptor.id() {
                "terabox" => {
                    let provider: Arc<dyn CloudFolderProviderV2> =
                        Arc::new(TeraBoxPublicShareProvider::new());
                    entry.api_v2 = Some(provider.clone());
                    entry.folder_v1 = Some(Arc::new(TeraBoxPublicShareProvider::new()));
                    entry.folder_v2 = Some(provider);
                }
                "dropbox" => {
                    let provider: Arc<dyn CloudFolderProviderV2> =
                        Arc::new(DropboxPublicFileProvider::new());
                    entry.api_v2 = Some(provider.clone());
                    entry.folder_v1 = Some(Arc::new(DropboxPublicFileProvider::new()));
                    entry.folder_v2 = Some(provider);
                }
                "google-drive" => {
                    let provider: Arc<dyn CloudFolderProviderV2> =
                        Arc::new(GoogleDrivePublicFileProvider::new());
                    entry.api_v2 = Some(provider.clone());
                    entry.folder_v1 = Some(Arc::new(GoogleDrivePublicFileProvider::new()));
                    entry.folder_v2 = Some(provider);
                }
                "mega" => {
                    let provider: Arc<dyn CloudFolderProviderV2> =
                        Arc::new(MegaPublicFolderProvider::new());
                    entry.api_v2 = Some(provider.clone());
                    entry.folder_v2 = Some(provider);
                }
                "yandex" => {
                    let provider: Arc<dyn CloudFolderProviderV2> =
                        Arc::new(YandexPublicFolderProvider::new());
                    entry.api_v2 = Some(provider.clone());
                    entry.folder_v2 = Some(provider);
                }
                "h5ai" => {
                    let provider: Arc<dyn CloudFolderProviderV2> =
                        Arc::new(H5AiIndexProvider::new());
                    entry.api_v2 = Some(provider.clone());
                    entry.folder_v2 = Some(provider);
                }
                "thetrove" => {
                    let provider: Arc<dyn CloudFolderProviderV2> =
                        Arc::new(TheTroveIndexProvider::new());
                    entry.api_v2 = Some(provider.clone());
                    entry.folder_v2 = Some(provider);
                }
                "allsync" => {
                    let provider: Arc<dyn CloudFolderProviderV2> = Arc::new(allsync.clone());
                    entry.api_v2 = Some(provider.clone());
                    entry.folder_v2 = Some(provider);
                }
                "qloud" => {
                    let provider: Arc<dyn CloudFolderProviderV2> =
                        Arc::new(HostIntegratedProvider::qloud());
                    entry.api_v2 = Some(provider.clone());
                    entry.folder_v2 = Some(provider);
                }
                "generic-http" => {
                    let provider: Arc<dyn CloudFolderProviderV2> =
                        Arc::new(GenericHttpFileProvider::new());
                    entry.api_v2 = Some(provider.clone());
                    entry.folder_v1 = Some(Arc::new(GenericHttpFileProvider::new()));
                    entry.folder_v2 = Some(provider);
                }
                "alldebrid" | "real-debrid" | "debrid-link" | "premiumize" | "torbox" => {
                    let (account, id, name, endpoint) = match entry.descriptor.id() {
                        "alldebrid" => (
                            CloudAccountProvider::ALL_DEBRID,
                            "alldebrid",
                            "AllDebrid",
                            "https://api.alldebrid.com/v4/user",
                        ),
                        "real-debrid" => (
                            CloudAccountProvider::REAL_DEBRID,
                            "real-debrid",
                            "Real-Debrid",
                            "https://api.real-debrid.com/rest/1.0/user",
                        ),
                        "debrid-link" => (
                            CloudAccountProvider::DEBRID_LINK,
                            "debrid-link",
                            "Debrid-Link",
                            "https://debrid-link.com/api/v2/account/infos",
                        ),
                        "premiumize" => (
                            CloudAccountProvider::PREMIUMIZE,
                            "premiumize",
                            "Premiumize.me",
                            "https://www.premiumize.me/api/account/info",
                        ),
                        _ => (
                            CloudAccountProvider::TOR_BOX,
                            "torbox",
                            "TorBox",
                            "https://api.torbox.app/v1/api/user/me",
                        ),
                    };
                    entry.api_v2 = Some(Arc::new(DebridCloudProvider::new(
                        account, id, name, endpoint,
                    )));
                }
                _ => {}
            }
        }
    }

    pub fn providers(&self) -> Vec<Arc<dyn CloudProviderDescriptor>> {
        self.providers.read().map_or_else(
            |_| Vec::new(),
            |list| {
                list.iter()
                    .map(|entry| Arc::clone(&entry.descriptor))
                    .collect()
            },
        )
    }

    pub fn register_descriptor(
        &self,
        provider: Arc<dyn CloudProviderDescriptor>,
    ) -> Result<(), ProviderError> {
        Self::validate_descriptor(provider.as_ref())?;
        let mut entries = self
            .providers
            .write()
            .map_err(|_| ProviderError::Request("provider registry lock is poisoned".to_owned()))?;
        ensure_unique(entries.as_slice(), std::slice::from_ref(&provider))?;
        // A v2 descriptor registered this way must still be discoverable
        // for account lookups (C# finds v2 providers via `OfType` regardless
        // of registration path). Rust trait objects cannot be downcast to
        // `CloudProviderV2`, so a delegating marker backs account queries;
        // providers with custom v2 behaviour should use
        // [`Self::register_v2`] or [`Self::register_v2_folder`] instead,
        // which retain the real implementation.
        let api_v2 = (provider.contract_version() == 2)
            .then(|| v2_marker(Arc::clone(&provider)) as Arc<dyn CloudProviderV2>);
        entries.insert(
            0,
            RegisteredProvider {
                descriptor: provider,
                api_v2,
                folder_v1: None,
                folder_v2: None,
            },
        );
        Ok(())
    }

    /// Registers a batch of descriptors atomically (newest first, order
    /// preserved), mirroring the C# plugin registration path: duplicate ids
    /// inside the batch and against existing entries are rejected before
    /// anything is inserted.
    pub fn register_descriptors(
        &self,
        providers: Vec<Arc<dyn CloudProviderDescriptor>>,
    ) -> Result<(), ProviderError> {
        for provider in &providers {
            Self::validate_descriptor(provider.as_ref())?;
        }
        let mut entries = self
            .providers
            .write()
            .map_err(|_| ProviderError::Request("provider registry lock is poisoned".to_owned()))?;
        ensure_unique(entries.as_slice(), &providers)?;
        let mut registered: Vec<RegisteredProvider> = providers
            .into_iter()
            .map(|provider| {
                let api_v2 = (provider.contract_version() == 2)
                    .then(|| v2_marker(Arc::clone(&provider)) as Arc<dyn CloudProviderV2>);
                RegisteredProvider {
                    descriptor: provider,
                    api_v2,
                    folder_v1: None,
                    folder_v2: None,
                }
            })
            .collect();
        registered.extend(entries.drain(..));
        *entries = registered;
        Ok(())
    }

    /// Registers a Provider API v2 provider that is not necessarily a folder
    /// loader (e.g. account/resolver-only providers), retaining its real
    /// v2 behaviour for `get_for_account`, `validate_account` and
    /// `create_link_resolver`.
    pub fn register_v2(&self, provider: Arc<dyn CloudProviderV2>) -> Result<(), ProviderError> {
        Self::validate_descriptor(provider.as_ref())?;
        if provider.api_contract_version() != 2 {
            return Err(ProviderError::not_supported(format!(
                "Provider '{}' uses contract v{}; this application supports v2.",
                provider.id(),
                provider.api_contract_version(),
            )));
        }
        let descriptor: Arc<dyn CloudProviderDescriptor> = provider.clone();
        let mut entries = self
            .providers
            .write()
            .map_err(|_| ProviderError::Request("provider registry lock is poisoned".to_owned()))?;
        ensure_unique(entries.as_slice(), std::slice::from_ref(&descriptor))?;
        entries.insert(
            0,
            RegisteredProvider {
                descriptor,
                api_v2: Some(provider),
                folder_v1: None,
                folder_v2: None,
            },
        );
        Ok(())
    }

    pub fn register_v1_folder(
        &self,
        provider: Arc<dyn CloudFolderProvider>,
    ) -> Result<(), ProviderError> {
        Self::validate_descriptor(provider.as_ref())?;
        if provider.contract_version() != 1 {
            return Err(ProviderError::not_supported(format!(
                "Provider '{}' uses contract v{}; this application supports v2.",
                provider.id(),
                provider.contract_version(),
            )));
        }
        let descriptor: Arc<dyn CloudProviderDescriptor> = provider.clone();
        let mut entries = self
            .providers
            .write()
            .map_err(|_| ProviderError::Request("provider registry lock is poisoned".to_owned()))?;
        ensure_unique(entries.as_slice(), std::slice::from_ref(&descriptor))?;
        entries.insert(
            0,
            RegisteredProvider {
                descriptor,
                api_v2: None,
                folder_v1: Some(provider),
                folder_v2: None,
            },
        );
        Ok(())
    }

    pub fn register_v2_folder(
        &self,
        provider: Arc<dyn CloudFolderProviderV2>,
    ) -> Result<(), ProviderError> {
        Self::validate_descriptor(provider.as_ref())?;
        let declared_version = provider.contract_version();
        let api_version = if declared_version == 1 {
            provider.api_contract_version()
        } else {
            declared_version
        };
        if api_version != 2 {
            return Err(ProviderError::not_supported(format!(
                "Provider '{}' uses contract v{}; this application supports v2.",
                provider.id(),
                api_version,
            )));
        }
        let descriptor: Arc<dyn CloudProviderDescriptor> = provider.clone();
        let api_v2: Arc<dyn CloudProviderV2> = provider.clone();
        let mut entries = self
            .providers
            .write()
            .map_err(|_| ProviderError::Request("provider registry lock is poisoned".to_owned()))?;
        ensure_unique(entries.as_slice(), std::slice::from_ref(&descriptor))?;
        entries.insert(
            0,
            RegisteredProvider {
                descriptor,
                api_v2: Some(api_v2),
                folder_v1: None,
                folder_v2: Some(provider),
            },
        );
        Ok(())
    }

    fn validate_descriptor(provider: &dyn CloudProviderDescriptor) -> Result<(), ProviderError> {
        if provider.id().trim().is_empty() {
            return Err(ProviderError::invalid_input(
                "A cloud provider must have a stable, non-empty id.",
            ));
        }
        if provider.contract_version() != 1 && provider.contract_version() != 2 {
            return Err(ProviderError::not_supported(format!(
                "Provider '{}' uses contract v{}; this application supports v2.",
                provider.id(),
                provider.contract_version()
            )));
        }
        Ok(())
    }

    pub fn resolve(&self, value: &str) -> Option<Arc<dyn CloudProviderDescriptor>> {
        let uri = Url::parse(value).ok()?;
        let providers = self
            .providers
            .read()
            .ok()?
            .iter()
            .map(|provider| Arc::clone(&provider.descriptor))
            .collect::<Vec<_>>();
        providers.iter().find_map(|provider| {
            if !provider
                .capabilities()
                .contains(CloudProviderCapabilities::BROWSE)
            {
                return None;
            }
            catch_unwind(AssertUnwindSafe(|| provider.can_handle(&uri)))
                .ok()
                .filter(|matches| *matches)
                .map(|_| Arc::clone(provider))
        })
    }

    /// The per-provider proxy route key for a share URL, when a registered
    /// provider can handle it.
    pub fn route_key_for_url(&self, value: &str) -> Option<String> {
        let provider = self.resolve(value)?;
        Some(Self::proxy_route_key(provider.id()).to_owned())
    }

    pub async fn load_async(
        &self,
        value: &str,
        context: &CloudProviderLoadContext,
        progress: Option<crate::ProgressCallback>,
        cancellation: &CancellationToken,
    ) -> Result<ProviderLoad, ProviderError> {
        let provider = self.resolve(value).ok_or_else(|| {
            ProviderError::not_supported("No registered provider can handle this link.")
        })?;
        let entry = self
            .providers
            .read()
            .map_err(|_| ProviderError::Request("provider registry lock is poisoned".to_owned()))?
            .iter()
            .find(|candidate| {
                candidate
                    .descriptor
                    .id()
                    .eq_ignore_ascii_case(provider.id())
            })
            .map(|candidate| (candidate.folder_v2.clone(), candidate.folder_v1.clone()))
            .ok_or_else(|| {
                ProviderError::not_supported(format!(
                    "Provider '{}' is no longer registered.",
                    provider.id()
                ))
            })?;
        let provider_context = context
            .clone()
            .with_route_key(Self::proxy_route_key(provider.id()));
        if let Some(loader) = entry.0 {
            return loader
                .load(&provider_context, value, progress, cancellation)
                .await;
        }
        if let Some(loader) = entry.1 {
            return loader.load(value, progress, cancellation).await;
        }
        Err(ProviderError::not_supported(format!(
            "Provider '{}' can identify this link but has no folder loader.",
            provider.display_name()
        )))
    }

    fn proxy_route_key(provider_id: &str) -> &str {
        match provider_id {
            "mega" => "Mega",
            "yandex" => "Yadisk",
            "allsync" => "Allsync",
            "terabox" => "TeraBox",
            "google-drive" => "GoogleDrive",
            "h5ai" => "h5ai",
            "thetrove" => "TheTrove",
            "qloud" => "QCloud",
            "generic-http" => "Other",
            "alldebrid" => "AllDebrid",
            "real-debrid" => "RealDebrid",
            "debrid-link" => "DebridLink",
            "premiumize" => "Premiumize",
            "torbox" => "TorBox",
            other => other,
        }
    }

    pub async fn load_portable_async(
        &self,
        value: &str,
        progress: Option<crate::ProgressCallback>,
        cancellation: &CancellationToken,
    ) -> Result<ProviderLoad, ProviderError> {
        self.load_async(
            value,
            &CloudProviderLoadContext::default(),
            progress,
            cancellation,
        )
        .await
    }

    pub fn get_for_account(
        &self,
        provider: CloudAccountProvider,
    ) -> Option<Arc<dyn CloudProviderV2>> {
        self.providers.read().ok()?.iter().find_map(|entry| {
            let api = entry.api_v2.as_ref()?;
            (entry.descriptor.account_provider() == Some(provider)).then(|| Arc::clone(api))
        })
    }

    pub async fn validate_account(
        &self,
        profile: &CloudAccountProfile,
        cancellation: &CancellationToken,
    ) -> Result<(), ProviderError> {
        let provider = self.get_for_account(profile.provider).ok_or_else(|| {
            ProviderError::not_supported(format!(
                "No Provider API v2 account integration is registered for {}.",
                profile.provider.provider_name()
            ))
        })?;
        provider.validate_account(profile, cancellation).await
    }

    pub fn create_link_resolver(
        &self,
        profile: &CloudAccountProfile,
    ) -> Option<Box<dyn DownloadLinkResolver>> {
        self.get_for_account(profile.provider)?
            .create_link_resolver(profile)
    }

    pub fn supports_link_resolver(&self, provider: CloudAccountProvider) -> bool {
        self.get_for_account(provider).is_some_and(|item| {
            item.capabilities()
                .contains(CloudProviderCapabilities::LINK_RESOLVER)
        })
    }

    /// Refreshes the HTTP client of every registered provider that accepts
    /// one, so debrid account checks and link resolution honour the app's
    /// configured proxy/DNS settings instead of a bare default client.
    pub fn set_http_client(&self, client: reqwest::Client) {
        if let Ok(entries) = self.providers.read() {
            for entry in entries.iter() {
                if let Some(api) = &entry.api_v2 {
                    api.set_http_client(client.clone());
                }
            }
        }
    }

    pub fn get_health_definitions(&self) -> Vec<CloudProviderHealthDefinition> {
        let Ok(providers) = self.providers.read() else {
            return Vec::new();
        };
        let mut health: Vec<CloudProviderHealthDefinition> = Vec::new();
        for item in &*providers {
            if let Some(definition) = item.descriptor.health_check()
                && !health.iter().any(|existing| {
                    existing
                        .route_key
                        .eq_ignore_ascii_case(&definition.route_key)
                })
            {
                health.push(definition);
            }
        }
        health
    }
}

fn v2_marker(descriptor: Arc<dyn CloudProviderDescriptor>) -> Arc<dyn CloudProviderV2> {
    Arc::new(V2Marker(descriptor))
}

struct V2Marker(Arc<dyn CloudProviderDescriptor>);
impl CloudProviderDescriptor for V2Marker {
    fn id(&self) -> &str {
        self.0.id()
    }
    fn display_name(&self) -> &str {
        self.0.display_name()
    }
    fn service_type(&self) -> crate::CloudServiceType {
        self.0.service_type()
    }
    fn capabilities(&self) -> CloudProviderCapabilities {
        self.0.capabilities()
    }
    fn contract_version(&self) -> i32 {
        2
    }
    fn execution_mode(&self) -> CloudProviderExecutionMode {
        self.0.execution_mode()
    }
    fn account_provider(&self) -> Option<CloudAccountProvider> {
        self.0.account_provider()
    }
    fn health_check(&self) -> Option<CloudProviderHealthDefinition> {
        self.0.health_check()
    }
    fn can_handle(&self, uri: &Url) -> bool {
        self.0.can_handle(uri)
    }
}
impl CloudProviderV2 for V2Marker {}

fn ensure_unique(
    existing: &[RegisteredProvider],
    registering: &[Arc<dyn CloudProviderDescriptor>],
) -> Result<(), ProviderError> {
    // C# distinguishes duplicates inside one registration batch ("plugin")
    // from duplicates against the already-registered providers.
    for (index, provider) in registering.iter().enumerate() {
        if registering[..index]
            .iter()
            .any(|other| other.id().eq_ignore_ascii_case(provider.id()))
        {
            return Err(ProviderError::invalid_input(format!(
                "The plugin contains more than one provider with id '{}'.",
                provider.id()
            )));
        }
    }
    for (index, provider) in registering.iter().enumerate() {
        if registering[..index]
            .iter()
            .any(|other| other.id().eq_ignore_ascii_case(provider.id()))
            || existing
                .iter()
                .any(|other| other.descriptor.id().eq_ignore_ascii_case(provider.id()))
        {
            return Err(ProviderError::invalid_input(format!(
                "A cloud provider with id '{}' is already registered.",
                provider.id()
            )));
        }
    }
    Ok(())
}

struct HostIntegratedProvider {
    id: &'static str,
    display: &'static str,
    service: crate::CloudServiceType,
    capabilities: CloudProviderCapabilities,
    host_predicate: fn(&str) -> bool,
}

impl HostIntegratedProvider {
    fn qloud() -> Self {
        Self {
            id: "qloud",
            display: "Qloud",
            service: crate::CloudServiceType::QCloud,
            capabilities: CloudProviderCapabilities::BROWSE
                | CloudProviderCapabilities::DIRECT_DOWNLOAD
                | CloudProviderCapabilities::RESUME
                | CloudProviderCapabilities::AUTHENTICATION,
            host_predicate: |host| {
                host.split('.')
                    .any(|label| label.eq_ignore_ascii_case("qloud"))
            },
        }
    }
}

impl CloudProviderDescriptor for HostIntegratedProvider {
    fn id(&self) -> &str {
        self.id
    }
    fn display_name(&self) -> &str {
        self.display
    }
    fn service_type(&self) -> crate::CloudServiceType {
        self.service
    }
    fn capabilities(&self) -> CloudProviderCapabilities {
        self.capabilities
    }
    fn contract_version(&self) -> i32 {
        2
    }
    fn execution_mode(&self) -> CloudProviderExecutionMode {
        CloudProviderExecutionMode::HostIntegrated
    }
    fn can_handle(&self, uri: &Url) -> bool {
        matches!(uri.scheme(), "http" | "https") && uri.host_str().is_some_and(self.host_predicate)
    }
}
impl CloudProviderV2 for HostIntegratedProvider {}
impl CloudFolderProviderV2 for HostIntegratedProvider {
    fn load<'a>(
        &'a self,
        context: &'a CloudProviderLoadContext,
        value: &'a str,
        progress: Option<crate::ProgressCallback>,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<ProviderLoad, ProviderError>> {
        let host = context.require_host(self.id);
        Box::pin(async move {
            host?
                .load_host_integrated(self.id, value, progress, cancellation)
                .await
        })
    }
}

struct DebridCloudProvider {
    account: CloudAccountProvider,
    id: &'static str,
    name: &'static str,
    health: Option<CloudProviderHealthDefinition>,
    http: RwLock<reqwest::Client>,
}

impl DebridCloudProvider {
    fn new(
        account: CloudAccountProvider,
        id: &'static str,
        name: &'static str,
        endpoint: &str,
    ) -> Self {
        Self::with_http_client(account, id, name, endpoint, reqwest::Client::new())
    }

    fn with_http_client(
        account: CloudAccountProvider,
        id: &'static str,
        name: &'static str,
        endpoint: &str,
        http: reqwest::Client,
    ) -> Self {
        Self {
            account,
            id,
            name,
            http: RwLock::new(http),
            health: crate::contracts::health(
                match account {
                    CloudAccountProvider::ALL_DEBRID => "AllDebrid",
                    CloudAccountProvider::REAL_DEBRID => "RealDebrid",
                    CloudAccountProvider::DEBRID_LINK => "DebridLink",
                    CloudAccountProvider::PREMIUMIZE => "Premiumize",
                    _ => "TorBox",
                },
                name,
                endpoint,
            ),
        }
    }
    fn debrid_provider(&self) -> DebridProvider {
        match self.account {
            CloudAccountProvider::ALL_DEBRID => DebridProvider::AllDebrid,
            CloudAccountProvider::REAL_DEBRID => DebridProvider::RealDebrid,
            CloudAccountProvider::DEBRID_LINK => DebridProvider::DebridLink,
            CloudAccountProvider::PREMIUMIZE => DebridProvider::Premiumize,
            _ => DebridProvider::TorBox,
        }
    }
    fn http(&self) -> reqwest::Client {
        self.http
            .read()
            .map(|client| client.clone())
            .unwrap_or_else(|_| reqwest::Client::new())
    }
}
impl CloudProviderDescriptor for DebridCloudProvider {
    fn id(&self) -> &str {
        self.id
    }
    fn display_name(&self) -> &str {
        self.name
    }
    fn service_type(&self) -> crate::CloudServiceType {
        crate::CloudServiceType::Other
    }
    fn capabilities(&self) -> CloudProviderCapabilities {
        CloudProviderCapabilities::ACCOUNT_VALIDATION
            | CloudProviderCapabilities::LINK_RESOLVER
            | CloudProviderCapabilities::HEALTH_CHECK
            | CloudProviderCapabilities::AUTHENTICATION
    }
    fn contract_version(&self) -> i32 {
        2
    }
    fn account_provider(&self) -> Option<CloudAccountProvider> {
        Some(self.account)
    }
    fn health_check(&self) -> Option<CloudProviderHealthDefinition> {
        self.health.clone()
    }
    fn can_handle(&self, _uri: &Url) -> bool {
        false
    }
}
impl CloudProviderV2 for DebridCloudProvider {
    fn create_link_resolver(
        &self,
        profile: &CloudAccountProfile,
    ) -> Option<Box<dyn DownloadLinkResolver>> {
        // C# `DebridLinkResolver` throws when the profile has no API key;
        // the Rust `Option` equivalent is no resolver.
        if profile.secret.trim().is_empty() {
            return None;
        }
        DebridLinkResolver::official(self.debrid_provider(), profile.secret.clone(), self.http())
            .ok()
            .map(|resolver| Box::new(resolver) as Box<dyn DownloadLinkResolver>)
    }
    fn validate_account<'a>(
        &'a self,
        profile: &'a CloudAccountProfile,
        cancellation: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<(), ProviderError>> {
        Box::pin(async move {
            if cancellation.is_cancelled() {
                return Err(ProviderError::Cancelled);
            }
            if profile.secret.trim().is_empty() {
                return Err(ProviderError::invalid_input(
                    "The selected debrid account has no API key.",
                ));
            }
            // `cfb-net`'s `validate_account` selects the provider's account
            // endpoint itself; the resolver is therefore built with the
            // official resolve endpoint and no misleading per-call endpoint
            // wiring lives here. The provider-owned HTTP client is reused
            // instead of constructing a fresh client per call.
            let resolver = DebridLinkResolver::official(
                self.debrid_provider(),
                profile.secret.clone(),
                self.http(),
            )
            .map_err(|error| ProviderError::Request(error.to_string()))?;
            if cancellation.is_cancelled() {
                return Err(ProviderError::Cancelled);
            }
            resolver
                .validate_account(cancellation)
                .await
                .map_err(|error| ProviderError::Request(error.to_string()))
        })
    }
    fn set_http_client(&self, client: reqwest::Client) {
        if let Ok(mut http) = self.http.write() {
            *http = client;
        }
    }
}
