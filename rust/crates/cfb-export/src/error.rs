//! Errors shared by the JDownloader and FogLink exporters.

/// Failure modes of the link exporters.
///
/// Mirrors the exceptions the C# exporters surface to the UI
/// (`InvalidDataException`, `ArgumentException`, `ArgumentException` for the
/// FogLink server address) while keeping I/O and serialization failures
/// typed.
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    /// The C# `InvalidDataException` / `ArgumentException` equivalent.
    #[error("{0}")]
    InvalidData(String),

    /// The FogLink server address is not an absolute HTTP(S) URL.
    #[error("FogLink server address must be an absolute HTTP or HTTPS URL: {0}")]
    InvalidAddress(String),

    /// Filesystem failure (creating the export folder, writing the archive).
    #[error(transparent)]
    Io(#[from] std::io::Error),

    /// ZIP container failure.
    #[error(transparent)]
    Zip(#[from] zip::result::ZipError),

    /// JSON failure while writing entries or parsing a FogLink response.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}
