use std::ops::Index;

use serde::{Deserialize, Deserializer, Serialize};

/// Type of a resource on the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ResourceType {
    Dir,
    File,
    #[serde(other)]
    Unknown,
}

/// Status returned for long-running disk operations.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum OperationStatus {
    #[default]
    Success,
    Failure,
    InProgress,
}

impl<'de> Deserialize<'de> for OperationStatus {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Ok(match value.as_str() {
            "success" => Self::Success,
            "failure" => Self::Failure,
            "in-progress" => Self::InProgress,
            _ => Self::Success,
        })
    }
}

/// Read-only collection of most recently uploaded resources.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct LastUploadedResourceList {
    #[serde(default)]
    items: Vec<Resource>,
    #[serde(default)]
    pub limit: u32,
}

impl LastUploadedResourceList {
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn as_slice(&self) -> &[Resource] {
        &self.items
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Resource> {
        self.items.iter()
    }
}

impl Index<usize> for LastUploadedResourceList {
    type Output = Resource;

    fn index(&self, index: usize) -> &Self::Output {
        &self.items[index]
    }
}

impl<'a> IntoIterator for &'a LastUploadedResourceList {
    type Item = &'a Resource;
    type IntoIter = std::slice::Iter<'a, Resource>;

    fn into_iter(self) -> Self::IntoIter {
        self.items.iter()
    }
}

/// Flat list of files returned by the files and last-uploaded endpoints.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct FilesResourceList {
    #[serde(default)]
    pub items: Vec<Resource>,
    #[serde(default)]
    pub limit: u32,
    #[serde(default)]
    pub offset: u32,
}

/// Resource listings and pagination information.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ResourceList {
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub resource_type: Option<ResourceType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
    #[serde(default)]
    pub total: u64,
    #[serde(default)]
    pub limit: u32,
    #[serde(default)]
    pub offset: u32,
    #[serde(default)]
    pub items: Vec<Resource>,
}

impl<'de> Deserialize<'de> for ResourceList {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize, Default)]
        struct Embedded {
            #[serde(default)]
            items: Vec<Resource>,
            // The real API nests the paging fields here, not at the top
            // level; dropping them silently truncated folder listings.
            #[serde(default)]
            total: Option<u64>,
            #[serde(default)]
            limit: Option<u32>,
            #[serde(default)]
            offset: Option<u32>,
        }

        #[derive(Deserialize, Default)]
        struct Helper {
            #[serde(rename = "type")]
            resource_type: Option<ResourceType>,
            size: Option<i64>,
            sort: Option<String>,
            public_key: Option<String>,
            path: Option<String>,
            name: Option<String>,
            created: Option<String>,
            modified: Option<String>,
            #[serde(default)]
            total: u64,
            #[serde(default)]
            limit: u32,
            #[serde(default)]
            offset: u32,
            #[serde(default)]
            items: Vec<Resource>,
            #[serde(default, rename = "_embedded")]
            embedded: Option<Embedded>,
        }

        let value = Helper::deserialize(deserializer)?;
        let (embedded_items, embedded_total, embedded_limit, embedded_offset) = match value.embedded
        {
            Some(embedded) => (
                embedded.items,
                embedded.total,
                embedded.limit,
                embedded.offset,
            ),
            None => (Vec::new(), None, None, None),
        };
        let items = if embedded_items.is_empty() {
            value.items
        } else {
            embedded_items
        };
        Ok(Self {
            resource_type: value.resource_type,
            size: value.size,
            sort: value.sort,
            public_key: value.public_key,
            path: value.path,
            name: value.name,
            created: value.created,
            modified: value.modified,
            total: embedded_total.unwrap_or(value.total),
            limit: embedded_limit.unwrap_or(value.limit),
            offset: embedded_offset.unwrap_or(value.offset),
            items,
        })
    }
}

/// Metadata about one disk resource.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct Resource {
    #[serde(default)]
    pub public_key: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub created: Option<String>,
    #[serde(default)]
    pub custom_properties: std::collections::HashMap<String, Option<String>>,
    #[serde(default)]
    pub public_url: Option<String>,
    #[serde(default)]
    pub origin_path: Option<String>,
    #[serde(default)]
    pub modified: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub md5: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub revision: Option<i64>,
    #[serde(default, rename = "type")]
    pub resource_type: Option<ResourceType>,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub media_type: Option<String>,
    #[serde(default)]
    pub preview: Option<String>,
    #[serde(default)]
    pub resource_id: Option<String>,
    #[serde(default)]
    pub comment_ids: Option<CommentIds>,
    #[serde(default)]
    pub share: Option<ShareInfo>,
    #[serde(default)]
    pub views_count: Option<i32>,
    #[serde(default)]
    pub owner: Option<UserPublicInformation>,
    #[serde(default, rename = "_embedded")]
    pub embedded: Option<Box<ResourceList>>,
}

impl Resource {
    /// Construct basic metadata useful when converting a resource into an application file.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        public_key: impl Into<String>,
        name: impl Into<String>,
        created: impl Into<String>,
        modified: impl Into<String>,
        path: impl Into<String>,
        mime_type: impl Into<String>,
        size: i64,
        media_type: impl Into<String>,
        public_url: impl Into<String>,
    ) -> Self {
        Self {
            public_key: Some(public_key.into()),
            name: name.into(),
            created: Some(created.into()),
            modified: Some(modified.into()),
            path: Some(path.into()),
            mime_type: Some(mime_type.into()),
            size,
            media_type: Some(media_type.into()),
            public_url: Some(public_url.into()),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct Disk {
    #[serde(default)]
    pub max_file_size: i64,
    #[serde(default)]
    pub total_space: i64,
    #[serde(default)]
    pub trash_size: i64,
    #[serde(default)]
    pub is_paid: bool,
    #[serde(default)]
    pub used_space: i64,
    #[serde(default)]
    pub system_folders: Option<SystemFolders>,
    #[serde(default)]
    pub revision: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct SystemFolders {
    pub odnoklassniki: Option<String>,
    pub google: Option<String>,
    pub instagram: Option<String>,
    pub vkontakte: Option<String>,
    #[serde(rename = "mailru")]
    pub mail_ru: Option<String>,
    pub downloads: Option<String>,
    pub applications: Option<String>,
    pub facebook: Option<String>,
    pub social: Option<String>,
    pub screenshots: Option<String>,
    pub photostream: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct Link {
    pub href: Option<String>,
    pub method: Option<String>,
    #[serde(default)]
    pub templated: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct Operation {
    #[serde(default)]
    pub status: OperationStatus,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct ApiError {
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(skip)]
    pub status: u16,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct CommentIds {
    pub private_resource: Option<String>,
    pub public_resource: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct ShareInfo {
    #[serde(default)]
    pub is_root: bool,
    #[serde(default)]
    pub is_owned: bool,
    pub rights: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct UserPublicInformation {
    pub login: Option<String>,
    pub display_name: Option<String>,
    pub uid: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
pub struct Exif {
    #[serde(rename = "date_time")]
    pub date_time: Option<String>,
}

/// Public API's media-type filter values.
pub mod media_types {
    pub const AUDIO: &str = "audio";
    pub const BACKUP: &str = "backup";
    pub const BOOK: &str = "book";
    pub const COMPRESSED: &str = "compressed";
    pub const DATA: &str = "data";
    pub const DEVELOPMENT: &str = "development";
    pub const DISK_IMAGE: &str = "diskimage";
    pub const DOCUMENT: &str = "document";
    pub const ENCODED: &str = "encoded";
    pub const EXECUTABLE: &str = "executable";
    pub const FLASH: &str = "flash";
    pub const FONT: &str = "font";
    pub const IMAGE: &str = "image";
    pub const SETTINGS: &str = "settings";
    pub const SPREADSHEET: &str = "spreadsheet";
    pub const TEXT: &str = "text";
    pub const UNKNOWN: &str = "unknown";
    pub const VIDEO: &str = "video";
    pub const WEB: &str = "web";
}

/// Compatibility alias for the original C# enum's concept.
pub type Type = ResourceType;

macro_rules! impl_parse {
    ($($model:ty),+ $(,)?) => {
        $(
            impl $model {
                /// Parse a JSON response into this model.
                pub fn parse(json: &str) -> Result<Self, serde_json::Error> {
                    serde_json::from_str(json)
                }
            }
        )+
    };
}

impl_parse!(
    LastUploadedResourceList,
    FilesResourceList,
    ResourceList,
    Resource,
    Disk,
    SystemFolders,
    Link,
    Operation,
    ApiError,
    CommentIds,
    ShareInfo,
    UserPublicInformation,
    Exif,
);
