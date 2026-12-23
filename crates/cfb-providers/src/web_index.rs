use std::collections::HashSet;

use cfb_model::{CloudFile, CloudFolder, min_datetime};
use chrono::{DateTime, NaiveDateTime, Utc};
use reqwest::Client;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::{
    BoxFuture, CloudFolderProviderV2, CloudProviderCapabilities, CloudProviderDescriptor,
    CloudProviderHealthDefinition, CloudProviderLoadContext, CloudProviderV2, CloudServiceType,
    ProgressCallback, ProviderError, ProviderLoad,
};

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) CloudFolderBrowser/1.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IndexKind {
    H5Ai,
    Trove,
}

#[derive(Default)]
pub struct H5AiIndexProvider {
    http: Option<Client>,
}

impl H5AiIndexProvider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_http_client(http: Client) -> Self {
        Self { http: Some(http) }
    }
}

#[derive(Default)]
pub struct TheTroveIndexProvider {
    http: Option<Client>,
}

impl TheTroveIndexProvider {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_http_client(http: Client) -> Self {
        Self { http: Some(http) }
    }
}

macro_rules! web_provider_impl {
    ($ty:ty, $id:literal, $name:literal, $service:expr, $kind:expr) => {
        impl crate::CloudProviderDescriptor for $ty {
            fn id(&self) -> &str { $id }
            fn display_name(&self) -> &str { $name }
            fn service_type(&self) -> CloudServiceType { $service }
            fn contract_version(&self) -> i32 { 2 }
            fn capabilities(&self) -> CloudProviderCapabilities {
                CloudProviderCapabilities::BROWSE | CloudProviderCapabilities::DIRECT_DOWNLOAD
                    | if $kind == IndexKind::Trove { CloudProviderCapabilities::HEALTH_CHECK } else { CloudProviderCapabilities::NONE }
            }
            fn health_check(&self) -> Option<CloudProviderHealthDefinition> {
                if $kind == IndexKind::Trove {
                    crate::contracts::health("TheTrove", "The Trove", "https://thetrove.is/")
                } else {
                    None
                }
            }
            fn can_handle(&self, uri: &Url) -> bool {
                if !matches!(uri.scheme(), "http" | "https") {
                    return false;
                }
                match $kind {
                    IndexKind::H5Ai => uri.as_str().to_ascii_lowercase().contains("h5ailink"),
                    IndexKind::Trove => uri.host_str().is_some_and(|host| host.eq_ignore_ascii_case("thetrove.is")),
                }
            }
        }

        impl CloudProviderV2 for $ty {}

        impl CloudFolderProviderV2 for $ty {
            fn load<'a>(
                &'a self,
                context: &'a CloudProviderLoadContext,
                source: &'a str,
                progress: Option<ProgressCallback>,
                cancellation: &'a CancellationToken,
            ) -> BoxFuture<'a, Result<ProviderLoad, ProviderError>> {
                Box::pin(async move {
                    let source_uri = Url::parse(source).map_err(|error| ProviderError::invalid_url(error.to_string()))?;
                    if !self.can_handle(&source_uri) {
                        return Err(ProviderError::invalid_input(format!("This is not a supported {} link.", $name)));
                    }
                    // Both index roots are directories: a pasted link
                    // without a trailing slash (or ending in
                    // index.html) must still resolve its relative hrefs
                    // underneath the root instead of replacing the
                    // root's last segment (which dropped every row).
                    let root_uri = normalize_index_root(&source_uri);
                    let first_page = if $kind == IndexKind::H5Ai { &source_uri } else { &root_uri };
                    let folder_name = if $kind == IndexKind::Trove {
                        folder_name(&root_uri, "")
                    } else {
                        folder_name(&root_uri, "h5ai index")
                    };
                    if $kind == IndexKind::Trove && folder_name.is_empty() {
                        return Err(ProviderError::not_supported("Use a path to a specific The Trove folder."));
                    }
                    if $kind == IndexKind::Trove && ["Browse", "Books", "Assets"].iter().any(|name| name.eq_ignore_ascii_case(&folder_name)) {
                        return Err(ProviderError::not_supported("This folder is too large to load. Use a more specific The Trove subfolder."));
                    }
                    if let Some(report) = &progress { report(0); }
                    let http = self.http_client(context);
                    let root_name = if folder_name.is_empty() { $name.to_owned() } else { folder_name };
                    let mut root = CloudFolder::new(root_name, min_datetime(), min_datetime(), 0);
                    root.path = "/".to_owned();
                    root.original_string = Some(source_uri.to_string());
                    let mut visited = HashSet::new();
                    load_index_page(
                        &http, &root_uri, first_page, &mut root, &mut visited,
                        if $kind == IndexKind::H5Ai { 2000 } else { 5000 },
                        $kind, cancellation,
                    ).await?;
                    root.calculate_folder_size();
                    if let Some(report) = &progress { report(2); }
                    Ok(ProviderLoad::new(root))
                })
            }
        }
    };
}

impl H5AiIndexProvider {
    fn http_client(&self, context: &CloudProviderLoadContext) -> Client {
        crate::contracts::resolve_http_client(
            context,
            self.http.as_ref(),
            std::time::Duration::from_secs(45),
            true,
        )
    }
}

impl TheTroveIndexProvider {
    fn http_client(&self, context: &CloudProviderLoadContext) -> Client {
        crate::contracts::resolve_http_client(
            context,
            self.http.as_ref(),
            std::time::Duration::from_secs(45),
            true,
        )
    }
}

web_provider_impl!(
    H5AiIndexProvider,
    "h5ai",
    "h5ai",
    CloudServiceType::H5Ai,
    IndexKind::H5Ai
);
web_provider_impl!(
    TheTroveIndexProvider,
    "thetrove",
    "The Trove",
    CloudServiceType::TheTrove,
    IndexKind::Trove
);

#[allow(clippy::too_many_arguments)]
async fn load_index_page(
    http: &Client,
    root_uri: &Url,
    page_uri: &Url,
    folder: &mut CloudFolder,
    visited: &mut HashSet<String>,
    maximum_pages: usize,
    kind: IndexKind,
    cancellation: &CancellationToken,
) -> Result<(), ProviderError> {
    register_page(page_uri, visited, maximum_pages)?;
    let response = tokio::select! {
        _ = cancellation.cancelled() => return Err(ProviderError::Cancelled),
        result = http.get(page_uri.clone()).header(reqwest::header::USER_AGENT, USER_AGENT).send() => result.map_err(|error| ProviderError::Request(error.to_string()))?,
    };
    if !response.status().is_success() {
        return Err(ProviderError::HttpStatus {
            status: response.status().as_u16(),
            message: format!("Index request for {page_uri} failed."),
        });
    }
    let html = tokio::select! {
        _ = cancellation.cancelled() => return Err(ProviderError::Cancelled),
        result = response.text() => result.map_err(|error| ProviderError::Request(error.to_string()))?,
    };
    let rows = parse_rows(&html, kind).ok_or_else(|| {
        ProviderError::invalid_data(match kind {
            IndexKind::H5Ai => format!("The h5ai page '{page_uri}' does not contain a file table."),
            IndexKind::Trove => {
                format!("The Trove page '{page_uri}' does not contain a file list.")
            }
        })
    })?;
    let normalized_page = (kind == IndexKind::H5Ai).then(|| normalize_index_root(page_uri));
    let relative_base = normalized_page.as_ref().unwrap_or(page_uri);
    for row in rows {
        if cancellation.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }
        let Some(item_uri) = relative_base.join(&row.href).ok() else {
            continue;
        };
        if !is_within_root(root_uri, &item_uri) {
            continue;
        }
        let name = if row.name.trim().is_empty() {
            folder_name(&item_uri, "Unnamed item")
        } else {
            // `first_link` already HTML-decodes the anchor text/title.
            row.name.trim().to_owned()
        };
        let modified = parse_index_date(&row.modified);
        // The Trove reference leaves `Created` at DateTime.MinValue; h5ai
        // uses the modified date for both.
        let created = if kind == IndexKind::Trove {
            cfb_model::min_datetime()
        } else {
            modified
        };
        if row.kind == RowKind::Folder {
            let mut child = CloudFolder::new(name, created, modified, 0);
            child.path = combine_cloud_path(&folder.path, &child.name);
            Box::pin(load_index_page(
                http,
                root_uri,
                &item_uri,
                &mut child,
                visited,
                maximum_pages,
                kind,
                cancellation,
            ))
            .await?;
            folder.subfolders.push(child);
        } else {
            let size = parse_size_to_bytes(&row.size).max(0);
            let mut file = CloudFile::new(name, created, modified, size);
            file.path = combine_cloud_path(&folder.path, &file.name);
            file.public_url = Some(item_uri.to_string());
            file.has_known_size = is_exact_byte_count(&row.size);
            folder.size_top_directory_only =
                folder.size_top_directory_only.saturating_add(file.size);
            folder.add_file(file);
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowKind {
    Folder,
    File,
}

#[derive(Debug)]
struct IndexRow {
    href: String,
    name: String,
    modified: String,
    size: String,
    kind: RowKind,
}

/// Parses index rows, returning `None` when the expected structure is
/// missing (C# throws in that case): h5ai needs a `<table>`, The Trove
/// needs `//*[@id='list']/tbody/tr` rows.
fn parse_rows(html: &str, kind: IndexKind) -> Option<Vec<IndexRow>> {
    match kind {
        IndexKind::H5Ai => {
            let table = elements_by_tag(html, "table").into_iter().next()?;
            let mut rows = Vec::new();
            for row in elements_by_tag(table, "tr") {
                let cells = elements_by_tag(row, "td");
                if cells.len() < 4 {
                    continue;
                }
                let (href, name) = first_link(cells[1]);
                if href.trim().is_empty() || href == "../" || href == "./" {
                    continue;
                }
                // C# only recognises explicit folder/file markers; rows
                // with an unknown or empty `alt` are skipped, not files.
                let alt = first_attribute(cells[0], "alt").unwrap_or_default();
                let row_kind = if alt.eq_ignore_ascii_case("folder") {
                    RowKind::Folder
                } else if alt.eq_ignore_ascii_case("file") {
                    RowKind::File
                } else {
                    continue;
                };
                rows.push(IndexRow {
                    href,
                    name,
                    modified: text_content(cells[2]),
                    size: text_content(cells[3]),
                    kind: row_kind,
                });
            }
            Some(rows)
        }
        IndexKind::Trove => {
            let list = element_inner_by_id(html, "list")?;
            let tbody = elements_by_tag(list, "tbody").into_iter().next()?;
            let raw_rows = elements_by_tag(tbody, "tr");
            if raw_rows.is_empty() {
                return None;
            }
            let mut rows = Vec::new();
            for row in raw_rows {
                let cells = elements_by_tag(row, "td");
                if cells.len() < 3 {
                    continue;
                }
                let (href, name) = first_link(cells[0]);
                if href.trim().is_empty() || href == "../" || href == "./" {
                    continue;
                }
                let row_kind = if href.ends_with('/') {
                    RowKind::Folder
                } else {
                    RowKind::File
                };
                rows.push(IndexRow {
                    href,
                    name,
                    modified: text_content(cells[2]),
                    size: text_content(cells[1]),
                    kind: row_kind,
                });
            }
            Some(rows)
        }
    }
}

/// Inner HTML of the first element carrying `id="<id>"`, honouring nested
/// elements with the same tag name.
fn element_inner_by_id<'a>(html: &'a str, id: &str) -> Option<&'a str> {
    let lower = html.to_ascii_lowercase();
    let mut cursor = 0;
    while let Some(relative) = lower[cursor..].find('<') {
        let start = cursor + relative;
        if lower[start..].starts_with("</") {
            cursor = start + 2;
            continue;
        }
        let tag_end = find_tag_end(html, start)?;
        let tag_text = &html[start..=tag_end];
        let tag_name = tag_name(tag_text);
        if first_attribute(tag_text, "id").is_some_and(|value| value == id) {
            if tag_text.ends_with("/>") {
                return Some("");
            }
            let body_start = tag_end + 1;
            let tag_lower = tag_name.to_ascii_lowercase();
            let close_pat = format!("</{tag_lower}");
            let open_pat = format!("<{tag_lower}");
            let mut depth = 1_usize;
            let mut scan = body_start;
            while let Some(rel) = lower[scan..].find('<') {
                let at = scan + rel;
                if boundary_match(&lower, at, &close_pat) {
                    depth -= 1;
                    if depth == 0 {
                        return Some(&html[body_start..at]);
                    }
                    scan = at + close_pat.len();
                } else if boundary_match(&lower, at, &open_pat) {
                    depth += 1;
                    scan = at + open_pat.len();
                } else {
                    scan = at + 1;
                }
            }
            return Some(&html[body_start..]);
        }
        cursor = tag_end + 1;
    }
    None
}

fn boundary_match(lower: &str, at: usize, pattern: &str) -> bool {
    if !lower[at..].starts_with(pattern) {
        return false;
    }
    lower[at + pattern.len()..]
        .chars()
        .next()
        .is_none_or(|ch| ch.is_whitespace() || ch == '>' || ch == '/')
}

fn tag_name(tag: &str) -> &str {
    let inner = tag.trim_start_matches('<');
    let end = inner
        .find(|ch: char| ch.is_whitespace() || ch == '>' || ch == '/')
        .unwrap_or(inner.len());
    &inner[..end]
}

/// Index of the `>` closing the tag starting at `start`, respecting quoted
/// attribute values.
fn find_tag_end(html: &str, start: usize) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (offset, ch) in html[start..].char_indices() {
        match quote {
            Some(active) if ch == active => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '>' => return Some(start + offset),
            None => {}
        }
    }
    None
}

fn elements_by_tag<'a>(html: &'a str, tag: &str) -> Vec<&'a str> {
    let lower = html.to_ascii_lowercase();
    let open = format!("<{tag}");
    let close = format!("</{tag}");
    let mut output = Vec::new();
    let mut cursor = 0;
    while let Some(relative) = lower[cursor..].find(&open) {
        let start = cursor + relative;
        let Some(open_end) = find_tag_end(html, start) else {
            break;
        };
        let body_start = open_end + 1;
        // HTML allows omitted end tags: treat the rest as the element body.
        let end = lower[body_start..]
            .find(&close)
            .map_or(html.len(), |relative| body_start + relative);
        output.push(&html[body_start..end]);
        cursor = (end + close.len()).min(html.len());
    }
    output
}

fn first_link(cell: &str) -> (String, String) {
    let lower = cell.to_ascii_lowercase();
    // `<a` also prefixes `<abbr>`/`<area>`; keep looking for a real anchor.
    let mut cursor = 0;
    let start = loop {
        let Some(relative) = lower[cursor..].find("<a") else {
            return (String::new(), String::new());
        };
        let candidate = cursor + relative;
        if tag_name(&lower[candidate..]) == "a" {
            break candidate;
        }
        cursor = candidate + 2;
    };
    let Some(tag_end) = find_tag_end(cell, start) else {
        return (String::new(), String::new());
    };
    let attrs = &cell[start..tag_end + 1];
    let href = first_attribute(attrs, "href").unwrap_or_default();
    let title = first_attribute(attrs, "title").unwrap_or_default();
    let inner_start = tag_end + 1;
    let mut search = inner_start;
    let inner = loop {
        let Some(relative) = lower[search..].find("</a") else {
            break &cell[inner_start..];
        };
        let at = search + relative;
        if boundary_match(&lower, at, "</a") {
            break &cell[inner_start..at];
        }
        search = at + 3;
    };
    let name = if title.trim().is_empty() {
        text_content(inner)
    } else {
        title
    };
    (href, name)
}

/// Value of the first attribute named `attribute` (case-insensitive) in any
/// tag inside `fragment`. Attribute names must match exactly, so searching
/// for `href` never matches `data-href`.
fn first_attribute(fragment: &str, attribute: &str) -> Option<String> {
    let mut cursor = 0;
    while let Some(relative) = fragment[cursor..].find('<') {
        let start = cursor + relative;
        let tag_end = find_tag_end(fragment, start)?;
        let tag = &fragment[start..=tag_end];
        if let Some(value) = tag_attribute(tag, attribute) {
            return Some(value);
        }
        cursor = tag_end + 1;
    }
    None
}

fn tag_attribute(tag: &str, attribute: &str) -> Option<String> {
    let inner = tag.strip_prefix('<')?.strip_suffix('>')?;
    if inner.starts_with('/') {
        return None;
    }
    let bytes = inner.as_bytes();
    let mut index = 0;
    // Skip the tag name.
    while index < bytes.len() && !bytes[index].is_ascii_whitespace() && bytes[index] != b'/' {
        index += 1;
    }
    while index < bytes.len() {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() || bytes[index] == b'/' {
            break;
        }
        let name_start = index;
        while index < bytes.len()
            && !bytes[index].is_ascii_whitespace()
            && bytes[index] != b'='
            && bytes[index] != b'/'
            && bytes[index] != b'>'
        {
            index += 1;
        }
        let name = &inner[name_start..index];
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let mut value = String::new();
        if index < bytes.len() && bytes[index] == b'=' {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            if index < bytes.len() && (bytes[index] == b'"' || bytes[index] == b'\'') {
                let quote = bytes[index];
                index += 1;
                let value_start = index;
                while index < bytes.len() && bytes[index] != quote {
                    index += 1;
                }
                value = inner[value_start..index].to_owned();
                index += 1;
            } else {
                let value_start = index;
                while index < bytes.len()
                    && !bytes[index].is_ascii_whitespace()
                    && bytes[index] != b'>'
                {
                    index += 1;
                }
                value = inner[value_start..index].to_owned();
            }
        }
        if name.eq_ignore_ascii_case(attribute) {
            return Some(decode_html(&value));
        }
    }
    None
}

fn text_content(value: &str) -> String {
    let mut output = String::new();
    let mut in_tag = false;
    for ch in value.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => output.push(ch),
            _ => {}
        }
    }
    decode_html(&output).trim().to_owned()
}

fn decode_html(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    // A character that ended a failed entity scan is processed again as the
    // start of the next token (so `&&amp;` becomes `&&`).
    let mut pending: Option<char> = None;
    loop {
        let ch = match pending.take() {
            Some(ch) => ch,
            None => match chars.next() {
                Some(ch) => ch,
                None => break,
            },
        };
        if ch != '&' {
            output.push(ch);
            continue;
        }
        let mut entity = String::new();
        let mut terminated = false;
        let mut literal = false;
        for next in chars.by_ref() {
            if next == ';' {
                terminated = true;
                break;
            }
            if !next.is_ascii_alphanumeric() && next != '#' {
                // Not an entity after all; emit what was consumed literally.
                output.push('&');
                output.push_str(&entity);
                pending = Some(next);
                literal = true;
                break;
            }
            entity.push(next);
            if entity.len() > 10 {
                break;
            }
        }
        if literal {
            continue;
        }
        if !terminated {
            output.push('&');
            output.push_str(&entity);
            continue;
        }
        match decode_entity(&entity) {
            Some(decoded) => output.push_str(&decoded),
            None => {
                output.push('&');
                output.push_str(&entity);
                output.push(';');
            }
        }
    }
    output
}

fn decode_entity(entity: &str) -> Option<String> {
    if let Some(hex) = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"))
    {
        return u32::from_str_radix(hex, 16)
            .ok()
            .and_then(char::from_u32)
            .map(|ch| ch.to_string());
    }
    if let Some(decimal) = entity.strip_prefix('#') {
        return decimal
            .parse::<u32>()
            .ok()
            .and_then(char::from_u32)
            .map(|ch| ch.to_string());
    }
    let decoded = match entity {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => " ",
        "copy" => "©",
        "reg" => "®",
        "trade" => "™",
        "hellip" => "…",
        "mdash" => "—",
        "ndash" => "–",
        "lsquo" => "‘",
        "rsquo" => "’",
        "ldquo" => "“",
        "rdquo" => "”",
        "laquo" => "«",
        "raquo" => "»",
        "deg" => "°",
        "plusmn" => "±",
        "times" => "×",
        "divide" => "÷",
        "frac12" => "½",
        "frac14" => "¼",
        "frac34" => "¾",
        "euro" => "€",
        "pound" => "£",
        "yen" => "¥",
        "cent" => "¢",
        "sect" => "§",
        "para" => "¶",
        "middot" => "·",
        "bull" => "•",
        "dagger" => "†",
        "permil" => "‰",
        "prime" => "′",
        "Prime" => "″",
        "oline" => "‾",
        "frasl" => "⁄",
        "iexcl" => "¡",
        "iquest" => "¿",
        "szlig" => "ß",
        "agrave" => "à",
        "aacute" => "á",
        "acirc" => "â",
        "atilde" => "ã",
        "auml" => "ä",
        "aring" => "å",
        "aelig" => "æ",
        "ccedil" => "ç",
        "egrave" => "è",
        "eacute" => "é",
        "ecirc" => "ê",
        "euml" => "ë",
        "igrave" => "ì",
        "iacute" => "í",
        "icirc" => "î",
        "iuml" => "ï",
        "ntilde" => "ñ",
        "ograve" => "ò",
        "oacute" => "ó",
        "ocirc" => "ô",
        "otilde" => "õ",
        "ouml" => "ö",
        "oslash" => "ø",
        "ugrave" => "ù",
        "uacute" => "ú",
        "ucirc" => "û",
        "uuml" => "ü",
        "yacute" => "ý",
        "yuml" => "ÿ",
        "Agrave" => "À",
        "Aacute" => "Á",
        "Acirc" => "Â",
        "Atilde" => "Ã",
        "Auml" => "Ä",
        "Aring" => "Å",
        "AElig" => "Æ",
        "Ccedil" => "Ç",
        "Egrave" => "È",
        "Eacute" => "É",
        "Ecirc" => "Ê",
        "Euml" => "Ë",
        "Igrave" => "Ì",
        "Iacute" => "Í",
        "Ntilde" => "Ñ",
        "Ograve" => "Ò",
        "Oacute" => "Ó",
        "Ouml" => "Ö",
        "Ugrave" => "Ù",
        "Uacute" => "Ú",
        "Uuml" => "Ü",
        "Yacute" => "Ý",
        _ => return None,
    };
    Some(decoded.to_owned())
}

/// C# `DateTime.TryParse` assumes local time for values without an offset.
fn naive_to_utc(date: NaiveDateTime) -> chrono::DateTime<Utc> {
    use chrono::TimeZone as _;
    match chrono::Local.from_local_datetime(&date) {
        chrono::LocalResult::Single(local) => local.with_timezone(&Utc),
        chrono::LocalResult::Ambiguous(first, _) => first.with_timezone(&Utc),
        chrono::LocalResult::None => date.and_utc(),
    }
}

fn parse_index_date(value: &str) -> chrono::DateTime<Utc> {
    let value = value.trim();
    if let Ok(date) = DateTime::parse_from_rfc3339(value) {
        return date.with_timezone(&Utc);
    }
    if let Ok(date) = DateTime::parse_from_rfc2822(value) {
        return date.with_timezone(&Utc);
    }
    // Wider coverage than the previous three formats, approximating
    // invariant `DateTime.TryParse` as used by the C# HtmlAgilityPack port.
    const FORMATS: &[&str] = &[
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%d",
        "%m/%d/%Y %H:%M:%S",
        "%m/%d/%Y %H:%M",
        "%m/%d/%Y",
        "%d.%m.%Y %H:%M:%S",
        "%d.%m.%Y %H:%M",
        "%d.%m.%Y",
        "%Y/%m/%d %H:%M:%S",
        "%Y/%m/%d %H:%M",
        "%Y/%m/%d",
        "%d %b %Y %H:%M:%S",
        "%d %b %Y",
    ];
    for format in FORMATS {
        if let Ok(date) = NaiveDateTime::parse_from_str(value, format) {
            return naive_to_utc(date);
        }
        if let Ok(date) = chrono::NaiveDate::parse_from_str(value, format)
            && let Some(datetime) = date.and_hms_opt(0, 0, 0)
        {
            return naive_to_utc(datetime);
        }
    }
    min_datetime()
}

fn register_page(
    page: &Url,
    visited: &mut HashSet<String>,
    max: usize,
) -> Result<(), ProviderError> {
    // C# keys pages by SchemeAndServer (including the port) plus
    // PathAndQuery in SafeUnescaped form: different ports stay distinct,
    // while escaped/unescaped spellings of one page collide as a loop.
    let key = format!(
        "{}://{}:{}{}{}",
        page.scheme().to_ascii_lowercase(),
        page.host_str().unwrap_or_default().to_ascii_lowercase(),
        page.port_or_known_default().unwrap_or_default(),
        decode_uri_path(page.path()),
        page.query()
            .map_or_else(String::new, |query| format!("?{}", decode_uri_path(query)))
    );
    if !visited.insert(key) {
        return Err(ProviderError::invalid_data(format!(
            "The web index contains a folder loop at '{page}'."
        )));
    }
    if visited.len() > max {
        return Err(ProviderError::invalid_data(format!(
            "The web index exceeds the safety limit of {max} pages."
        )));
    }
    Ok(())
}

pub fn is_within_root(root: &Url, item: &Url) -> bool {
    if !root.scheme().eq_ignore_ascii_case(item.scheme())
        || !root.host_str().is_some_and(|host| {
            item.host_str()
                .is_some_and(|other| host.eq_ignore_ascii_case(other))
        })
        || root.port_or_known_default() != item.port_or_known_default()
    {
        return false;
    }
    let Some(root_path) = unambiguous_path(root.path()) else {
        return false;
    };
    let Some(item_path) = unambiguous_path(item.path()) else {
        return false;
    };
    let root_path = if root_path.ends_with('/') {
        root_path
    } else {
        format!("{root_path}/")
    };
    item_path.starts_with(&root_path)
}

fn unambiguous_path(path: &str) -> Option<String> {
    let mut current = path.to_owned();
    for _ in 0..8 {
        let decoded = decode_uri_path(&current);
        if decoded.contains('\\')
            || decoded.matches('/').count() != current.matches('/').count()
            || decoded.split('/').any(|part| part == "." || part == "..")
        {
            return None;
        }
        if decoded == current {
            return Some(decoded);
        }
        current = decoded;
    }
    None
}

fn decode_uri_path(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2]))
        {
            decoded.push((high << 4) | low);
            index += 3;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub fn is_exact_byte_count(size: &str) -> bool {
    let parts: Vec<_> = size.split_whitespace().collect();
    if parts.is_empty()
        || parts.len() > 2
        || (parts.len() == 2 && !parts[1].eq_ignore_ascii_case("B"))
    {
        return false;
    }
    let number = parts[0].replace(',', "");
    number.parse::<i64>().is_ok_and(|value| value >= 0)
}

pub fn parse_size_to_bytes(size: &str) -> i64 {
    let normalized = decode_html(size).trim().to_owned();
    let parts: Vec<_> = normalized.split_whitespace().collect();
    if is_exact_byte_count(&normalized) {
        return parts
            .first()
            .unwrap_or(&"0")
            .replace(',', "")
            .parse()
            .unwrap_or(-1);
    }
    let Some(number) = parts
        .first()
        .and_then(|part| part.replace(',', "").parse::<f64>().ok())
    else {
        return -1;
    };
    if !number.is_finite() || number < 0.0 {
        return -1;
    }
    let multiplier = match parts
        .get(1)
        .map(|part| part.to_ascii_uppercase())
        .as_deref()
    {
        None | Some("B") => 1.0,
        Some("KIB") => 1024.0,
        Some("MIB") => 1024.0_f64.powi(2),
        Some("GIB") => 1024.0_f64.powi(3),
        Some("TIB") => 1024.0_f64.powi(4),
        Some("KB") => 1000.0,
        Some("MB") => 1000.0_f64.powi(2),
        Some("GB") => 1000.0_f64.powi(3),
        Some("TB") => 1000.0_f64.powi(4),
        Some(_) => return -1,
    };
    let result = (number * multiplier).round();
    // `i64::MAX as f64` is 2^63, which `as i64` saturates to instead of
    // overflowing; the C# checked cast returns -1 there.
    if result.is_finite() && result >= 0.0 && result < i64::MAX as f64 {
        result as i64
    } else {
        -1
    }
}

fn combine_cloud_path(parent: &str, name: &str) -> String {
    let safe = name.replace(['\\', '/'], "_").trim().to_owned();
    format!(
        "{}/{}",
        parent.trim_end_matches('/'),
        escape_component(&safe)
    )
}

fn escape_component(value: &str) -> String {
    let mut output = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            output.push(char::from(byte));
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}

fn folder_name(uri: &Url, fallback: &str) -> String {
    let segment = uri
        .path()
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default();
    let name = decode_uri_path(segment);
    if name.trim().is_empty() {
        fallback.to_owned()
    } else {
        name
    }
}

fn normalize_index_root(source: &Url) -> Url {
    let mut root = source.clone();
    root.set_fragment(None);
    if root.path().to_ascii_lowercase().ends_with("/index.html") {
        let path = root.path()[..root.path().len() - "index.html".len()].to_owned();
        root.set_path(&path);
    } else if !root.path().ends_with('/') {
        root.set_path(&format!("{}/", root.path()));
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attribute_lookup_matches_exact_names_only() {
        let link = r#"<a data-href="wrong" href="right">x</a>"#;
        assert_eq!(first_attribute(link, "href").as_deref(), Some("right"));
        let img = r#"<img data-alt="file" alt="folder">"#;
        assert_eq!(first_attribute(img, "alt").as_deref(), Some("folder"));
        assert_eq!(
            first_attribute(r#"<a HREF='upper'>x</a>"#, "href").as_deref(),
            Some("upper")
        );
    }

    #[test]
    fn html_entities_cover_numeric_and_named_forms() {
        assert_eq!(decode_html("&#65;&#x42;&copy;&apos;"), "AB©'");
        assert_eq!(
            decode_html("a &amp; b &unknown; c & d"),
            "a & b &unknown; c & d"
        );
        assert_eq!(decode_html("&lt;tag&gt;"), "<tag>");
    }

    #[test]
    fn bare_ampersand_does_not_swallow_the_next_entity() {
        assert_eq!(decode_html("&&amp;"), "&&");
    }

    #[test]
    fn anchor_text_stops_at_a_real_closing_anchor() {
        let (href, name) = first_link(r#"<a href="f.bin"><abbr title="t">foo</abbr>bar</a>"#);
        assert_eq!(href, "f.bin");
        assert_eq!(name, "foobar");
    }

    #[test]
    fn unquoted_href_keeps_its_trailing_slash() {
        let (href, _) = first_link("<a href=sub/>sub</a>");
        assert_eq!(href, "sub/");
    }

    #[test]
    fn element_bounds_respect_quoted_gt_and_omitted_end_tags() {
        assert_eq!(
            elements_by_tag(r#"<td title="a>b">value</td>"#, "td"),
            ["value"]
        );
        let rows = parse_rows(
            r#"<table><tr><td><img alt="file"></td><td><a href="f.bin">f</a></td><td>2026-01-01</td><td>1 KB</td></tr>"#,
            IndexKind::H5Ai,
        )
        .unwrap_or_else(|| panic!("an unclosed table should still parse"));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].href, "f.bin");
    }

    #[test]
    fn index_dates_accept_common_formats() {
        for value in [
            "2026-01-02",
            "2026-01-02 03:04:05",
            "01/02/2026 03:04:05",
            "02.01.2026 03:04:05",
            "2026/01/02 03:04",
        ] {
            assert_ne!(parse_index_date(value), min_datetime(), "format {value}");
        }
        assert_eq!(parse_index_date("not a date"), min_datetime());
    }

    #[test]
    fn visited_key_includes_port_and_unescapes_path() {
        let mut visited = HashSet::new();
        let first = Url::parse("http://host.example:8080/a%20b/").unwrap_or_else(|e| panic!("{e}"));
        register_page(&first, &mut visited, 10).unwrap_or_else(|e| panic!("{e}"));
        // Same page on another port is a different page, not a loop.
        let other_port =
            Url::parse("http://host.example:9090/a%20b/").unwrap_or_else(|e| panic!("{e}"));
        register_page(&other_port, &mut visited, 10).unwrap_or_else(|e| panic!("{e}"));
        // Explicit default port collides with the implicit one.
        let mut visited_default = HashSet::new();
        let implicit = Url::parse("https://host.example/x/").unwrap_or_else(|e| panic!("{e}"));
        register_page(&implicit, &mut visited_default, 10).unwrap_or_else(|e| panic!("{e}"));
        let explicit = Url::parse("https://host.example:443/x/").unwrap_or_else(|e| panic!("{e}"));
        assert!(register_page(&explicit, &mut visited_default, 10).is_err());
    }

    #[test]
    fn register_page_enforces_maximum_pages() {
        let mut visited = HashSet::new();
        let first = Url::parse("https://host.example/a/").unwrap_or_else(|e| panic!("{e}"));
        register_page(&first, &mut visited, 1).unwrap_or_else(|e| panic!("{e}"));
        let second = Url::parse("https://host.example/b/").unwrap_or_else(|e| panic!("{e}"));
        let error = register_page(&second, &mut visited, 1)
            .err()
            .unwrap_or_else(|| panic!("second page should exceed the limit"));
        assert!(error.to_string().contains("safety limit"), "{error}");
    }

    #[test]
    fn h5ai_rows_require_explicit_file_or_folder_marker() {
        let html = "<table>\
            <tr><td><img alt=\"\"></td><td><a href=\"mystery.bin\">m</a></td><td>2026-01-01</td><td>1 KB</td></tr>\
            <tr><td><img alt=\"other\"></td><td><a href=\"other.bin\">o</a></td><td>2026-01-01</td><td>1 KB</td></tr>\
            <tr><td><img alt=\"file\"></td><td><a href=\"real.bin\">r</a></td><td>2026-01-01</td><td>1 KB</td></tr>\
            <tr><td><img alt=\"folder\"></td><td><a href=\"dir/\">d</a></td><td>2026-01-01</td><td>-</td></tr>\
            </table>";
        let rows = parse_rows(html, IndexKind::H5Ai).unwrap_or_else(|| panic!("rows"));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].kind, RowKind::File);
        assert_eq!(rows[1].kind, RowKind::Folder);
        assert!(parse_rows("<html>no table</html>", IndexKind::H5Ai).is_none());
    }

    #[test]
    fn trove_rows_come_only_from_list_tbody() {
        let html = "<table><tr><td><a href=\"decoy.bin\">decoy</a></td><td>1 KB</td><td>2026-01-01</td></tr></table>\
            <div id=\"list\"><table><tbody>\
            <tr><td><a href=\"real.bin\">real.bin</a></td><td>2 KB</td><td>2026-01-02</td></tr>\
            <tr><td><a href=\"sub/\">sub</a></td><td>-</td><td>2026-01-03</td></tr>\
            </tbody></table></div>";
        let rows = parse_rows(html, IndexKind::Trove).unwrap_or_else(|| panic!("rows"));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].href, "real.bin");
        assert_eq!(rows[0].kind, RowKind::File);
        assert_eq!(rows[1].kind, RowKind::Folder);
        // An #list element with no rows is a missing file list in C#
        // (SelectNodes returns null), not an empty folder.
        let empty = "<div id=\"list\"><table><tbody></tbody></table></div>";
        assert!(parse_rows(empty, IndexKind::Trove).is_none());
        assert!(parse_rows("<div id=\"other\"></div>", IndexKind::Trove).is_none());
    }

    #[test]
    fn escaped_traversal_is_rejected_after_each_decode() {
        let root = Url::parse("https://host.example/root/").unwrap_or_else(|e| panic!("{e}"));
        for value in [
            "https://host.example/root/%2e%2e/private.bin",
            "https://host.example/root/%252e%252e/private.bin",
            "https://host.example/root/sub%2f..%2fprivate.bin",
            "https://host.example/root/sub%5c..%5cprivate.bin",
        ] {
            let item = Url::parse(value).unwrap_or_else(|e| panic!("{e}"));
            assert!(!is_within_root(&root, &item), "{value}");
        }
    }
}
