use thiserror::Error;

/// Errors returned by the `cfb-model` crate.
#[derive(Debug, Error)]
pub enum ModelError {
    #[error("invalid input: {0}")]
    InvalidInput(String),

    #[error("A source URL is required before the folder list can be saved.")]
    MissingSourceUrl,

    #[error("unsafe cloud path: {0}")]
    UnsafeCloudPath(String),

    #[error("saved folder data contains an invalid folder tree")]
    InvalidSavedFolder,

    #[error("saved folder data contains an unsupported type")]
    UnsupportedSavedType,

    #[error("The sync target has no parent directory.")]
    NoParentDirectory,

    #[error("operation cancelled")]
    Cancelled,

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}
