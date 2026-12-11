//! MEGA API client primitives, link parsing, node decryption, and file decryption.

pub mod crypto;
pub mod download;
pub mod encoding;
pub mod error;
pub mod link;
pub mod node;
pub mod transport;

pub use crypto::AuthInfos;
pub use error::{MegaError, Result};
pub use transport::{MegaClient, MegaTransport, ReqwestTransport, SessionToken};
