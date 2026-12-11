use std::{error::Error, fmt};

/// Errors returned by the MEGA client and its cryptographic helpers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MegaError {
    message: String,
}

impl MegaError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn invalid_data(message: impl Into<String>) -> Self {
        Self::new(message)
    }
}

impl fmt::Display for MegaError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for MegaError {}

pub type Result<T> = std::result::Result<T, MegaError>;
