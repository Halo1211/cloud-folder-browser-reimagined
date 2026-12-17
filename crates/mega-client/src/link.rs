use percent_encoding::percent_decode_str;
use url::Url;

use crate::{
    crypto::extract_file_key_parts,
    encoding::decode_base64_url,
    error::{MegaError, Result},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderLinkParts {
    pub share_id: String,
    pub key: Vec<u8>,
    pub selected_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileLinkParts {
    pub id: String,
    pub key: Vec<u8>,
    pub iv: Vec<u8>,
    pub meta_mac: Vec<u8>,
    pub full_key: Vec<u8>,
}

pub fn parse_folder_link(link: &str) -> Result<FolderLinkParts> {
    let url = Url::parse(link)
        .map_err(|error| MegaError::invalid_data(format!("invalid MEGA folder link: {error}")))?;
    // A trailing slash adds an empty segment; the C# splits with
    // RemoveEmptyEntries.
    let path: Vec<_> = url
        .path_segments()
        .map(|segments| segments.filter(|part| !part.is_empty()).collect())
        .unwrap_or_default();
    let fragment = url.fragment().unwrap_or_default();
    let fragment_parts: Vec<_> = fragment
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    if path.len() != 2
        || !path[0].eq_ignore_ascii_case("folder")
        || (fragment_parts.len() != 1 && fragment_parts.len() != 3)
        || (fragment_parts.len() == 3
            && !fragment_parts[1].eq_ignore_ascii_case("folder")
            && !fragment_parts[1].eq_ignore_ascii_case("file"))
    {
        return Err(MegaError::invalid_data("Invalid MEGA folder link."));
    }
    let share_id = percent_decode_str(path[1]).decode_utf8_lossy().into_owned();
    let selected_id = if fragment_parts.len() == 3 {
        Some(
            percent_decode_str(fragment_parts[2])
                .decode_utf8_lossy()
                .into_owned(),
        )
    } else {
        None
    };
    let key = decode_base64_url(fragment_parts[0])?;
    if share_id.trim().is_empty()
        || key.len() != 16
        || selected_id.as_ref().is_some_and(|id| id.trim().is_empty())
    {
        return Err(MegaError::invalid_data("Invalid MEGA folder link."));
    }
    Ok(FolderLinkParts {
        share_id,
        key,
        selected_id,
    })
}

pub fn parse_file_link(link: &str) -> Result<FileLinkParts> {
    let url = Url::parse(link)
        .map_err(|error| MegaError::invalid_data(format!("invalid MEGA file link: {error}")))?;
    // A trailing slash adds an empty segment; the C# splits with
    // RemoveEmptyEntries.
    let path: Vec<_> = url
        .path_segments()
        .map(|segments| segments.filter(|part| !part.is_empty()).collect())
        .unwrap_or_default();
    let fragment = url.fragment().unwrap_or_default();
    let fragment_parts: Vec<_> = fragment
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    if path.len() != 2 || !path[0].eq_ignore_ascii_case("file") || fragment_parts.len() != 1 {
        return Err(MegaError::invalid_data("Invalid MEGA file link."));
    }
    let id = percent_decode_str(path[1]).decode_utf8_lossy().into_owned();
    let full_key = decode_base64_url(fragment_parts[0])?;
    if id.trim().is_empty() || full_key.len() != 32 {
        return Err(MegaError::invalid_data("Invalid MEGA file link."));
    }
    let (key, iv, meta_mac) = extract_file_key_parts(&full_key)?;
    Ok(FileLinkParts {
        id,
        key,
        iv,
        meta_mac,
        full_key,
    })
}
