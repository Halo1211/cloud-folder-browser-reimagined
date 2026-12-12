//! Portable cloud-folder providers and their versioned, UI-independent
//! contracts. This crate owns provider logic; application code only supplies
//! hosts, credentials and configuration through [`CloudProviderLoadContext`].

mod allsync;
mod contracts;
mod error;
mod mega;
mod public_files;
mod registry;
pub mod web_index;
mod yandex;

pub use allsync::{
    AllsyncAddress, AllsyncAuthenticationService, AllsyncLoad, AllsyncLoadResult, AllsyncLog,
    AllsyncPasswordLoader, AllsyncPasswordSaver, AllsyncPreload, AllsyncPublicShareProvider,
    AllsyncSavedPassword, AllsyncShareId, parse_allsync_address,
};
pub use contracts::{
    BoxFuture, CloudFolderProvider, CloudFolderProviderV2, CloudProviderCapabilities,
    CloudProviderCredentialRequest, CloudProviderDescriptor, CloudProviderExecutionMode,
    CloudProviderHealthDefinition, CloudProviderHost, CloudProviderLoadContext, CloudProviderV2,
    CredentialBroker, CredentialKind, CredentialPrompt, CredentialRequest, Credentials,
    DownloadCredential, ProgressCallback, ProviderLoad,
};
pub use error::ProviderError;
pub use mega::{
    MegaPublicFolderProvider, MegaPublicLinkSource, MegaPublicNode, MegaPublicNodeKind,
    build_mega_file_link, normalize_legacy_mega_url,
};
pub use public_files::{
    DropboxPublicFileProvider, GenericHttpFileProvider, GoogleDrivePublicFileProvider,
    PublicFileProvider, PublicFileProviderBase, TeraBoxPublicShareProvider,
};
pub use registry::CloudProviderRegistry;
pub use web_index::{
    H5AiIndexProvider, TheTroveIndexProvider, is_exact_byte_count, is_within_root,
    parse_size_to_bytes,
};
pub use yandex::YandexPublicFolderProvider;

pub use cfb_accounts::CloudAccountProvider;
pub use cfb_model::CloudFolder;

/// C# `CloudServiceType` numeric values are preserved for interoperability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum CloudServiceType {
    Yadisk = 0,
    Mega = 1,
    H5Ai = 2,
    Allsync = 3,
    QCloud = 4,
    TheTrove = 5,
    Other = 6,
    Dropbox = 7,
    GoogleDrive = 8,
    TeraBox = 9,
}

pub struct CloudProviderContractVersions;

impl CloudProviderContractVersions {
    pub const V1: i32 = 1;
    pub const V2: i32 = 2;
    pub const CURRENT: i32 = Self::V2;
}
