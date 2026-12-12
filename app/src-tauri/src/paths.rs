use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone)]
pub(crate) struct AppPaths {
    pub(crate) data_directory: PathBuf,
    pub(crate) cache_directory: PathBuf,
    pub(crate) logs_directory: PathBuf,
    pub(crate) webview2_directory: PathBuf,
}

/// Resolves application storage using the executable-adjacent portable marker.
///
/// The fallback is expected to already be the application-specific data
/// directory (for example `%LOCALAPPDATA%/CloudFolderBrowser`).
pub fn resolve_data_directory(executable: &Path, fallback: &Path) -> PathBuf {
    let portable_marker_exists = executable.parent().is_some_and(|directory| {
        directory.join("portable").is_file() || directory.join("portable.txt").is_file()
    });

    if portable_marker_exists {
        executable.parent().map_or_else(
            || fallback.to_path_buf(),
            |directory| directory.join("data"),
        )
    } else {
        fallback.to_path_buf()
    }
}

pub(crate) fn resolve_runtime_paths() -> Result<AppPaths, String> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("Unable to determine the running executable: {error}"))?;
    let fallback = default_data_directory()?;
    let data_directory = resolve_data_directory(&executable, &fallback);
    let paths = AppPaths {
        cache_directory: data_directory.join("cache"),
        logs_directory: data_directory.join("logs"),
        webview2_directory: data_directory.join("webview2"),
        data_directory,
    };

    for directory in [
        &paths.data_directory,
        &paths.cache_directory,
        &paths.logs_directory,
        &paths.webview2_directory,
    ] {
        fs::create_dir_all(directory).map_err(|error| {
            format!(
                "Unable to create application data directory '{}': {error}",
                directory.display()
            )
        })?;
    }
    verify_writable(&paths.data_directory)?;
    Ok(paths)
}

fn default_data_directory() -> Result<PathBuf, String> {
    let base = std::env::var_os("LOCALAPPDATA")
        .filter(|value| !value.is_empty())
        .or_else(|| std::env::var_os("XDG_DATA_HOME"))
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .map(|home| home.join(".local").join("share"))
        })
        .ok_or_else(|| "Unable to determine the application data directory.".to_owned())?;
    Ok(base.join("CloudFolderBrowser"))
}

fn verify_writable(directory: &Path) -> Result<(), String> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    let probe_path = directory.join(format!(".write-test-{}-{nonce}", std::process::id()));
    let mut probe = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe_path)
        .map_err(|error| {
            format!(
                "Unable to write to application data directory '{}': {error}",
                directory.display()
            )
        })?;
    probe
        .write_all(b"portable-mode-write-test")
        .map_err(|error| {
            format!(
                "Unable to write to application data directory '{}': {error}",
                directory.display()
            )
        })?;
    drop(probe);
    fs::remove_file(probe_path).map_err(|error| {
        format!(
            "Unable to clean up the application data write test in '{}': {error}",
            directory.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use std::{
        error::Error,
        path::{Path, PathBuf},
        time::{SystemTime, UNIX_EPOCH},
    };

    use super::resolve_data_directory;

    fn temporary_directory(label: &str) -> Result<PathBuf, Box<dyn Error>> {
        let unique = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let directory = std::env::temp_dir().join(format!(
            "cfb-portable-paths-{label}-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory)?;
        Ok(directory)
    }

    fn executable(directory: &Path) -> Result<PathBuf, Box<dyn Error>> {
        let exe_dir = directory.join("application");
        std::fs::create_dir_all(&exe_dir)?;
        let executable = exe_dir.join("cloud-folder-browser.exe");
        std::fs::write(&executable, b"fixture")?;
        Ok(executable)
    }

    #[test]
    fn portable_marker_selects_data_next_to_executable() -> Result<(), Box<dyn Error>> {
        let root = temporary_directory("portable")?;
        let executable = executable(&root)?;
        let exe_dir = executable.parent().ok_or("executable parent missing")?;
        std::fs::write(exe_dir.join("portable"), b"")?;
        let fallback = root.join("user-data");

        assert_eq!(
            resolve_data_directory(&executable, &fallback),
            exe_dir.join("data")
        );

        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn portable_txt_marker_selects_data_next_to_executable() -> Result<(), Box<dyn Error>> {
        let root = temporary_directory("portable-txt")?;
        let executable = executable(&root)?;
        let exe_dir = executable.parent().ok_or("executable parent missing")?;
        std::fs::write(exe_dir.join("portable.txt"), b"")?;
        let fallback = root.join("user-data");

        assert_eq!(
            resolve_data_directory(&executable, &fallback),
            exe_dir.join("data")
        );

        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn missing_marker_keeps_the_legacy_data_directory() -> Result<(), Box<dyn Error>> {
        let root = temporary_directory("default")?;
        let executable = executable(&root)?;
        let fallback = root.join("user-data").join("CloudFolderBrowser");

        assert_eq!(resolve_data_directory(&executable, &fallback), fallback);

        std::fs::remove_dir_all(root)?;
        Ok(())
    }
}
