//! Folder tree, sync-plan comparison, saved-folder cache and checksum
//! manifest models ported from `CloudFolderBrowser/Folder` and
//! `CloudFolderBrowser/Sync`. Pure logic: no UI and no network access
//! (filesystem access is limited to explicit local scans/caches).

pub mod checksum;
pub mod error;
pub mod folder;
pub mod paths;
pub mod persistence;
pub mod saved_cache;
pub mod sync;

pub use checksum::{ChecksumManifestEntry, ChecksumManifestStore, compute_sha256_file};
pub use error::ModelError;
pub use folder::{
    CloudFile, CloudFolder, IFolder, LocalFile, LocalFolder, RemoteResource, RemoteResourceList,
    min_datetime, normalize_folder_name,
};
pub use sync::{
    SyncDifference, SyncPlanAction, SyncPlanBuilder, SyncPlanItem, SyncPlanProgress, apply_plan,
    build_sync_plan, build_sync_plan_cancellable, build_sync_plan_simple,
};
