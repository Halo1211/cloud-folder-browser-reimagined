//! FogLink node model ported from
//! `CloudFolderBrowser/FogLink/FogLinkFile.cs` plus the decode-response
//! parsing of `FogLink.GetDecodedAsync`.
//!
//! `Newtonsoft.Json` matches property names case-insensitively and tolerates
//! `null`, so the deserializer accepts both PascalCase and camelCase names
//! and treats `null` children/timestamps as absent.

use cfb_model::min_datetime;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, de};

use crate::error::ExportError;

/// The `NodeType` the C# `FogLinkFile.Type` property computes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FogLinkNodeType {
    File,
    Directory,
}

/// One node of a FogLink response (C# `FogLinkFile`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FogLinkNode {
    #[serde(
        rename = "Name",
        alias = "name",
        deserialize_with = "deserialize_string_or_empty"
    )]
    pub name: String,

    /// `long?` in C#; `None` means the remote did not report a size.
    #[serde(rename = "Size", alias = "size")]
    pub size: Option<i64>,

    #[serde(
        rename = "Id",
        alias = "id",
        deserialize_with = "deserialize_string_or_empty"
    )]
    pub id: String,

    #[serde(
        rename = "ParentId",
        alias = "parentId",
        deserialize_with = "deserialize_string_or_empty"
    )]
    pub parent_id: String,

    #[serde(
        rename = "Created",
        alias = "created",
        deserialize_with = "deserialize_optional_datetime"
    )]
    pub created: Option<DateTime<Utc>>,

    #[serde(
        rename = "Modified",
        alias = "modified",
        deserialize_with = "deserialize_optional_datetime"
    )]
    pub modified: Option<DateTime<Utc>>,

    #[serde(
        rename = "Path",
        alias = "path",
        deserialize_with = "deserialize_string_or_empty"
    )]
    pub path: String,

    #[serde(
        rename = "EncryptedLink",
        alias = "encryptedLink",
        deserialize_with = "deserialize_string_or_empty"
    )]
    pub encrypted_link: String,

    #[serde(rename = "IsFile", alias = "isFile")]
    pub is_file: bool,

    #[serde(
        rename = "Children",
        alias = "children",
        deserialize_with = "deserialize_children"
    )]
    pub children: Vec<FogLinkNode>,
}

impl FogLinkNode {
    /// `FogLinkFile.Size2`: the reported size, or `0` when unknown.
    #[must_use]
    pub fn size_or_zero(&self) -> i64 {
        self.size.unwrap_or(0)
    }

    /// `FogLinkFile.CreationDate`: `Created`, or `DateTime.MinValue`.
    #[must_use]
    pub fn creation_date(&self) -> DateTime<Utc> {
        self.created.unwrap_or_else(min_datetime)
    }

    /// `FogLinkFile.ModificationDate`: `Modified`, or `DateTime.MinValue`.
    #[must_use]
    pub fn modification_date(&self) -> DateTime<Utc> {
        self.modified.unwrap_or_else(min_datetime)
    }

    /// `FogLinkFile.Type`.
    #[must_use]
    pub fn node_type(&self) -> FogLinkNodeType {
        if self.is_file {
            FogLinkNodeType::File
        } else {
            FogLinkNodeType::Directory
        }
    }
}

/// Parses the JSON body of `MegaPrivater/decode`
/// (C# `JsonConvert.DeserializeObject<FogLinkFile[]>` +
/// `nodes?.ToList() ?? throw`).
///
/// `"[]"` yields an empty list — the C# parser does not reject it either; the
/// folder builders reject an empty response.
///
/// # Errors
///
/// [`ExportError::Json`] for malformed JSON and [`ExportError::InvalidData`]
/// for a literal `null` body.
pub fn parse_decoded_nodes(json: &str) -> Result<Vec<FogLinkNode>, ExportError> {
    let nodes: Option<Vec<FogLinkNode>> = serde_json::from_str(json)?;
    nodes.ok_or_else(|| {
        ExportError::InvalidData("FogLink returned an empty or invalid response.".to_owned())
    })
}

fn deserialize_children<'de, D>(deserializer: D) -> Result<Vec<FogLinkNode>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<Vec<FogLinkNode>>::deserialize(deserializer).map(Option::unwrap_or_default)
}

/// Newtonsoft maps a JSON `null` to a `null` string; the C# code then treats
/// it as empty (`string.IsNullOrEmpty`, string concatenation).
fn deserialize_string_or_empty<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Option::unwrap_or_default)
}

fn deserialize_optional_datetime<'de, D>(deserializer: D) -> Result<Option<DateTime<Utc>>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<String>::deserialize(deserializer)?;
    match value {
        None => Ok(None),
        Some(text) if text.trim().is_empty() => Ok(None),
        Some(text) => parse_datetime(text.trim())
            .map(Some)
            .ok_or_else(|| de::Error::custom(format!("invalid date-time value: {text}"))),
    }
}

fn parse_datetime(text: &str) -> Option<DateTime<Utc>> {
    if let Ok(parsed) = DateTime::parse_from_rfc3339(text) {
        return Some(parsed.with_timezone(&Utc));
    }
    for format in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
    ] {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(text, format) {
            return Some(naive_as_local(naive));
        }
    }
    chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .ok()
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .map(naive_as_local)
}

/// Json.NET writes naïve timestamps for `DateTimeKind.Unspecified`, and C#
/// converts those with `ToUniversalTime()`, i.e. as local time - the same
/// rule `cfb-model` applies to folder timestamps.
fn naive_as_local(naive: chrono::NaiveDateTime) -> DateTime<Utc> {
    use chrono::TimeZone as _;
    match chrono::Local.from_local_datetime(&naive) {
        chrono::LocalResult::Single(local) => local.with_timezone(&Utc),
        chrono::LocalResult::Ambiguous(first, _) => first.with_timezone(&Utc),
        chrono::LocalResult::None => DateTime::from_naive_utc_and_offset(naive, Utc),
    }
}
