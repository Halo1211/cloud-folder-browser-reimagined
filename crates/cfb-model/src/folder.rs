//! Folder tree models ported from `CloudFolderBrowser/Folder`
//! (`IFolder`, `Folder`, `CloudFolder`, `LocalFolder`, `CloudFile`).
//!
//! Differences from the C# originals:
//! - C# `DateTime` (with its `MinValue` sentinel) is represented by
//!   `chrono::DateTime<Utc>`; [`min_datetime`] provides the sentinel.
//! - Polymorphic `List<IFolder>` subfolder lists become concrete
//!   `Vec<CloudFolder>` / `Vec<LocalFolder>`; shared behaviour lives in
//!   the [`IFolder`] trait.
//! - Provider-owned payloads (MEGA nodes, credentials, sessions) are not
//!   modelled here; [`RemoteResource`] is the provider-neutral input the
//!   Yandex conversion constructors used.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Deserializer, Serialize};

use crate::error::ModelError;
use crate::sync::SyncPlanAction;

/// The C# `DateTime.MinValue` sentinel (0001-01-01T00:00:00Z).
#[must_use]
pub fn min_datetime() -> DateTime<Utc> {
    NaiveDate::from_ymd_opt(1, 1, 1)
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .map_or(DateTime::UNIX_EPOCH, |naive| {
            DateTime::from_naive_utc_and_offset(naive, Utc)
        })
}

pub(crate) fn parse_datetime_text(text: &str) -> Option<DateTime<Utc>> {
    if let Ok(parsed) = DateTime::parse_from_rfc3339(text.trim()) {
        return Some(parsed.with_timezone(&Utc));
    }
    for format in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
    ] {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(text.trim(), format) {
            // Json.NET writes naïve timestamps for Unspecified kinds and C#
            // converts them with ToUniversalTime(), i.e. as local time.
            use chrono::TimeZone as _;
            return Some(match chrono::Local.from_local_datetime(&naive) {
                chrono::LocalResult::Single(local) => local.with_timezone(&Utc),
                chrono::LocalResult::Ambiguous(first, _) => first.with_timezone(&Utc),
                chrono::LocalResult::None => DateTime::from_naive_utc_and_offset(naive, Utc),
            });
        }
    }
    None
}

pub(crate) fn deserialize_datetime<'de, D>(deserializer: D) -> Result<DateTime<Utc>, D::Error>
where
    D: Deserializer<'de>,
{
    let text = String::deserialize(deserializer)?;
    parse_datetime_text(&text)
        .ok_or_else(|| serde::de::Error::custom(format!("invalid date-time value: {text}")))
}

/// Applies the C# `Name` setter normalization: `(value ?? "").TrimEnd(' ', '.')`.
#[must_use]
pub fn normalize_folder_name(name: &str) -> String {
    name.trim_end_matches([' ', '.']).to_owned()
}

/// Deserializes a folder name through the C# `Name` setter trim, which
/// Newtonsoft invokes on load (a cached `"backup. "` loads as `"backup"`).
pub(crate) fn deserialize_folder_name<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let name = String::deserialize(deserializer)?;
    Ok(normalize_folder_name(&name))
}

/// Whether `metadata` describes a reparse point (C#
/// `FileAttributes.ReparsePoint`, checked by `LocalFolder`).
/// On Windows this is the `FILE_ATTRIBUTE_REPARSE_POINT` attribute bit,
/// which directory junctions and mount points carry even though
/// `file_type().is_symlink()` is false for them; elsewhere it is the
/// symlink flag of the link itself.
pub(crate) fn is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

/// Shared folder behaviour (C# `IFolder` + `Folder.CalculateFolderSize`).
pub trait IFolder {
    fn name(&self) -> &str;
    fn path(&self) -> &str;
    fn size(&self) -> i64;
    fn size_top_directory_only(&self) -> i64;
    fn files_number(&self) -> i64;
    fn files_number_top_directory_only(&self) -> i64;
    fn modified(&self) -> DateTime<Utc>;
    fn created(&self) -> DateTime<Utc>;
    fn calculate_folder_size(&mut self);
}

/// One cloud file (C# `CloudFile`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct CloudFile {
    pub name: String,

    #[serde(
        default = "crate::folder::min_datetime",
        deserialize_with = "crate::folder::deserialize_datetime"
    )]
    pub created: DateTime<Utc>,

    #[serde(
        default = "crate::folder::min_datetime",
        deserialize_with = "crate::folder::deserialize_datetime"
    )]
    pub modified: DateTime<Utc>,

    #[serde(default)]
    pub size: i64,

    #[serde(default = "crate::folder::default_true")]
    pub has_known_size: bool,

    #[serde(default)]
    pub public_url: Option<String>,

    #[serde(default)]
    pub encrypted_url: Option<String>,

    pub path: String,

    #[serde(default)]
    pub requires_link_resolver: bool,

    /// Download-time state (C# `[JsonIgnore]`).
    #[serde(skip)]
    pub planned_action: SyncPlanAction,

    #[serde(skip)]
    pub local_name_override: String,

    #[serde(skip)]
    pub local_save_path_override: String,

    #[serde(skip)]
    pub download_history_id: Option<String>,

    #[serde(skip)]
    pub download_priority: i32,
}

pub(crate) fn default_true() -> bool {
    true
}

impl CloudFile {
    /// Mirrors the C# `[JsonConstructor]` `(Name, Created, Modified, Size)`.
    pub fn new(
        name: impl Into<String>,
        created: DateTime<Utc>,
        modified: DateTime<Utc>,
        size: i64,
    ) -> Self {
        Self {
            name: name.into(),
            created,
            modified,
            size,
            has_known_size: true,
            public_url: None,
            encrypted_url: None,
            path: String::new(),
            requires_link_resolver: false,
            planned_action: SyncPlanAction::Download,
            local_name_override: String::new(),
            local_save_path_override: String::new(),
            download_history_id: None,
            download_priority: 0,
        }
    }

    /// Converts a provider resource (C# `CloudFile(Resource)`).
    #[must_use]
    pub fn from_remote_resource(resource: &RemoteResource) -> Self {
        Self {
            public_url: resource.public_url.clone(),
            path: resource.path.clone(),
            ..Self::new(
                resource.name.clone(),
                resource.created,
                resource.modified,
                resource.size,
            )
        }
    }
}

/// Provider-neutral resource metadata needed by the Yandex-style
/// conversion constructors. The `yandex-disk` crate owns Yandex JSON;
/// callers map its `Resource` into this shape.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteResource {
    pub public_key: String,
    pub name: String,
    pub created: DateTime<Utc>,
    pub modified: DateTime<Utc>,
    pub path: String,
    pub size: i64,
    pub public_url: Option<String>,
    pub is_dir: bool,
    pub embedded: Vec<RemoteResource>,
}

impl RemoteResource {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        public_key: impl Into<String>,
        name: impl Into<String>,
        created: DateTime<Utc>,
        modified: DateTime<Utc>,
        path: impl Into<String>,
        size: i64,
        public_url: Option<String>,
    ) -> Self {
        Self {
            public_key: public_key.into(),
            name: name.into(),
            created,
            modified,
            path: path.into(),
            size,
            public_url,
            is_dir: false,
            embedded: Vec::new(),
        }
    }
}

/// The item list of a Yandex-style public listing (C# `ResourceList`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteResourceList {
    pub public_key: String,
    pub name: String,
    pub path: String,
    pub created: DateTime<Utc>,
    pub modified: DateTime<Utc>,
    pub items: Vec<RemoteResource>,
}

/// A cloud folder tree node (C# `CloudFolder`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct CloudFolder {
    #[serde(
        default = "crate::folder::min_datetime",
        deserialize_with = "crate::folder::deserialize_datetime"
    )]
    pub created: DateTime<Utc>,

    #[serde(
        default = "crate::folder::min_datetime",
        deserialize_with = "crate::folder::deserialize_datetime"
    )]
    pub modified: DateTime<Utc>,

    #[serde(default)]
    pub size: i64,

    #[serde(default)]
    pub size_top_directory_only: i64,

    #[serde(default)]
    pub files_number: i64,

    #[serde(default, deserialize_with = "crate::folder::deserialize_folder_name")]
    pub name: String,
    pub path: String,

    #[serde(default)]
    pub subfolders: Vec<CloudFolder>,
    #[serde(default)]
    pub files: Vec<CloudFile>,

    #[serde(default)]
    pub public_key: Option<String>,

    #[serde(default)]
    pub public_decryption_key: Option<String>,

    #[serde(default)]
    pub encrypted_url: Option<String>,

    #[serde(default)]
    pub original_string: Option<String>,

    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_single_file_share: bool,
}

impl Default for CloudFolder {
    /// Mirrors the C# parameterless constructor: empty name, `Path = "/"`,
    /// `DateTime.MinValue` timestamps and zero size.
    fn default() -> Self {
        let mut folder = Self::new(String::new(), min_datetime(), min_datetime(), 0);
        folder.path = "/".to_owned();
        folder
    }
}

impl CloudFolder {
    /// Mirrors the C# `[JsonConstructor]` `(name, created, modified, size)`:
    /// name is trimmed, `SizeTopDirectoryOnly` starts equal to `Size` and
    /// `Path` starts empty.
    pub fn new(
        name: impl Into<String>,
        created: DateTime<Utc>,
        modified: DateTime<Utc>,
        size: i64,
    ) -> Self {
        Self {
            created,
            modified,
            size,
            size_top_directory_only: size,
            files_number: 0,
            name: normalize_folder_name(&name.into()),
            path: String::new(),
            subfolders: Vec::new(),
            files: Vec::new(),
            public_key: None,
            public_decryption_key: None,
            encrypted_url: None,
            original_string: None,
            is_single_file_share: false,
        }
    }

    /// Sets the name, applying the C# setter trim.
    pub fn set_name(&mut self, name: &str) {
        self.name = normalize_folder_name(name);
    }

    /// Appends a file and raises `modified` when the file is newer.
    /// Sizes are intentionally not adjusted (see `CalculateFolderSize`).
    pub fn add_file(&mut self, file: CloudFile) {
        if file.modified > self.modified {
            self.modified = file.modified;
        }
        self.files.push(file);
    }

    /// Appends a subfolder. Like the C# original, `modified` is not
    /// propagated here (that propagation inside `AddSubfolder` is
    /// commented out upstream and happens in `calculate_folder_size`).
    pub fn add_subfolder(&mut self, subfolder: CloudFolder) {
        self.subfolders.push(subfolder);
    }

    /// Converts a Yandex-style resource listing (C# `CloudFolder(ResourceList)`).
    #[must_use]
    pub fn from_remote_resource_list(list: &RemoteResourceList) -> Self {
        let mut folder = Self::new(list.name.clone(), list.created, list.modified, 0);
        folder.public_key = Some(list.public_key.clone());
        folder.path = list.path.clone();
        for item in &list.items {
            if item.is_dir {
                folder.subfolders.push(Self::from_remote_resource(item));
            } else {
                let file = CloudFile::from_remote_resource(item);
                folder.size = folder.size.saturating_add(file.size);
                folder.files.push(file);
            }
        }
        folder.size_top_directory_only = folder.size;
        folder
    }

    /// Converts a single resource with embedded children
    /// (C# `CloudFolder(Resource)`); an empty embedded list yields an
    /// empty folder whose top size stays at the constructor value.
    #[must_use]
    pub fn from_remote_resource(resource: &RemoteResource) -> Self {
        let mut folder = Self::new(
            resource.name.clone(),
            resource.created,
            resource.modified,
            0,
        );
        folder.public_key = Some(resource.public_key.clone());
        folder.path = resource.path.clone();
        if !resource.embedded.is_empty() {
            for item in &resource.embedded {
                if item.is_dir {
                    folder.subfolders.push(Self::from_remote_resource(item));
                } else {
                    let file = CloudFile::from_remote_resource(item);
                    folder.size = folder.size.saturating_add(file.size);
                    folder.files.push(file);
                }
            }
            folder.size_top_directory_only = folder.size;
        }
        folder
    }

    /// Appends a resource's embedded items (C# `CloudFolder.Copy(Resource)`),
    /// accumulating `size` and republishing it as the top-directory size.
    pub fn copy_remote(&mut self, resource: &RemoteResource) {
        for item in &resource.embedded {
            if item.is_dir {
                self.subfolders.push(Self::from_remote_resource(item));
            } else {
                let file = CloudFile::from_remote_resource(item);
                self.size = self.size.saturating_add(file.size);
                self.files.push(file);
            }
        }
        self.size_top_directory_only = self.size;
    }

    /// This folder's files followed by every descendant's files in
    /// pre-order (C# `GetFlatFilesList`).
    #[must_use]
    pub fn get_flat_files_list(&self) -> Vec<CloudFile> {
        self.iter_files().cloned().collect()
    }

    /// Borrows this folder's files followed by every descendant's files in pre-order.
    pub fn iter_files(&self) -> impl Iterator<Item = &CloudFile> {
        let mut pending = vec![self];
        std::iter::from_fn(move || {
            let folder = pending.pop()?;
            pending.extend(folder.subfolders.iter().rev());
            Some(folder.files.iter())
        })
        .flatten()
    }

    /// Serializes and atomically writes this folder into
    /// `cache_directory` under a hash of its source URL
    /// (C# `CloudFolder.SaveToJson`, which fixes the directory at
    /// `<cwd>/jsons`; pass that path to reproduce it).
    pub fn save_to_json(&self, cache_directory: &Path) -> Result<PathBuf, ModelError> {
        crate::saved_cache::save(self, cache_directory)
    }

    /// Loads a previously saved folder for `original_string` from
    /// `cache_directory` (C# `CloudFolder.LoadFromJson`): `None` when
    /// no cache file exists, an empty folder for a `null` document.
    pub fn load_from_json(
        cache_directory: &Path,
        original_string: &str,
    ) -> Result<Option<Self>, ModelError> {
        crate::saved_cache::load(cache_directory, original_string)
    }

    /// Direct file count (C# `FilesNumberTopDirectoryOnly` override).
    #[must_use]
    pub fn files_number_top_directory_only(&self) -> i64 {
        i64::try_from(self.files.len()).unwrap_or(i64::MAX)
    }

    /// Recomputes `size`/`files_number` from the top-directory values
    /// plus all descendants, and raises `modified` to the newest
    /// subfolder modification time. Idempotent.
    pub fn calculate_folder_size(&mut self) {
        self.size = self.size_top_directory_only;
        self.files_number = i64::try_from(self.files.len()).unwrap_or(i64::MAX);
        for subfolder in &mut self.subfolders {
            subfolder.calculate_folder_size();
            self.size = self.size.saturating_add(subfolder.size);
            self.files_number = self.files_number.saturating_add(subfolder.files_number);
            if subfolder.modified > self.modified {
                self.modified = subfolder.modified;
            }
        }
    }
}

impl IFolder for CloudFolder {
    fn name(&self) -> &str {
        &self.name
    }

    fn path(&self) -> &str {
        &self.path
    }

    fn size(&self) -> i64 {
        self.size
    }

    fn size_top_directory_only(&self) -> i64 {
        self.size_top_directory_only
    }

    fn files_number(&self) -> i64 {
        self.files_number
    }

    fn files_number_top_directory_only(&self) -> i64 {
        // C# override: getter-only, always the direct file count.
        i64::try_from(self.files.len()).unwrap_or(i64::MAX)
    }

    fn modified(&self) -> DateTime<Utc> {
        self.modified
    }

    fn created(&self) -> DateTime<Utc> {
        self.created
    }

    fn calculate_folder_size(&mut self) {
        CloudFolder::calculate_folder_size(self);
    }
}

/// Metadata for one locally scanned file (replaces C# `FileInfo`).
#[derive(Debug, Clone, PartialEq)]
pub struct LocalFile {
    pub name: String,
    pub full_path: PathBuf,
    pub size: i64,
    pub created: DateTime<Utc>,
    pub modified: DateTime<Utc>,
}

impl LocalFile {
    /// Reads metadata for `path`, returning `None` when it is not a
    /// readable regular file (e.g. the file was removed after
    /// enumeration, or the path is a directory — C# `FileInfo.Length`
    /// on a directory throws and the scan skips it).
    #[must_use]
    pub fn from_path(path: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(path).ok()?;
        if !metadata.is_file() {
            return None;
        }
        Some(Self::from_metadata(path, &metadata))
    }

    fn from_metadata(path: &Path, metadata: &std::fs::Metadata) -> Self {
        Self {
            name: path
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
            full_path: path.to_path_buf(),
            size: i64::try_from(metadata.len()).unwrap_or(i64::MAX),
            created: metadata
                .created()
                .map_or_else(|_| min_datetime(), DateTime::<Utc>::from),
            modified: metadata
                .modified()
                .map_or_else(|_| min_datetime(), DateTime::<Utc>::from),
        }
    }
}

/// A locally scanned folder tree (C# `LocalFolder`).
#[derive(Debug, Clone, PartialEq)]
pub struct LocalFolder {
    pub name: String,
    pub path: String,
    pub modified: DateTime<Utc>,
    pub created: DateTime<Utc>,
    pub size: i64,
    pub size_top_directory_only: i64,
    pub files_number: i64,
    pub subfolders: Vec<LocalFolder>,
    pub files: Vec<LocalFile>,
}

impl Default for LocalFolder {
    fn default() -> Self {
        Self {
            name: String::new(),
            path: String::new(),
            modified: min_datetime(),
            created: min_datetime(),
            size: 0,
            size_top_directory_only: 0,
            files_number: 0,
            subfolders: Vec::new(),
            files: Vec::new(),
        }
    }
}

impl LocalFolder {
    /// An empty folder (C# parameterless constructor).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Scans `root` recursively. Symbolic-link/junction directories are
    /// skipped (reparse points), unreadable directories and files are
    /// skipped silently, and directories already visited through their
    /// canonical path are not descended into again.
    #[must_use]
    pub fn scan(root: &Path) -> Self {
        let mut visited = HashSet::new();
        Self::scan_inner(root, &mut visited)
    }

    fn scan_inner(path: &Path, visited: &mut HashSet<PathBuf>) -> Self {
        let metadata = std::fs::metadata(path).ok();
        let mut folder = Self {
            name: path
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
            path: String::new(),
            modified: metadata
                .as_ref()
                .and_then(|meta| meta.modified().ok())
                .map_or_else(min_datetime, DateTime::<Utc>::from),
            created: metadata
                .as_ref()
                .and_then(|meta| meta.created().ok())
                .map_or_else(min_datetime, DateTime::<Utc>::from),
            ..Self::new()
        };
        folder.name = normalize_folder_name(&folder.name);
        // C# stores FullName + "\" (the platform's directory separator).
        let mut display = path.to_string_lossy().into_owned();
        if !display.ends_with(['\\', '/']) {
            display.push(std::path::MAIN_SEPARATOR);
        }
        folder.path = display;

        let canonical = std::fs::canonicalize(path)
            .unwrap_or_else(|_| std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()));
        if !visited.insert(canonical) {
            return folder;
        }

        let mut entries: Vec<PathBuf> = match std::fs::read_dir(path) {
            Ok(read_dir) => read_dir
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.path())
                .collect(),
            Err(_) => Vec::new(),
        };
        entries.sort();

        for entry in &entries {
            // C# skips every child with FileAttributes.ReparsePoint
            // (symlinks, Windows junctions and mount points alike).
            let is_plain_dir = std::fs::symlink_metadata(entry)
                .is_ok_and(|meta| meta.file_type().is_dir() && !is_reparse_point(&meta));
            if is_plain_dir {
                folder.subfolders.push(Self::scan_inner(entry, visited));
            }
        }
        for entry in &entries {
            // Files only: a link to a directory (symlink or junction)
            // is not a file. The C# only excludes reparse points when it
            // enumerates directories, so regular files that carry the
            // attribute (OneDrive placeholders, dedup files) are kept; a
            // symlink to a file counts its target length.
            let is_file_entry = std::fs::symlink_metadata(entry).is_ok_and(|meta| {
                if meta.file_type().is_symlink() {
                    std::fs::metadata(entry).is_ok_and(|target| target.is_file())
                } else {
                    meta.is_file()
                }
            });
            if is_file_entry {
                folder.try_add_scanned_file(entry);
            }
        }

        folder
    }

    /// Adds one scanned file, accumulating its length into the
    /// top-directory size. Returns `false` (and adds nothing) when the
    /// path is not a readable regular file (missing, or a directory).
    pub fn try_add_scanned_file(&mut self, path: &Path) -> bool {
        match LocalFile::from_path(path) {
            Some(file) => {
                self.size_top_directory_only =
                    self.size_top_directory_only.saturating_add(file.size);
                self.files.push(file);
                true
            }
            None => false,
        }
    }

    /// Every file path under this folder's path, recursively
    /// (C# `LocalFolder.GetFiles`); unreadable entries are skipped.
    #[must_use]
    pub fn get_files(&self) -> Vec<PathBuf> {
        fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
            let Ok(read_dir) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in read_dir.flatten() {
                let path = entry.path();
                let Ok(metadata) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                if is_reparse_point(&metadata) {
                    // Only ever yield files (C# GetFiles): a link to a
                    // file counts as a file, a link/junction to a
                    // directory is neither yielded nor descended into.
                    if std::fs::metadata(&path).is_ok_and(|target| target.is_file()) {
                        out.push(path);
                    }
                    continue;
                }
                if metadata.file_type().is_dir() {
                    collect(&path, out);
                } else if metadata.file_type().is_file() {
                    out.push(path);
                }
            }
        }
        let mut files = Vec::new();
        if !self.path.is_empty() {
            collect(Path::new(&self.path), &mut files);
        }
        files
    }

    /// Sets the name, applying the C# setter trim.
    pub fn set_name(&mut self, name: &str) {
        self.name = normalize_folder_name(name);
    }

    /// Direct file count (C# `FilesNumberTopDirectoryOnly` override).
    #[must_use]
    pub fn files_number_top_directory_only(&self) -> i64 {
        i64::try_from(self.files.len()).unwrap_or(i64::MAX)
    }

    /// Recomputes totals from descendants; see
    /// `CloudFolder::calculate_folder_size`.
    pub fn calculate_folder_size(&mut self) {
        self.size = self.size_top_directory_only;
        self.files_number = i64::try_from(self.files.len()).unwrap_or(i64::MAX);
        for subfolder in &mut self.subfolders {
            subfolder.calculate_folder_size();
            self.size = self.size.saturating_add(subfolder.size);
            self.files_number = self.files_number.saturating_add(subfolder.files_number);
            if subfolder.modified > self.modified {
                self.modified = subfolder.modified;
            }
        }
    }
}

impl IFolder for LocalFolder {
    fn name(&self) -> &str {
        &self.name
    }

    fn path(&self) -> &str {
        &self.path
    }

    fn size(&self) -> i64 {
        self.size
    }

    fn size_top_directory_only(&self) -> i64 {
        self.size_top_directory_only
    }

    fn files_number(&self) -> i64 {
        self.files_number
    }

    fn files_number_top_directory_only(&self) -> i64 {
        i64::try_from(self.files.len()).unwrap_or(i64::MAX)
    }

    fn modified(&self) -> DateTime<Utc> {
        self.modified
    }

    fn created(&self) -> DateTime<Utc> {
        self.created
    }

    fn calculate_folder_size(&mut self) {
        LocalFolder::calculate_folder_size(self);
    }
}
