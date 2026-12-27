//! Filesystem coordination for stores that replace a data file atomically.

use std::{fs::File, io, path::Path};

/// Serializes read-modify-write transactions across processes. Keep the lock
/// file in place so every opener coordinates through the same filesystem entry.
pub fn lock_for_write(path: &Path) -> io::Result<File> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    let mut lock_path = path.as_os_str().to_os_string();
    lock_path.push(".lock");
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)?;
    lock.lock()?;
    Ok(lock)
}
