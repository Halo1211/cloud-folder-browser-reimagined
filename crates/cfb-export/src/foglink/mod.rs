//! FogLink integration: server addressing and response parsing.
//!
//! Ported from `CloudFolderBrowser/FogLink/`. The HTTP client itself
//! (`FogLink.GetEncodedAsync`, `GetDecodedAsync`) stays in the networking
//! crate; this module owns everything that is offline-testable.

mod node;
mod server;
mod tree;

pub use node::{FogLinkNode, FogLinkNodeType, parse_decoded_nodes};
pub use server::{FogLinkServer, url_encode};
pub use tree::{ROOT_FOLDER_NAME, build_flat_folder, build_tree_folder, flatten_folders};
