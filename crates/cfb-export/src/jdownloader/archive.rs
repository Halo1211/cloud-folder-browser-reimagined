//! Link-collector archive writer ported from
//! `CloudFolderBrowser/JDownloader/JDownloaderExport.cs`.
//!
//! Layout inside the ZIP mirrors JDownloader's "linkcollector" format: one
//! entry per package named `NNN` (three-digit, creation order) followed by one
//! entry per link named `NNN_MMM`. Entries are written into a temporary file
//! first and renamed into place, so a failure never leaves a partial archive
//! and never touches an earlier export.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Seek, Write};
use std::path::{Path, PathBuf};

use cfb_model::CloudFile;
use cfb_model::paths::get_safe_path_name;
use serde::Serialize;
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::model::{JdLink, JdPackage};
use crate::error::ExportError;

/// Sub-directory of the application directory that receives the archives.
pub const LINK_CONTAINERS_DIRECTORY: &str = "linkcontainers";

/// Writes a JDownloader link-collector archive for `files` and returns its
/// path (C# `JDownloaderExport.CreateArchive`).
///
/// The archive is created below
/// `<application_directory>/linkcontainers/<safe folder name>/`. Existing
/// data in that tree is never removed, and each call produces a new
/// `linkcollector<guid>.zip` archive.
///
/// `create_link` resolves the export link for one file; returning an error
/// aborts the export and removes the partially written archive.
///
/// # Errors
///
/// Propagates the `create_link` failure, filesystem errors and ZIP/JSON
/// failures as [`ExportError`].
pub fn create_archive<F>(
    files: &[CloudFile],
    folder_name: &str,
    application_directory: &Path,
    mut create_link: F,
) -> Result<PathBuf, ExportError>
where
    F: FnMut(&CloudFile) -> Result<JdLink, ExportError>,
{
    let destination = std::path::absolute(application_directory)?
        .join(LINK_CONTAINERS_DIRECTORY)
        .join(get_safe_path_name(folder_name));
    fs::create_dir_all(&destination)?;

    let archive_path = destination.join(format!("linkcollector{}.zip", Uuid::new_v4().simple()));
    let temporary_path = {
        let mut name = archive_path.clone().into_os_string();
        name.push(".tmp");
        PathBuf::from(name)
    };

    // C# `finally` block: the temporary file never survives a failure.
    let mut guard = TemporaryFile::new(temporary_path.clone());
    write_archive(&temporary_path, files, &mut create_link)?;
    fs::rename(&temporary_path, &archive_path)?;
    guard.disarm();
    Ok(archive_path)
}

/// Removes `path` on drop unless [`TemporaryFile::disarm`] was called.
struct TemporaryFile {
    path: PathBuf,
    armed: bool,
}

impl TemporaryFile {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TemporaryFile {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn write_archive<F>(
    path: &Path,
    files: &[CloudFile],
    create_link: &mut F,
) -> Result<(), ExportError>
where
    F: FnMut(&CloudFile) -> Result<JdLink, ExportError>,
{
    let file = File::options().write(true).create_new(true).open(path)?;
    let mut archive = ZipWriter::new(BufWriter::new(file));

    // Insertion order drives the three-digit package numbers, exactly like
    // the C# `Dictionary<string, JDPackage>` keyed by remote folder.
    let mut packages: HashMap<String, JdPackage> = HashMap::new();
    for cloud_file in files {
        let folder = directory_name(&cloud_file.path);
        if !packages.contains_key(&folder) {
            let mut package = JdPackage::new(folder.clone(), folder.clone());
            package.number_id = format!("{:03}", packages.len());
            package.download_folder = folder.clone();
            write_entry(&mut archive, &package.number_id, &package)?;
            packages.insert(folder.clone(), package);
        }

        let package = packages.get_mut(&folder).ok_or_else(|| {
            ExportError::InvalidData(format!("JDownloader package is missing for {folder}."))
        })?;
        let entry_name = format!("{}_{:03}", package.number_id, package.links_count);
        let link = create_link(cloud_file)?;
        write_entry(&mut archive, &entry_name, &link)?;
        package.links_count = package.links_count.saturating_add(1);
    }

    let mut writer = archive.finish()?;
    writer.flush()?;
    Ok(())
}

fn write_entry<W: Write + Seek>(
    archive: &mut ZipWriter<W>,
    name: &str,
    value: &impl Serialize,
) -> Result<(), ExportError> {
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    archive.start_file(name, options)?;
    let json = serde_json::to_vec(value)?;
    archive.write_all(&json)?;
    Ok(())
}

/// `Path.GetDirectoryName(file.Path)`: `"/a/b.bin"` maps to `"/a"`,
/// `"b.bin"` maps to an empty folder name.
fn directory_name(path: &str) -> String {
    let directory = Path::new(path)
        .parent()
        .map_or_else(String::new, |parent| parent.to_string_lossy().into_owned());
    #[cfg(windows)]
    {
        directory.replace('/', "\\")
    }
    #[cfg(not(windows))]
    {
        directory
    }
}
