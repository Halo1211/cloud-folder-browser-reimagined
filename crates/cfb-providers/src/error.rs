use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("invalid provider URL: {0}")]
    InvalidUrl(String),
    #[error("{0}")]
    InvalidInput(String),
    #[error("{0}")]
    NotSupported(String),
    #[error("{0}")]
    InvalidData(String),
    #[error("provider request failed: {0}")]
    Request(String),
    #[error("HTTP {status}: {message}")]
    HttpStatus { status: u16, message: String },
    #[error("request was cancelled")]
    Cancelled,
    #[error("credential challenge was cancelled")]
    CredentialCancelled,
}

impl ProviderError {
    pub fn invalid_url(message: impl Into<String>) -> Self {
        Self::InvalidUrl(message.into())
    }

    pub fn invalid_input(message: impl Into<String>) -> Self {
        Self::InvalidInput(message.into())
    }

    pub fn not_supported(message: impl Into<String>) -> Self {
        Self::NotSupported(message.into())
    }

    pub fn invalid_data(message: impl Into<String>) -> Self {
        Self::InvalidData(message.into())
    }
}

impl From<webdav_client::WebDavError> for ProviderError {
    fn from(error: webdav_client::WebDavError) -> Self {
        if let Some(status) = error.http_status() {
            return Self::HttpStatus {
                status,
                message: error.to_string(),
            };
        }
        Self::Request(error.to_string())
    }
}

impl From<yandex_disk::ClientError> for ProviderError {
    fn from(error: yandex_disk::ClientError) -> Self {
        Self::Request(error.to_string())
    }
}

impl From<mega_client::MegaError> for ProviderError {
    fn from(error: mega_client::MegaError) -> Self {
        Self::Request(error.to_string())
    }
}
