//! JDownloader link export.

mod archive;
mod model;

pub use archive::{LINK_CONTAINERS_DIRECTORY, create_archive};
pub use model::{
    DEFAULT_DOWNLOAD_FOLDER, DEFAULT_DOWNLOAD_HOST, JdDownloadLink, JdLink, JdPackage,
    create_jd_export_link,
};
