//! JDownloader link-container export and FogLink response handling.
//!
//! Ported from `CloudFolderBrowser/JDownloader/` and
//! `CloudFolderBrowser/FogLink/`. The crate is pure logic: it writes ZIP
//! archives to explicit local paths and converts FogLink payloads into
//! [`cfb_model::CloudFolder`] trees, but performs no network access and no
//! UI work.

mod error;
pub mod foglink;
pub mod jdownloader;

pub use cfb_model::paths::get_safe_path_name;
pub use error::ExportError;
pub use foglink::{
    FogLinkNode, FogLinkNodeType, FogLinkServer, ROOT_FOLDER_NAME, build_flat_folder,
    build_tree_folder, flatten_folders, parse_decoded_nodes, url_encode,
};
pub use jdownloader::{
    DEFAULT_DOWNLOAD_FOLDER, DEFAULT_DOWNLOAD_HOST, JdDownloadLink, JdLink, JdPackage,
    LINK_CONTAINERS_DIRECTORY, create_archive, create_jd_export_link,
};
