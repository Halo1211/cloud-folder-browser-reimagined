//! Sync-plan types and comparison ported from
//! `CloudFolderBrowser/Sync/SyncPlan.cs` plus the plan builder in
//! `MainFormModel.BuildSyncPlanAsync` (the builder lives outside the
//! `Sync` folder upstream, but `SyncPlanTests` exercise it directly, so
//! it is ported here as [`build_sync_plan`]).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::checksum::ChecksumManifestStore;
use crate::error::ModelError;
use crate::folder::{CloudFile, CloudFolder, min_datetime};
use crate::paths::{
    apply_file_name_override, get_safe_download_path, get_safe_path_name, normalize_cloud_path,
    percent_decode,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SyncPlanAction {
    #[default]
    Download,
    Overwrite,
    Skip,
    Rename,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncDifference {
    Missing,
    UpToDate,
    SizeMismatch,
    ModifiedMismatch,
    ChecksumMismatch,
    Unverified,
    PathConflict,
}

/// Progress report emitted while a plan is built
/// (C# `readonly record struct SyncPlanProgress`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncPlanProgress {
    pub processed: usize,
    pub total: usize,
    pub current_file: String,
}

/// One file's planned treatment (C# `SyncPlanItem`).
#[derive(Debug, Clone, PartialEq)]
pub struct SyncPlanItem {
    pub file: CloudFile,
    pub difference: SyncDifference,
    pub reason: String,
    pub existing_path: PathBuf,
    pub action: SyncPlanAction,
    pub target_name: String,
}

impl SyncPlanItem {
    pub fn new(
        file: CloudFile,
        difference: SyncDifference,
        action: SyncPlanAction,
        reason: impl Into<String>,
        existing_path: PathBuf,
    ) -> Self {
        Self {
            target_name: file.name.clone(),
            file,
            difference,
            reason: reason.into(),
            existing_path,
            action,
        }
    }

    /// Writes this item's action back onto the file (rename overrides are
    /// sanitized) and returns the file (C# `Apply`).
    ///
    /// Plan items own cloned files (the C# item aliases the file stored
    /// in the folder tree), so this only mutates the plan's copy. Use
    /// [`apply_to`](Self::apply_to) to propagate the result into a
    /// folder tree the UI renders from.
    pub fn apply(&mut self) -> &mut CloudFile {
        self.file.planned_action = self.action;
        self.file.local_name_override = if self.action == SyncPlanAction::Rename {
            self.get_safe_target_name()
        } else {
            String::new()
        };
        &mut self.file
    }

    /// Applies this item and copies the outcome onto the file with the
    /// same normalized cloud path inside `folder` (searched pre-order,
    /// including subfolders). Returns `false` when no such file exists
    /// in the tree. This restores the C# behaviour where `Apply()`
    /// mutates the very object stored in `CloudFolder.Files`.
    pub fn apply_to(&mut self, folder: &mut CloudFolder) -> bool {
        self.apply();
        match find_file_mut(folder, &self.file.path) {
            Some(file) => {
                file.planned_action = self.file.planned_action;
                file.local_name_override
                    .clone_from(&self.file.local_name_override);
                true
            }
            None => false,
        }
    }

    #[must_use]
    pub fn get_safe_target_name(&self) -> String {
        get_safe_path_name(&self.target_name)
    }

    /// The remote path this file will be fetched from, with the
    /// sanitized rename substituted when renaming.
    #[must_use]
    pub fn get_target_cloud_path(&self) -> String {
        let path = if self.action == SyncPlanAction::Rename {
            apply_file_name_override(&self.file.path, &self.get_safe_target_name())
        } else {
            self.file.path.clone()
        };
        path.replace('\\', "/")
    }

    /// The local path this file will be written to.
    pub fn get_target_local_path(&self) -> Result<PathBuf, ModelError> {
        self.get_target_local_path_for(self.action, &self.target_name)
    }

    pub fn get_target_local_path_for(
        &self,
        action: SyncPlanAction,
        target_name: &str,
    ) -> Result<PathBuf, ModelError> {
        // Path::parent() yields Some("") for a bare relative file name
        // ("file.bin"); that is no directory, matching the C#
        // GetDirectoryName null case that throws.
        let directory = self
            .existing_path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .ok_or(ModelError::NoParentDirectory)?;
        if action == SyncPlanAction::Rename {
            Ok(
                directory.join(get_safe_path_name(&percent_decode(&get_safe_path_name(
                    target_name,
                )))),
            )
        } else {
            Ok(self.existing_path.clone())
        }
    }
}

/// First file (pre-order) whose normalized cloud path equals `path`.
fn find_file_mut<'a>(folder: &'a mut CloudFolder, path: &str) -> Option<&'a mut CloudFile> {
    let wanted = normalize_cloud_path(path);
    if let Some(file) = folder
        .files
        .iter_mut()
        .find(|file| normalize_cloud_path(&file.path) == wanted)
    {
        return Some(file);
    }
    folder
        .subfolders
        .iter_mut()
        .find_map(|subfolder| find_file_mut(subfolder, path))
}

/// Applies every item to the first folder tree containing its file and
/// returns how many items matched a tree file. Plan items own clones,
/// so call this (or [`SyncPlanItem::apply_to`] per tree) when the UI
/// renders planned state from the trees.
pub fn apply_plan(items: &mut [SyncPlanItem], folders: &mut [CloudFolder]) -> usize {
    let mut matched = 0;
    for item in items {
        if folders.iter_mut().any(|folder| item.apply_to(folder)) {
            matched += 1;
        }
    }
    matched
}

/// Optional collaborators for [`build_sync_plan`].
#[derive(Default)]
pub struct SyncPlanBuilder<'a> {
    /// Baseline store consulted when `verify_sha256` is requested. The
    /// C# builder always uses `ChecksumManifestStore.Default`; pass
    /// `Some(&store)` (e.g. `ChecksumManifestStore::default_store()`)
    /// to reproduce that behaviour. Requesting verification with no
    /// store is an `InvalidInput` error, never a silent degradation to
    /// "no baseline" for every file.
    pub checksum_store: Option<&'a ChecksumManifestStore>,
    pub progress: Option<&'a mut dyn FnMut(SyncPlanProgress)>,
    pub cancelled: Option<&'a AtomicBool>,
}

/// Builds a sync plan with default collaborators. Like the C#
/// builder, verification uses the default manifest store
/// (`ChecksumManifestStore::default_store()`) when requested.
pub fn build_sync_plan_simple(
    checked_folders: &[CloudFolder],
    mixed_folders: &[CloudFolder],
    sync_folder_path: &Path,
    skip_matching_files: bool,
    verify_sha256: bool,
) -> Result<Vec<SyncPlanItem>, ModelError> {
    let default_store = ChecksumManifestStore::default_store();
    let builder = if verify_sha256 {
        SyncPlanBuilder {
            checksum_store: Some(&default_store),
            ..SyncPlanBuilder::default()
        }
    } else {
        SyncPlanBuilder::default()
    };
    build_sync_plan(
        checked_folders,
        mixed_folders,
        sync_folder_path,
        skip_matching_files,
        verify_sha256,
        builder,
    )
}

/// Compares the selected cloud files against `sync_folder_path`.
///
/// - Checked folders contribute their whole (flattened) trees; mixed
///   folders contribute only their direct files.
/// - Files are de-duplicated by exact normalized cloud path
///   (case-sensitive, no decoding), keeping the first occurrence.
/// - Missing files become `Download`; size/modified mismatches become
///   `Overwrite`; with `skip_matching_files` up-to-date files are
///   omitted, otherwise they appear as `UpToDate`/`Overwrite`.
/// - When `verify_sha256` is set, files whose size matches are checked
///   against the manifest store: corruption yields `ChecksumMismatch`,
///   a missing baseline yields `Unverified` (omitted when skipping).
///   Setting `verify_sha256` without a store is an `InvalidInput`
///   error rather than a plan that silently reports every match as
///   unverified.
/// - Plan items own cloned files; use [`SyncPlanItem::apply_to`] or
///   [`apply_plan`] to write planned state back into the folder trees.
pub fn build_sync_plan(
    checked_folders: &[CloudFolder],
    mixed_folders: &[CloudFolder],
    sync_folder_path: &Path,
    skip_matching_files: bool,
    verify_sha256: bool,
    builder: SyncPlanBuilder<'_>,
) -> Result<Vec<SyncPlanItem>, ModelError> {
    build_sync_plan_cancellable(
        checked_folders,
        mixed_folders,
        sync_folder_path,
        skip_matching_files,
        verify_sha256,
        builder,
        || false,
    )
}

/// Builds a sync plan with a cancellation predicate checked during traversal and hashing.
pub fn build_sync_plan_cancellable(
    checked_folders: &[CloudFolder],
    mixed_folders: &[CloudFolder],
    sync_folder_path: &Path,
    skip_matching_files: bool,
    verify_sha256: bool,
    builder: SyncPlanBuilder<'_>,
    should_cancel: impl Fn() -> bool,
) -> Result<Vec<SyncPlanItem>, ModelError> {
    let SyncPlanBuilder {
        checksum_store,
        mut progress,
        cancelled,
    } = builder;

    let is_cancelled =
        || should_cancel() || cancelled.is_some_and(|flag| flag.load(Ordering::Relaxed));
    if is_cancelled() {
        return Err(ModelError::Cancelled);
    }
    if verify_sha256 && checksum_store.is_none() {
        return Err(ModelError::InvalidInput(
            "SHA-256 verification requires a checksum manifest store.".to_owned(),
        ));
    }

    let mut selected_files: Vec<CloudFile> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut push_unique = |file: &CloudFile, out: &mut Vec<CloudFile>| {
        if seen.insert(normalize_cloud_path(&file.path)) {
            out.push(file.clone());
        }
    };
    let files = checked_folders
        .iter()
        .flat_map(CloudFolder::iter_files)
        .chain(mixed_folders.iter().flat_map(|folder| &folder.files));
    for file in files {
        if is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        push_unique(file, &mut selected_files);
    }

    let total = selected_files.len();
    let mut plan: Vec<SyncPlanItem> = Vec::with_capacity(total);

    let mut checksum_snapshot = None;
    for (index, cloud_file) in selected_files.into_iter().enumerate() {
        if is_cancelled() {
            return Err(ModelError::Cancelled);
        }
        if let Some(callback) = progress.as_mut() {
            callback(SyncPlanProgress {
                processed: index,
                total,
                current_file: cloud_file.name.clone(),
            });
        }
        if is_cancelled() {
            return Err(ModelError::Cancelled);
        }

        let local_path = get_safe_download_path(sync_folder_path, &cloud_file.path)?;
        let metadata = match std::fs::metadata(&local_path) {
            Ok(metadata) if metadata.is_file() => metadata,
            Ok(metadata) => {
                let reason = if metadata.is_dir() {
                    "A local directory already exists at this path"
                } else {
                    "A local non-regular file already exists at this path"
                };
                plan.push(SyncPlanItem::new(
                    cloud_file,
                    SyncDifference::PathConflict,
                    SyncPlanAction::Skip,
                    reason,
                    local_path,
                ));
                continue;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                validate_missing_file_parent(&local_path)?;
                plan.push(SyncPlanItem::new(
                    cloud_file,
                    SyncDifference::Missing,
                    SyncPlanAction::Download,
                    "File is missing locally",
                    local_path,
                ));
                continue;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotADirectory => {
                return Err(blocked_target_parent(&local_path));
            }
            Err(error) => return Err(error.into()),
        };

        // A legitimate empty cloud file has size 0; providers that could
        // not obtain metadata mark the size as unknown instead.
        let same_size = !cloud_file.has_known_size
            || (cloud_file.size >= 0 && metadata.len() == cloud_file.size as u64);
        if !same_size {
            let reason = format!(
                "Size differs: local {}, cloud {} bytes",
                group_thousands(metadata.len()),
                group_thousands_signed(cloud_file.size)
            );
            plan.push(SyncPlanItem::new(
                cloud_file,
                SyncDifference::SizeMismatch,
                SyncPlanAction::Overwrite,
                reason,
                local_path,
            ));
            continue;
        }

        let local_modified = metadata
            .modified()
            .ok()
            .map(chrono::DateTime::<chrono::Utc>::from);
        if cloud_file.modified > min_datetime()
            && local_modified
                .is_some_and(|time| cloud_file.modified > time + chrono::Duration::seconds(2))
        {
            let reason = format!("Cloud file is newer ({})", cloud_file.modified);
            plan.push(SyncPlanItem::new(
                cloud_file,
                SyncDifference::ModifiedMismatch,
                SyncPlanAction::Overwrite,
                reason,
                local_path,
            ));
            continue;
        }

        if verify_sha256 && let Some(store) = checksum_store {
            if checksum_snapshot.is_none() {
                checksum_snapshot = Some(store.snapshot()?);
            }
            let verified = checksum_snapshot
                .as_ref()
                .map(|snapshot| snapshot.verify_file(&local_path, &is_cancelled))
                .transpose()?
                .flatten();
            match verified {
                Some(false) => {
                    plan.push(SyncPlanItem::new(
                        cloud_file,
                        SyncDifference::ChecksumMismatch,
                        SyncPlanAction::Overwrite,
                        "Local SHA-256 differs from the stored manifest",
                        local_path,
                    ));
                    continue;
                }
                None => {
                    if skip_matching_files {
                        continue;
                    }
                    plan.push(SyncPlanItem::new(
                        cloud_file,
                        SyncDifference::Unverified,
                        SyncPlanAction::Overwrite,
                        "Size matches, but no SHA-256 baseline exists yet",
                        local_path,
                    ));
                    continue;
                }
                Some(true) => {}
            }
        }

        if skip_matching_files {
            continue;
        }

        plan.push(SyncPlanItem::new(
            cloud_file,
            SyncDifference::UpToDate,
            SyncPlanAction::Overwrite,
            if verify_sha256 {
                "Size and SHA-256 are valid"
            } else {
                "File size matches"
            },
            local_path,
        ));
    }

    if is_cancelled() {
        return Err(ModelError::Cancelled);
    }
    if let Some(callback) = progress.as_mut() {
        callback(SyncPlanProgress {
            processed: total,
            total,
            current_file: String::new(),
        });
    }

    if is_cancelled() {
        return Err(ModelError::Cancelled);
    }
    Ok(plan)
}

fn validate_missing_file_parent(path: &Path) -> Result<(), ModelError> {
    // Windows may report a missing child even when an ancestor is a file.
    for parent in path.ancestors().skip(1) {
        match std::fs::metadata(parent) {
            Ok(metadata) if metadata.is_dir() => return Ok(()),
            Ok(_) => return Err(blocked_target_parent(path)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotADirectory => {
                return Err(blocked_target_parent(path));
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn blocked_target_parent(path: &Path) -> ModelError {
    ModelError::InvalidInput(format!(
        "A local file blocks the parent directory for {}",
        path.display()
    ))
}

fn group_thousands(value: u64) -> String {
    let digits = value.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    grouped
}

fn group_thousands_signed(value: i64) -> String {
    if value < 0 {
        format!("-{}", group_thousands(value.unsigned_abs()))
    } else {
        group_thousands(value as u64)
    }
}
