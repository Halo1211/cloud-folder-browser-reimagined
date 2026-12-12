//! JDownloader link-container models ported from
//! `CloudFolderBrowser/JDownloader/JDPackage.cs`, `JDLink.cs` and
//! `DownloadLink.cs`.
//!
//! The JSON shape mirrors `JsonConvert.SerializeObject` defaults: property
//! names are written as-is (`packageID`, `downloadLink`, ...), `null` values
//! are included, and the members the C# types mark `[JsonIgnore]`
//! (`linksCount`, `numberId`) are never serialized.

use cfb_model::CloudFile;
use serde::{Deserialize, Serialize};

use crate::error::ExportError;

/// Default `JDPackage.downloadFolder` (C# initializer).
pub const DEFAULT_DOWNLOAD_FOLDER: &str = "<jd:packagename>";

/// Default `DownloadLink.host` (C# initializer).
pub const DEFAULT_DOWNLOAD_HOST: &str = "http links";

/// One JDownloader link-collector package (C# `JDPackage`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JdPackage {
    /// C# `packageID`: the remote folder that groups the links.
    #[serde(rename = "packageID")]
    pub package_id: String,

    /// Display name; the C# exporter reuses the folder path.
    pub name: String,

    /// Destination folder inside JDownloader.
    #[serde(rename = "downloadFolder")]
    pub download_folder: String,

    /// Entry counter, `[JsonIgnore]` in C#.
    #[serde(skip)]
    pub links_count: u32,

    /// Three-digit ZIP entry prefix, `[JsonIgnore]` in C#.
    #[serde(skip)]
    pub number_id: String,
}

impl JdPackage {
    /// Mirrors `new JDPackage(id, name)`.
    #[must_use]
    pub fn new(package_id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            package_id: package_id.into(),
            name: name.into(),
            download_folder: DEFAULT_DOWNLOAD_FOLDER.to_owned(),
            links_count: 0,
            number_id: String::new(),
        }
    }
}

/// One JDownloader link (C# `JDLink`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JdLink {
    /// C# `object id`, left `null` by the exporter.
    pub id: Option<String>,

    /// C# `object name`, left `null` by the exporter.
    pub name: Option<String>,

    pub enabled: bool,

    #[serde(rename = "downloadLink")]
    pub download_link: JdDownloadLink,
}

impl JdLink {
    /// Mirrors `new JDLink(name, url)`: only the nested download link is
    /// populated, so `id` and `name` serialize as `null`.
    #[must_use]
    pub fn new(name: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            id: None,
            name: None,
            enabled: true,
            download_link: JdDownloadLink::new(name, url),
        }
    }
}

/// The direct download link inside a [`JdLink`] (C# `DownloadLink`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JdDownloadLink {
    pub name: String,
    pub url: String,

    /// Byte size, `-1` when the cloud file size is unknown.
    pub size: i64,

    pub host: String,
    pub enabled: bool,
}

impl JdDownloadLink {
    /// Mirrors `new DownloadLink(name, url)`: unknown size (`-1`), the
    /// `"http links"` host and an enabled link.
    #[must_use]
    pub fn new(name: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            url: url.into(),
            size: -1,
            host: DEFAULT_DOWNLOAD_HOST.to_owned(),
            enabled: true,
        }
    }
}

/// Builds the default export link for a cloud file
/// (C# `SyncFilesForm.CreateJdExportLink`).
///
/// The URL is used verbatim (`Uri.AbsoluteUri` in C#), so percent-encoding is
/// preserved, and an unknown size is reported as `-1` instead of `0`.
///
/// # Errors
///
/// [`ExportError::InvalidData`] when the file has no public URL.
pub fn create_jd_export_link(file: &CloudFile) -> Result<JdLink, ExportError> {
    let url = file
        .public_url
        .as_deref()
        .filter(|url| !url.is_empty())
        .ok_or_else(|| {
            ExportError::InvalidData(format!("Download link is missing for {}.", file.name))
        })?;

    let mut link = JdLink::new(file.name.clone(), url.to_owned());
    link.download_link.size = if file.has_known_size { file.size } else { -1 };
    Ok(link)
}
