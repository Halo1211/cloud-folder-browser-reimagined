use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    process::Stdio,
};

use thiserror::Error;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use crate::DownloadConfig;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostProcessingResult {
    pub processed: bool,
    pub message: String,
}

#[derive(Debug, Error)]
pub enum PostProcessingError {
    #[error("post-processing file operation failed: {0}")]
    Io(#[from] io::Error),
    #[error("archive is invalid or contains an unsafe path")]
    UnsafeArchive,
    #[error("archive extraction failed: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("archive requires a password; configure an archive password to extract it")]
    PasswordRequired,
    #[error("external tool failed: {0}")]
    Tool(String),
    #[error("post-processing was cancelled")]
    Cancelled,
}

pub async fn process_download(
    downloaded_path: &Path,
    config: &DownloadConfig,
    cancellation: &CancellationToken,
) -> Result<PostProcessingResult, PostProcessingError> {
    if !config.archive_post_processing_enabled {
        return Ok(PostProcessingResult {
            processed: false,
            message: String::new(),
        });
    }
    if cancellation.is_cancelled() {
        return Err(PostProcessingError::Cancelled);
    }

    let mut repaired = false;
    let par2_tool = config.par2_tool.clone().or_else(|| find_in_path("par2"));
    if config.par2_repair_enabled
        && let Some(par2) = find_par2(downloaded_path)?
    {
        // An existing PAR2 set with repair enabled but no tool must fail
        // loudly, not extract un-repaired data silently.
        let tool = par2_tool.as_deref().ok_or_else(|| {
            PostProcessingError::Tool("PAR2 executable is not configured or was not found".into())
        })?;
        run_tool(
            tool,
            &["r".to_owned(), par2.to_string_lossy().into_owned()],
            par2.parent(),
            cancellation,
            None,
        )
        .await?;
        repaired = true;
    }

    let extension = downloaded_path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(extension.as_str(), "zip" | "7z" | "rar") {
        return Ok(PostProcessingResult {
            processed: repaired,
            message: if repaired {
                "PAR2 recovery completed".to_owned()
            } else {
                String::new()
            },
        });
    }

    if extension != "zip" && config.archive_tool.is_none() {
        let skipped = "Archive extraction skipped: configure an archive tool for RAR/7z files.";
        return Ok(PostProcessingResult {
            processed: repaired,
            message: if repaired {
                format!("PAR2 recovery completed. {skipped}")
            } else {
                skipped.to_owned()
            },
        });
    }

    let destination = std::path::absolute(extraction_directory(downloaded_path))?;
    if let Some(tool) = config.archive_tool.as_deref() {
        let (staging, incoming) = stage_archive(&destination)?;
        let input = std::fs::canonicalize(downloaded_path)?;
        let output = format!("-o{}", incoming.to_string_lossy());
        let mut arguments = vec![
            "x".to_owned(),
            input.to_string_lossy().into_owned(),
            "-y".to_owned(),
            output,
        ];
        if config.archive_password.is_some() {
            arguments.push("-p".to_owned());
        }
        run_tool(
            tool,
            &arguments,
            downloaded_path.parent(),
            cancellation,
            config.archive_password.as_deref(),
        )
        .await?;
        let target = destination.clone();
        let cancellation = cancellation.clone();
        tokio::task::spawn_blocking(move || {
            publish_archive(staging, incoming, &target, &cancellation)
        })
        .await
        .map_err(|error| PostProcessingError::Tool(error.to_string()))??;
        return Ok(PostProcessingResult {
            processed: true,
            message: format!("Archive extracted to {}", destination.display()),
        });
    }
    let archive_path = downloaded_path.to_path_buf();
    let extraction_path = destination.clone();
    let password = config.archive_password.clone();
    let cancellation = cancellation.clone();
    tokio::task::spawn_blocking(move || {
        extract_zip_safely(
            &archive_path,
            &extraction_path,
            password.as_deref(),
            &cancellation,
        )
    })
    .await
    .map_err(|error| PostProcessingError::Tool(error.to_string()))??;
    Ok(PostProcessingResult {
        processed: true,
        message: format!("Archive extracted to {}", destination.display()),
    })
}

pub fn find_par2(downloaded_path: &Path) -> Result<Option<PathBuf>, io::Error> {
    if downloaded_path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("par2"))
    {
        return Ok(Some(downloaded_path.to_path_buf()));
    }
    let Some(directory) = downloaded_path.parent() else {
        return Ok(None);
    };
    let file_name = downloaded_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let base_name = downloaded_path
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let mut candidates = Vec::new();
    for item in std::fs::read_dir(directory)? {
        let path = item?.path();
        let Some(extension) = path.extension() else {
            continue;
        };
        if extension.eq_ignore_ascii_case("par2") {
            candidates.push(path);
        }
    }
    candidates.sort();
    Ok(candidates.into_iter().find(|candidate| {
        candidate
            .file_stem()
            .and_then(|name| name.to_str())
            .is_some_and(|stem| {
                par2_name_matches(stem, base_name) || par2_name_matches(stem, file_name)
            })
    }))
}

fn par2_name_matches(candidate: &str, name: &str) -> bool {
    if candidate.eq_ignore_ascii_case(name) {
        return true;
    }
    let Some(range) = candidate
        .get(name.len()..)
        .filter(|_| {
            candidate
                .get(..name.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(name))
        })
        .and_then(|suffix| suffix.strip_prefix(".vol"))
    else {
        return false;
    };
    let Some((start, count)) = range.split_once('+') else {
        return false;
    };
    !start.is_empty()
        && !count.is_empty()
        && start.bytes().all(|byte| byte.is_ascii_digit())
        && count.bytes().all(|byte| byte.is_ascii_digit())
}

fn find_in_path(tool_name: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|directory| {
        let candidate = directory.join(tool_name);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
        #[cfg(windows)]
        for extension in ["exe", "cmd", "bat"] {
            let candidate = directory.join(format!("{tool_name}.{extension}"));
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
        None
    })
}

async fn run_tool(
    tool: &str,
    arguments: &[String],
    working_directory: Option<&Path>,
    cancellation: &CancellationToken,
    password: Option<&str>,
) -> Result<(), PostProcessingError> {
    if cancellation.is_cancelled() {
        return Err(PostProcessingError::Cancelled);
    }
    let mut command = Command::new(tool);
    command
        .args(arguments)
        .current_dir(working_directory.unwrap_or_else(|| Path::new(".")))
        .stdin(if password.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = command.spawn()?;
    if let Some(password) = password
        && let Some(mut stdin) = child.stdin.take()
    {
        // A large password can fill the pipe while the child is not reading;
        // cancellation must still be able to kill it.
        let write = async {
            stdin.write_all(password.as_bytes()).await?;
            stdin.write_all(b"\n").await?;
            Ok::<(), std::io::Error>(())
        };
        tokio::select! {
            _ = cancellation.cancelled() => {
                let _ = child.kill().await;
                return Err(PostProcessingError::Cancelled);
            }
            result = write => result?,
        }
    }
    let status = tokio::select! {
        _ = cancellation.cancelled() => {
            let _ = child.kill().await;
            return Err(PostProcessingError::Cancelled);
        }
        status = child.wait() => status?,
    };
    if status.success() {
        Ok(())
    } else {
        Err(PostProcessingError::Tool(format!(
            "{tool} exited with status {status}"
        )))
    }
}

fn extraction_directory(downloaded_path: &Path) -> PathBuf {
    let stem = downloaded_path
        .file_stem()
        .map_or_else(|| "archive".into(), |value| value.to_os_string());
    downloaded_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(stem)
}

fn extract_zip_safely(
    archive_path: &Path,
    destination: &Path,
    password: Option<&str>,
    cancellation: &CancellationToken,
) -> Result<(), PostProcessingError> {
    let destination = std::path::absolute(destination)?;
    let (staging, root) = stage_archive(&destination)?;
    let archive_file = File::open(archive_path)?;
    let mut archive = zip::ZipArchive::new(archive_file)?;
    for index in 0..archive.len() {
        if cancellation.is_cancelled() {
            return Err(PostProcessingError::Cancelled);
        }
        let entry_result = if let Some(password) = password {
            archive.by_index_decrypt(index, password.as_bytes())
        } else {
            archive.by_index(index)
        };
        let mut entry = match entry_result {
            Ok(entry) => entry,
            Err(zip::result::ZipError::UnsupportedArchive(
                zip::result::ZipError::PASSWORD_REQUIRED,
            )) => {
                return Err(PostProcessingError::PasswordRequired);
            }
            Err(error) => return Err(error.into()),
        };
        if entry.name()?.split(['/', '\\']).any(|component| {
            component == "."
                || component == ".."
                || (!component.is_empty()
                    && cfb_model::paths::get_safe_path_name(component) != component)
        }) {
            return Err(PostProcessingError::UnsafeArchive);
        }
        let enclosed = entry
            .enclosed_name()
            .ok_or(PostProcessingError::UnsafeArchive)?;
        if enclosed.components().any(|component| {
            matches!(
                component,
                Component::CurDir
                    | Component::ParentDir
                    | Component::RootDir
                    | Component::Prefix(_)
            )
        }) || entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            return Err(PostProcessingError::UnsafeArchive);
        }
        let target = root.join(enclosed);
        if !target.starts_with(&root) {
            return Err(PostProcessingError::UnsafeArchive);
        }
        if entry.is_dir() {
            create_directories_safely(&root, &target)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            create_directories_safely(&root, parent)?;
        }
        reject_reparse_points(&root, &target)?;
        let mut output = File::options().write(true).create_new(true).open(&target)?;
        copy_entry_cancellable(&mut entry, &mut output, cancellation)?;
        output.flush()?;
    }
    publish_archive(staging, root, &destination, cancellation)
}

fn stage_archive(destination: &Path) -> Result<(tempfile::TempDir, PathBuf), PostProcessingError> {
    let parent = destination
        .parent()
        .ok_or(PostProcessingError::UnsafeArchive)?;
    let staging = tempfile::Builder::new()
        .prefix(".cfb-extract-")
        .tempdir_in(parent)?;
    let incoming = staging.path().join("incoming");
    std::fs::create_dir(&incoming)?;
    Ok((staging, incoming))
}

struct ArchiveReplacement {
    target: PathBuf,
    backup: Option<PathBuf>,
    installed: bool,
}

fn publish_archive(
    staging: tempfile::TempDir,
    incoming: PathBuf,
    destination: &Path,
    cancellation: &CancellationToken,
) -> Result<(), PostProcessingError> {
    let _writer = cfb_model::persistence::lock_for_write(destination)?;
    if cancellation.is_cancelled() {
        return Err(PostProcessingError::Cancelled);
    }
    let new_destination = match std::fs::symlink_metadata(destination) {
        Ok(_) => false,
        Err(error) if error.kind() == io::ErrorKind::NotFound => true,
        Err(error) => return Err(error.into()),
    };
    let destination = prepare_extraction_directory(destination)?;
    let mut directories = Vec::new();
    let mut replacements = Vec::new();
    let result = (|| {
        let mut pending = vec![incoming.clone()];
        while let Some(source_parent) = pending.pop() {
            for entry in std::fs::read_dir(source_parent)? {
                if cancellation.is_cancelled() {
                    return Err(PostProcessingError::Cancelled);
                }
                let entry = entry?;
                let source = entry.path();
                let metadata = std::fs::symlink_metadata(&source)?;
                let name = entry.file_name();
                if is_reparse_point(&metadata)
                    || cfb_model::paths::get_safe_path_name(&name.to_string_lossy())
                        != name.to_string_lossy()
                {
                    return Err(PostProcessingError::UnsafeArchive);
                }
                let target = destination.join(
                    source
                        .strip_prefix(&incoming)
                        .map_err(|_| PostProcessingError::UnsafeArchive)?,
                );
                reject_reparse_points(&destination, &target)?;
                let exists = match std::fs::symlink_metadata(&target) {
                    Ok(existing)
                        if (metadata.is_dir() && existing.is_dir())
                            || (metadata.is_file() && existing.is_file()) =>
                    {
                        true
                    }
                    Ok(_) => return Err(PostProcessingError::UnsafeArchive),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => false,
                    Err(error) => return Err(error.into()),
                };
                if metadata.is_dir() {
                    if !exists {
                        std::fs::create_dir(&target)?;
                        directories.push(target);
                    }
                    pending.push(source);
                } else if metadata.is_file() {
                    let backup = if exists {
                        let backup = staging
                            .path()
                            .join(format!("previous-{}", replacements.len()));
                        std::fs::rename(&target, &backup)?;
                        Some(backup)
                    } else {
                        None
                    };
                    replacements.push(ArchiveReplacement {
                        target: target.clone(),
                        backup,
                        installed: false,
                    });
                    std::fs::rename(&source, &target)?;
                    if let Some(installed) = replacements.last_mut() {
                        installed.installed = true;
                    }
                } else {
                    return Err(PostProcessingError::UnsafeArchive);
                }
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        let mut rollback_error = None;
        for replacement in replacements.into_iter().rev() {
            let recovery = if let Some(backup) = replacement.backup {
                std::fs::rename(backup, replacement.target)
            } else if replacement.installed {
                std::fs::remove_file(replacement.target)
            } else {
                Ok(())
            };
            if let Err(error) = recovery {
                rollback_error = Some(error);
            }
        }
        for directory in directories.into_iter().rev() {
            if let Err(error) = std::fs::remove_dir(directory) {
                rollback_error = Some(error);
            }
        }
        if new_destination && let Err(error) = std::fs::remove_dir(&destination) {
            rollback_error = Some(error);
        }
        if let Some(rollback_error) = rollback_error {
            let recovery = staging.keep();
            return Err(io::Error::other(format!(
                "{error}; extraction rollback failed ({rollback_error}); recovery directory: {}",
                recovery.display()
            ))
            .into());
        }
        return Err(error);
    }
    Ok(())
}

fn copy_entry_cancellable(
    reader: &mut impl Read,
    writer: &mut impl Write,
    cancellation: &CancellationToken,
) -> Result<(), PostProcessingError> {
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        if cancellation.is_cancelled() {
            return Err(PostProcessingError::Cancelled);
        }
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            return Ok(());
        }
        writer.write_all(&buffer[..count])?;
    }
}

fn prepare_extraction_directory(destination: &Path) -> Result<PathBuf, PostProcessingError> {
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::symlink_metadata(destination) {
        Ok(metadata) if is_reparse_point(&metadata) || !metadata.is_dir() => {
            return Err(PostProcessingError::UnsafeArchive);
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            std::fs::create_dir(destination)?;
        }
        Err(error) => return Err(error.into()),
    }
    Ok(std::fs::canonicalize(destination)?)
}

fn create_directories_safely(root: &Path, target: &Path) -> Result<(), PostProcessingError> {
    let relative = target
        .strip_prefix(root)
        .map_err(|_| PostProcessingError::UnsafeArchive)?;
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err(PostProcessingError::UnsafeArchive);
        };
        current.push(name);
        match std::fs::symlink_metadata(&current) {
            Ok(metadata) if is_reparse_point(&metadata) => {
                return Err(PostProcessingError::UnsafeArchive);
            }
            Ok(metadata) if !metadata.is_dir() => {
                return Err(PostProcessingError::UnsafeArchive);
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                std::fs::create_dir(&current)?;
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn reject_reparse_points(root: &Path, target: &Path) -> Result<(), PostProcessingError> {
    let mut current = Some(target);
    while let Some(path) = current {
        if let Ok(metadata) = std::fs::symlink_metadata(path)
            && is_reparse_point(&metadata)
        {
            return Err(PostProcessingError::UnsafeArchive);
        }
        if path == root {
            return Ok(());
        }
        current = path.parent();
    }
    Err(PostProcessingError::UnsafeArchive)
}

fn is_reparse_point(metadata: &std::fs::Metadata) -> bool {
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

#[cfg(test)]
mod tests {
    use std::{fs::File, io::Write as _};

    use super::{
        PostProcessingError, extract_zip_safely, find_in_path, find_par2, par2_name_matches,
        prepare_extraction_directory, process_download,
    };
    use crate::DownloadConfig;
    use tokio_util::sync::CancellationToken;
    use zip::{AesMode, ZipWriter, unstable::write::FileOptionsExt, write::SimpleFileOptions};

    #[tokio::test]
    async fn cancelled_tool_does_not_hang_writing_a_large_password() {
        #[cfg(not(windows))]
        return;
        #[cfg(windows)]
        {
            use super::run_tool;
            let cancellation = CancellationToken::new();
            let token = cancellation.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                token.cancel();
            });
            let password = "x".repeat(1024 * 1024);
            let result = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                run_tool(
                    "cmd",
                    &["/C".to_owned(), "ping -n 30 127.0.0.1 > NUL".to_owned()],
                    None,
                    &cancellation,
                    Some(&password),
                ),
            )
            .await
            .unwrap_or_else(|_| panic!("cancellation should stop the stdin write"));
            assert!(matches!(result, Err(PostProcessingError::Cancelled)));
        }
    }

    #[tokio::test]
    async fn par2_repair_without_a_tool_fails_instead_of_skipping() {
        if find_in_path("par2").is_some() {
            return;
        }
        let directory = tempfile::tempdir()
            .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
        let payload = directory.path().join("payload.bin");
        std::fs::write(&payload, b"data")
            .unwrap_or_else(|error| panic!("payload should be written: {error}"));
        std::fs::write(directory.path().join("payload.vol00+01.par2"), b"par2")
            .unwrap_or_else(|error| panic!("par2 fixture should be written: {error}"));
        let config = DownloadConfig {
            archive_post_processing_enabled: true,
            par2_repair_enabled: true,
            ..DownloadConfig::default()
        };

        let result = process_download(&payload, &config, &CancellationToken::new()).await;

        assert!(
            matches!(result, Err(PostProcessingError::Tool(_))),
            "{result:?}"
        );
    }

    #[tokio::test]
    async fn disabled_post_processing_does_not_repair_or_extract() {
        let directory = tempfile::tempdir()
            .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
        let archive = directory.path().join("disabled.zip");
        std::fs::write(&archive, b"not a zip archive")
            .unwrap_or_else(|error| panic!("archive fixture should be written: {error}"));

        let result = process_download(
            &archive,
            &DownloadConfig::default(),
            &CancellationToken::new(),
        )
        .await;

        assert!(result.is_ok());
        assert!(!result.is_ok_and(|value| value.processed));
        assert!(!directory.path().join("disabled").exists());
    }

    #[test]
    fn par2_matching_accepts_primary_and_volume_files_only() {
        assert!(par2_name_matches("archive", "archive"));
        assert!(par2_name_matches("archive.vol00+01", "archive"));
        assert!(!par2_name_matches("archive.volx+1", "archive"));
        assert!(!par2_name_matches("archive-extra.vol00+01", "archive"));
    }

    #[test]
    fn par2_discovery_matches_download_basename() {
        let directory = tempfile::tempdir()
            .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
        let par2 = directory.path().join("payload.vol00+01.par2");
        assert!(std::fs::write(&par2, []).is_ok());
        let result = find_par2(&directory.path().join("payload.bin"));
        assert!(result.is_ok_and(|found| found == Some(par2)));
    }

    #[test]
    fn zip_extraction_rejects_windows_unsafe_components() {
        let directory = tempfile::tempdir()
            .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
        let archive_path = directory.path().join("unsafe.zip");
        let mut writer = ZipWriter::new(
            File::create(&archive_path)
                .unwrap_or_else(|error| panic!("archive should be created: {error}")),
        );
        writer
            .start_file("folder/NUL.txt", SimpleFileOptions::default())
            .unwrap_or_else(|error| panic!("entry should be created: {error}"));
        writer
            .write_all(b"unsafe")
            .unwrap_or_else(|error| panic!("entry should be written: {error}"));
        writer
            .finish()
            .unwrap_or_else(|error| panic!("archive should be finalized: {error}"));
        let destination = prepare_extraction_directory(&directory.path().join("out"))
            .unwrap_or_else(|error| panic!("destination should be prepared: {error}"));

        let result =
            extract_zip_safely(&archive_path, &destination, None, &CancellationToken::new());

        assert!(matches!(result, Err(PostProcessingError::UnsafeArchive)));
    }

    #[test]
    fn zip_extraction_honors_cancellation() {
        let directory = tempfile::tempdir()
            .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
        let archive_path = directory.path().join("cancel.zip");
        let mut writer = ZipWriter::new(
            File::create(&archive_path)
                .unwrap_or_else(|error| panic!("archive should be created: {error}")),
        );
        writer
            .start_file("large.bin", SimpleFileOptions::default())
            .unwrap_or_else(|error| panic!("entry should be created: {error}"));
        writer
            .write_all(&vec![1_u8; 1024])
            .unwrap_or_else(|error| panic!("entry should be written: {error}"));
        writer
            .finish()
            .unwrap_or_else(|error| panic!("archive should be finalized: {error}"));
        let destination = prepare_extraction_directory(&directory.path().join("out"))
            .unwrap_or_else(|error| panic!("destination should be prepared: {error}"));
        let cancellation = CancellationToken::new();
        cancellation.cancel();

        let result = extract_zip_safely(&archive_path, &destination, None, &cancellation);

        assert!(matches!(result, Err(PostProcessingError::Cancelled)));
        assert!(!destination.join("large.bin").exists());
    }

    #[test]
    fn zip_extraction_supports_aes_and_zipcrypto_passwords() {
        const PASSWORD: &str = "test-password";
        for (file_name, options) in [
            (
                "aes.zip",
                Some(SimpleFileOptions::default().with_aes_encryption(AesMode::Aes256, PASSWORD)),
            ),
            (
                "zipcrypto.zip",
                SimpleFileOptions::default()
                    .with_deprecated_encryption(PASSWORD.as_bytes())
                    .ok(),
            ),
        ] {
            let directory = tempfile::tempdir()
                .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
            let archive_path = directory.path().join(file_name);
            let mut writer = ZipWriter::new(
                File::create(&archive_path)
                    .unwrap_or_else(|error| panic!("archive should be created: {error}")),
            );
            writer
                .start_file(
                    "secret.txt",
                    options.unwrap_or_else(|| panic!("encryption options should be valid")),
                )
                .unwrap_or_else(|error| panic!("encrypted entry should be created: {error}"));
            writer
                .write_all(b"password protected")
                .unwrap_or_else(|error| panic!("entry should be written: {error}"));
            writer
                .finish()
                .unwrap_or_else(|error| panic!("archive should be finalized: {error}"));
            let destination = prepare_extraction_directory(&directory.path().join("out"))
                .unwrap_or_else(|error| panic!("destination should be prepared: {error}"));

            let result = extract_zip_safely(
                &archive_path,
                &destination,
                Some(PASSWORD),
                &CancellationToken::new(),
            );

            assert!(result.is_ok(), "{result:?}");
            assert_eq!(
                std::fs::read(destination.join("secret.txt"))
                    .unwrap_or_else(|error| panic!("extracted file should be readable: {error}")),
                b"password protected"
            );
        }
    }

    #[test]
    fn password_protected_zip_requires_a_configured_password() {
        let directory = tempfile::tempdir()
            .unwrap_or_else(|error| panic!("temporary directory should be created: {error}"));
        let archive_path = directory.path().join("encrypted.zip");
        let mut writer = ZipWriter::new(
            File::create(&archive_path)
                .unwrap_or_else(|error| panic!("archive should be created: {error}")),
        );
        writer
            .start_file(
                "secret.txt",
                SimpleFileOptions::default().with_aes_encryption(AesMode::Aes256, "secret"),
            )
            .unwrap_or_else(|error| panic!("encrypted entry should be created: {error}"));
        writer
            .write_all(b"private")
            .unwrap_or_else(|error| panic!("entry should be written: {error}"));
        writer
            .finish()
            .unwrap_or_else(|error| panic!("archive should be finalized: {error}"));
        let destination = prepare_extraction_directory(&directory.path().join("out"))
            .unwrap_or_else(|error| panic!("destination should be prepared: {error}"));

        let result =
            extract_zip_safely(&archive_path, &destination, None, &CancellationToken::new());

        assert!(matches!(result, Err(PostProcessingError::PasswordRequired)));
    }

    #[tokio::test]
    async fn an_invalid_archive_does_not_create_its_output_directory()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let archive = root.path().join("invalid.zip");
        std::fs::write(&archive, b"ordinary text")?;
        let config = DownloadConfig {
            archive_post_processing_enabled: true,
            ..DownloadConfig::default()
        };
        assert!(
            process_download(&archive, &config, &CancellationToken::new())
                .await
                .is_err()
        );
        assert!(!root.path().join("invalid").exists());
        Ok(())
    }

    #[tokio::test]
    async fn real_7zip_tool_replaces_outputs_after_success()
    -> Result<(), Box<dyn std::error::Error>> {
        let Some(tool) = std::env::var("CFB_TEST_7ZIP")
            .ok()
            .or_else(|| find_in_path("7z"))
        else {
            return Ok(());
        };
        check_external_archive("sample.7z", &tool, &tool).await
    }

    #[tokio::test]
    async fn real_rar_archive_can_be_extracted_by_7zip() -> Result<(), Box<dyn std::error::Error>> {
        let Some(tool) = std::env::var("CFB_TEST_7ZIP")
            .ok()
            .or_else(|| find_in_path("7z"))
        else {
            return Ok(());
        };
        let Some(rar) = std::env::var("CFB_TEST_RAR")
            .ok()
            .or_else(|| find_in_path("rar"))
        else {
            return Ok(());
        };
        check_external_archive("sample.rar", &rar, &tool).await
    }

    async fn check_external_archive(
        archive_name: &str,
        creator: &str,
        extractor: &str,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        std::fs::write(root.path().join("entry.txt"), "new contents")?;
        let archive = root.path().join(archive_name);
        let result = std::process::Command::new(creator)
            .current_dir(root.path())
            .args(["a", archive_name, "entry.txt"])
            .output()?;
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let destination = prepare_extraction_directory(&root.path().join("sample"))?;
        std::fs::write(destination.join("entry.txt"), "previous contents")?;
        let config = DownloadConfig {
            archive_post_processing_enabled: true,
            archive_tool: Some(extractor.to_owned()),
            ..DownloadConfig::default()
        };
        assert!(
            process_download(&archive, &config, &CancellationToken::new())
                .await?
                .processed
        );
        assert_eq!(
            std::fs::read_to_string(destination.join("entry.txt"))?,
            "new contents"
        );
        assert!(archive.is_file());
        Ok(())
    }

    #[tokio::test]
    async fn failure_in_the_second_zip_entry_keeps_all_previous_files()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let archive_path = root.path().join("damaged.zip");
        let mut writer = ZipWriter::new(File::create(&archive_path)?);
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        writer.start_file("first.txt", options)?;
        writer.write_all(b"replacement for first")?;
        writer.start_file("second.txt", options)?;
        let second = b"unique replacement for second";
        writer.write_all(second)?;
        writer.finish()?;
        let mut data = std::fs::read(&archive_path)?;
        let offset = data
            .windows(second.len())
            .position(|bytes| bytes == second)
            .ok_or("entry data missing")?;
        data[offset] = b'X';
        std::fs::write(&archive_path, data)?;
        let destination = prepare_extraction_directory(&root.path().join("out"))?;
        std::fs::write(destination.join("first.txt"), "original first")?;
        std::fs::write(destination.join("second.txt"), "original second")?;

        assert!(
            extract_zip_safely(&archive_path, &destination, None, &CancellationToken::new())
                .is_err()
        );
        assert_eq!(
            std::fs::read_to_string(destination.join("first.txt"))?,
            "original first"
        );
        assert_eq!(
            std::fs::read_to_string(destination.join("second.txt"))?,
            "original second"
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_damaged_zip_entry_preserves_an_existing_extracted_file()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let archive_path = root.path().join("damaged.zip");
        let mut writer = ZipWriter::new(File::create(&archive_path)?);
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        writer.start_file("entry.txt", options)?;
        let contents = b"new file contents to validate";
        writer.write_all(contents)?;
        writer.finish()?;
        let mut damaged = std::fs::read(&archive_path)?;
        let byte = damaged
            .windows(contents.len())
            .position(|window| window == contents)
            .ok_or("stored ZIP entry should contain the original text")?;
        damaged[byte] = b'X';
        std::fs::write(&archive_path, damaged)?;
        let destination = prepare_extraction_directory(&root.path().join("out"))?;
        let existing = destination.join("entry.txt");
        std::fs::write(&existing, b"previous file")?;

        let result =
            extract_zip_safely(&archive_path, &destination, None, &CancellationToken::new());
        assert!(result.is_err());
        assert_eq!(std::fs::read(&existing)?, b"previous file");
        assert_eq!(std::fs::read_dir(&destination)?.count(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn skipping_unsupported_archive_does_not_create_an_extraction_directory()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("archive.rar");
        let config = DownloadConfig {
            archive_post_processing_enabled: true,
            ..DownloadConfig::default()
        };
        let result = process_download(&path, &config, &CancellationToken::new()).await?;
        assert!(!result.processed);
        assert!(!root.path().join("archive").exists());
        Ok(())
    }

    #[tokio::test]
    async fn cancelled_post_processing_does_not_create_an_extraction_directory()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("archive.zip");
        let config = DownloadConfig {
            archive_post_processing_enabled: true,
            ..DownloadConfig::default()
        };
        let cancellation = CancellationToken::new();
        cancellation.cancel();
        let result = process_download(&path, &config, &cancellation).await;
        assert!(matches!(result, Err(PostProcessingError::Cancelled)));
        assert!(!root.path().join("archive").exists());
        Ok(())
    }
}
