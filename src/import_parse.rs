//! Pure parsers and normalization for bookmark import files.
//!
//! No database or network access lives here so every format quirk can be
//! covered by fast unit tests. Supported inputs:
//! - Netscape HTML (Chrome, Firefox, Safari bookmark exports and Pinboard HTML)
//! - Pocket CSV (5-column and legacy 6-column `cursor` shape)
//! - Raindrop CSV (full backup and single-collection exports)
//! - Pinboard JSON export
//! - linq JSON archive (`format: "linq-archive"`)

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, PrimitiveDateTime};

const MAX_TITLE_CHARS: usize = 1000;
const MAX_DESCRIPTION_CHARS: usize = 10_000;
const MAX_URL_CHARS: usize = 8192;
const MAX_TAG_CHARS: usize = 100;
const MAX_TAGS: usize = 100;
const MAX_LINK_LABEL_CHARS: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportFormat {
    NetscapeHtml,
    PocketCsv,
    RaindropCsv,
    PinboardJson,
    LinqJson,
}

impl ImportFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            ImportFormat::NetscapeHtml => "netscape_html",
            ImportFormat::PocketCsv => "pocket_csv",
            ImportFormat::RaindropCsv => "raindrop_csv",
            ImportFormat::PinboardJson => "pinboard_json",
            ImportFormat::LinqJson => "linq_json",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ParsedLink {
    pub url: String,
    pub label: Option<String>,
    pub icon: Option<String>,
    pub tags: Vec<String>,
    pub sort_order: i32,
}

#[derive(Debug, Clone, Default)]
pub struct ParsedBookmark {
    pub row_number: usize,
    pub title: String,
    pub raw_url: Option<String>,
    /// Normalized primary URL. Empty only for linq archive items with no links.
    pub url: String,
    pub description: Option<String>,
    /// Sanitized folder path joined with `/`; empty means the default folder.
    pub folder_path: String,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub item_type: Option<String>,
    pub tags: Vec<String>,
    pub links: Vec<ParsedLink>,
    pub added_at: Option<OffsetDateTime>,
    pub modified_at: Option<OffsetDateTime>,
    pub is_unread: bool,
    pub is_archived: bool,
    pub is_favorite: bool,
    pub is_reading_list: bool,
    pub error: Option<String>,
}

#[derive(Debug)]
pub struct ParseOutcome {
    pub format: ImportFormat,
    pub rows: Vec<ParsedBookmark>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    EmptyFile,
    UnsupportedFormat(String),
    Invalid(String),
    TooManyItems(usize),
}

impl ParseError {
    pub fn code(&self) -> &'static str {
        match self {
            ParseError::EmptyFile => "empty_file",
            ParseError::UnsupportedFormat(_) => "unsupported_format",
            ParseError::Invalid(_) => "parse_failed",
            ParseError::TooManyItems(_) => "too_many_items",
        }
    }
    pub fn message(&self) -> String {
        match self {
            ParseError::EmptyFile => "the file is empty".into(),
            ParseError::UnsupportedFormat(detail) => {
                if detail.is_empty() {
                    "unrecognized import format".into()
                } else {
                    detail.clone()
                }
            }
            ParseError::Invalid(detail) => detail.clone(),
            ParseError::TooManyItems(max) => {
                format!("the file has more than {max} bookmark rows")
            }
        }
    }
}

pub fn clip_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect()
    }
}

pub fn escape_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

pub fn decode_html_entities(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp + 1..];
        let Some(semi) = tail.find(';').filter(|i| *i <= 12) else {
            out.push('&');
            rest = tail;
            continue;
        };
        let entity = &tail[..semi];
        let decoded = match entity {
            "amp" | "AMP" => Some('&'),
            "lt" | "LT" => Some('<'),
            "gt" | "GT" => Some('>'),
            "quot" | "QUOT" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            "ndash" => Some('–'),
            "mdash" => Some('—'),
            "hellip" => Some('…'),
            "lsquo" => Some('‘'),
            "rsquo" => Some('’'),
            "ldquo" => Some('“'),
            "rdquo" => Some('”'),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => {
                entity[1..].parse::<u32>().ok().and_then(char::from_u32)
            }
            _ => None,
        };
        if let Some(c) = decoded {
            out.push(c);
            rest = &tail[semi + 1..];
        } else {
            out.push('&');
            rest = &rest[amp + 1..];
        }
    }
    out.push_str(rest);
    out
}

fn clean_title(raw: &str) -> String {
    let decoded = decode_html_entities(raw);
    let collapsed = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    clip_chars(collapsed.trim(), MAX_TITLE_CHARS)
}

fn clean_description(raw: &str) -> Option<String> {
    let decoded = decode_html_entities(raw);
    let normalized = decoded.replace("\r\n", "\n").replace('\r', "\n");
    let trimmed = normalized.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(clip_chars(trimmed, MAX_DESCRIPTION_CHARS))
}

pub fn clean_tags<I: IntoIterator<Item = String>>(iter: I) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw in iter {
        let decoded = decode_html_entities(&raw);
        let tag = clip_chars(decoded.trim(), MAX_TAG_CHARS);
        if tag.is_empty() {
            continue;
        }
        if seen.insert(tag.clone()) {
            out.push(tag);
            if out.len() >= MAX_TAGS {
                break;
            }
        }
    }
    out
}

/// Validate and normalize an imported URL. Only http(s) bookmarks are kept;
/// browser bookmarklets (`javascript:`), `place:` queries and other schemes
/// are reported as row errors instead of being mangled by scheme defaulting.
pub fn validate_import_url(raw: &str) -> Result<String, &'static str> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("url required");
    }
    if s.chars().count() > MAX_URL_CHARS {
        return Err("url too long");
    }
    let normalized = crate::api::normalize_url(s);
    let parsed = url::Url::parse(&normalized).map_err(|_| "invalid url")?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("unsupported url scheme");
    }
    if parsed.host_str().is_none() {
        return Err("invalid url");
    }
    if normalized.len() > MAX_URL_CHARS {
        return Err("url too long");
    }
    Ok(normalized)
}

/// Canonical key used only for duplicate detection. Catches scheme/host case,
/// default ports, fragments and trailing slash differences while keeping the
/// stored URL untouched.
pub fn dedupe_url_key(url: &str) -> String {
    let normalized = crate::api::normalize_url(url);
    let Ok(mut parsed) = url::Url::parse(&normalized) else {
        return normalized.to_ascii_lowercase();
    };
    parsed.set_fragment(None);
    let path = parsed.path().trim_end_matches('/').to_string();
    let path = if path.is_empty() { "/" } else { path.as_str() };
    parsed.set_path(path);
    // The url crate lowercases scheme and host for special schemes on parse,
    // and omits default ports. Serializing gives a stable comparable form.
    parsed.to_string()
}

pub fn sanitize_folder_path(segments: &[String]) -> Vec<String> {
    let max_depth = crate::folders::MAX_DEPTH as usize;
    let mut out = Vec::new();
    for raw in segments {
        let decoded = decode_html_entities(raw);
        let cleaned: String = decoded
            .chars()
            .map(|c| if c == '/' || c.is_control() { ' ' } else { c })
            .collect();
        let mut s = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
        if s.is_empty() {
            s = "Untitled folder".into();
        }
        s = clip_chars(&s, crate::folders::MAX_NAME_LEN);
        out.push(s);
        if out.len() >= max_depth {
            break;
        }
    }
    out
}

pub fn folder_path_string(segments: &[String]) -> String {
    sanitize_folder_path(segments).join("/")
}

fn parse_unix_seconds(raw: &str) -> Result<Option<OffsetDateTime>, &'static str> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let secs: i64 = s.parse().map_err(|_| "invalid date")?;
    if !(0..=253_402_300_799).contains(&secs) {
        return Err("invalid date");
    }
    OffsetDateTime::from_unix_timestamp(secs)
        .map(Some)
        .map_err(|_| "invalid date")
}

fn parse_datetime(raw: &str) -> Result<Option<OffsetDateTime>, &'static str> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(None);
    }
    if let Ok(dt) = OffsetDateTime::parse(s, &Rfc3339) {
        return Ok(Some(dt));
    }
    // Some tools omit the timezone on otherwise ISO 8601 timestamps.
    let naive_fmt = time::format_description::parse_borrowed::<2>(
        "[year]-[month]-[day]T[hour]:[minute]:[second]",
    )
    .map_err(|_| "invalid date")?;
    if let Ok(naive) = PrimitiveDateTime::parse(s, &naive_fmt) {
        return Ok(Some(naive.assume_utc()));
    }
    let frac_fmt = time::format_description::parse_borrowed::<2>(
        "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond]",
    )
    .map_err(|_| "invalid date")?;
    if let Ok(naive) = PrimitiveDateTime::parse(s, &frac_fmt) {
        return Ok(Some(naive.assume_utc()));
    }
    Err("invalid date")
}

fn fallback_title(url: &str) -> String {
    if let Ok(parsed) = url::Url::parse(url) {
        if let Some(host) = parsed.host_str() {
            let host = host.trim_start_matches("www.");
            if !host.is_empty() {
                return clip_chars(host, MAX_TITLE_CHARS);
            }
        }
    }
    "Untitled".to_string()
}

fn finish_common(mut row: ParsedBookmark) -> ParsedBookmark {
    row.title = clean_title(&row.title);
    if row.title.is_empty() {
        row.title = fallback_title(&row.url);
    }
    row.description = row.description.as_deref().and_then(clean_description);
    row.tags = clean_tags(std::mem::take(&mut row.tags));
    // De-duplicate link URLs within an item while preserving order.
    let mut seen = HashSet::new();
    let mut links = Vec::new();
    for (idx, mut link) in row.links.into_iter().enumerate() {
        if !seen.insert(link.url.clone()) {
            continue;
        }
        link.label = link
            .label
            .as_deref()
            .map(clean_title)
            .filter(|s| !s.is_empty())
            .map(|s| clip_chars(&s, MAX_LINK_LABEL_CHARS));
        link.icon = link
            .icon
            .as_deref()
            .map(clean_title)
            .filter(|s| !s.is_empty());
        link.tags = clean_tags(link.tags);
        link.sort_order = idx as i32;
        links.push(link);
    }
    row.links = links;
    row
}

fn finish_single(mut row: ParsedBookmark, raw_href: Option<&str>) -> ParsedBookmark {
    let raw = raw_href
        .map(|s| decode_html_entities(s.trim()))
        .filter(|s| !s.is_empty());
    row.raw_url = raw.clone();
    match raw {
        None => {
            if row.error.is_none() {
                row.error = Some("url required".into());
            }
        }
        Some(raw) => match validate_import_url(&raw) {
            Ok(url) => {
                row.url = url.clone();
                row.links = vec![ParsedLink {
                    url,
                    label: None,
                    icon: None,
                    tags: Vec::new(),
                    sort_order: 0,
                }];
            }
            Err(reason) => {
                if row.error.is_none() {
                    row.error = Some(reason.into());
                }
            }
        },
    }
    if row.error.is_some() {
        row.links.clear();
        row.url.clear();
    }
    finish_common(row)
}

fn finish_archive(mut row: ParsedBookmark) -> ParsedBookmark {
    let mut links = Vec::new();
    for (idx, link) in row.links.into_iter().enumerate() {
        let raw = decode_html_entities(link.url.trim());
        match validate_import_url(&raw) {
            Ok(url) => links.push(ParsedLink {
                url,
                label: link.label,
                icon: link.icon,
                tags: link.tags,
                sort_order: idx as i32,
            }),
            Err(reason) => {
                if row.error.is_none() {
                    row.error = Some(format!("link {}: {reason}", idx + 1));
                }
            }
        }
    }
    if row.error.is_some() {
        links.clear();
    }
    row.links = links;
    row.url = row.links.first().map(|l| l.url.clone()).unwrap_or_default();
    finish_common(row)
}

// ---------------- CSV (RFC 4180) ----------------

#[derive(Debug, Clone)]
struct CsvRecord {
    #[allow(dead_code)]
    line: usize,
    fields: Vec<String>,
}

fn parse_csv_records(input: &str) -> Result<Vec<CsvRecord>, ParseError> {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut records = Vec::new();
    let mut chars = input.chars().peekable();
    let mut line = 1usize;
    let mut row_line = 1usize;
    let mut field = String::new();
    let mut fields: Vec<String> = Vec::new();
    let mut in_quotes = false;
    let mut at_field_start = true;
    let mut had_any = false;

    fn push_record(
        records: &mut Vec<CsvRecord>,
        row_line: usize,
        fields: &mut Vec<String>,
        field: &mut String,
        had_any: bool,
        blank: bool,
    ) {
        if !blank {
            fields.push(std::mem::take(field));
            records.push(CsvRecord {
                line: row_line,
                fields: std::mem::take(fields),
            });
        } else {
            field.clear();
            fields.clear();
        }
        let _ = had_any;
    }

    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else if c == '\r' {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                line += 1;
                field.push('\n');
            } else if c == '\n' {
                line += 1;
                field.push('\n');
            } else {
                field.push(c);
            }
            had_any = true;
            continue;
        }
        match c {
            '"' if field.is_empty() && at_field_start => {
                in_quotes = true;
                at_field_start = false;
                had_any = true;
            }
            ',' => {
                fields.push(std::mem::take(&mut field));
                at_field_start = true;
                had_any = true;
            }
            '\r' | '\n' => {
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                let blank = field.is_empty() && fields.is_empty() && !had_any;
                push_record(
                    &mut records,
                    row_line,
                    &mut fields,
                    &mut field,
                    had_any,
                    blank,
                );
                line += 1;
                row_line = line;
                at_field_start = true;
                had_any = false;
            }
            _ => {
                field.push(c);
                at_field_start = false;
                had_any = true;
            }
        }
    }
    if in_quotes {
        return Err(ParseError::Invalid(
            "unterminated quoted field in CSV".into(),
        ));
    }
    let blank = field.is_empty() && fields.is_empty() && !had_any;
    if !blank {
        fields.push(field);
        records.push(CsvRecord {
            line: row_line,
            fields,
        });
    }
    Ok(records)
}

fn header_map(fields: &[String]) -> HashMap<String, usize> {
    let mut map = HashMap::new();
    for (i, f) in fields.iter().enumerate() {
        let key = f.trim().trim_start_matches('\u{feff}').to_ascii_lowercase();
        if !key.is_empty() {
            map.entry(key).or_insert(i);
        }
    }
    map
}

fn field<'a>(rec: &'a CsvRecord, map: &HashMap<String, usize>, name: &str) -> &'a str {
    map.get(name)
        .and_then(|i| rec.fields.get(*i))
        .map(|s| s.as_str())
        .unwrap_or("")
}

fn csv_row_shape_error(rec: &CsvRecord, header_len: usize) -> Option<String> {
    if rec.fields.len() > header_len
        && rec.fields[header_len..]
            .iter()
            .any(|s| !s.trim().is_empty())
    {
        return Some("unexpected extra columns".into());
    }
    None
}

fn split_pocket_tags(raw: &str) -> Vec<String> {
    if raw.contains('|') {
        raw.split('|').map(|s| s.to_string()).collect()
    } else {
        raw.split(',').map(|s| s.to_string()).collect()
    }
}

fn parse_pocket_csv(text: &str, max_items: usize) -> Result<Vec<ParsedBookmark>, ParseError> {
    let records = parse_csv_records(text)?;
    let Some(header_rec) = records.first() else {
        return Err(ParseError::EmptyFile);
    };
    let map = header_map(&header_rec.fields);
    if !map.contains_key("url")
        || !(map.contains_key("time_added")
            || map.contains_key("status")
            || map.contains_key("tags"))
    {
        return Err(ParseError::UnsupportedFormat(
            "CSV header does not match Pocket, Raindrop or linq formats".into(),
        ));
    }
    let header_len = header_rec.fields.len();
    let mut rows = Vec::new();
    for rec in records.iter().skip(1) {
        let row_number = rows.len() + 1;
        if row_number > max_items {
            return Err(ParseError::TooManyItems(max_items));
        }
        let mut row = ParsedBookmark {
            row_number,
            ..Default::default()
        };
        if rec.fields.len() < header_len && field(rec, &map, "url").trim().is_empty() {
            // Missing trailing cells are tolerated; missing url is reported below.
        }
        row.error = csv_row_shape_error(rec, header_len);
        row.title = field(rec, &map, "title").to_string();
        row.tags = clean_tags(split_pocket_tags(field(rec, &map, "tags")));
        let status = field(rec, &map, "status").trim().to_ascii_lowercase();
        match status.as_str() {
            "archive" | "archived" => {
                row.is_archived = true;
                row.is_unread = false;
            }
            "unread" => {
                row.is_unread = true;
                row.is_archived = false;
            }
            _ => {}
        }
        match parse_unix_seconds(field(rec, &map, "time_added")) {
            Ok(ts) => row.added_at = ts,
            Err(reason) => {
                if row.error.is_none() {
                    row.error = Some(reason.into());
                }
            }
        }
        let href = field(rec, &map, "url");
        rows.push(finish_single(row, Some(href)));
    }
    Ok(rows)
}

fn parse_raindrop_folder(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("unsorted") {
        return String::new();
    }
    let segments: Vec<String> = t
        .split('/')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    folder_path_string(&segments)
}

fn parse_raindrop_csv(text: &str, max_items: usize) -> Result<Vec<ParsedBookmark>, ParseError> {
    let records = parse_csv_records(text)?;
    let Some(header_rec) = records.first() else {
        return Err(ParseError::EmptyFile);
    };
    let map = header_map(&header_rec.fields);
    if !map.contains_key("url") {
        return Err(ParseError::UnsupportedFormat(
            "CSV header has no url column".into(),
        ));
    }
    let header_len = header_rec.fields.len();
    let mut rows = Vec::new();
    for rec in records.iter().skip(1) {
        let row_number = rows.len() + 1;
        if row_number > max_items {
            return Err(ParseError::TooManyItems(max_items));
        }
        let mut row = ParsedBookmark {
            row_number,
            ..Default::default()
        };
        row.error = csv_row_shape_error(rec, header_len);
        row.title = field(rec, &map, "title").to_string();
        let note = field(rec, &map, "note").trim().to_string();
        let excerpt = field(rec, &map, "excerpt").trim().to_string();
        row.description = match (note.is_empty(), excerpt.is_empty()) {
            (false, false) if note == excerpt => Some(note),
            (false, false) => Some(format!("{note}\n\n{excerpt}")),
            (false, true) => Some(note),
            (true, false) => Some(excerpt),
            (true, true) => None,
        };
        row.tags = clean_tags(field(rec, &map, "tags").split(',').map(|s| s.to_string()));
        row.folder_path = parse_raindrop_folder(field(rec, &map, "folder"));
        let fav = field(rec, &map, "favorite").trim().to_ascii_lowercase();
        row.is_favorite = matches!(fav.as_str(), "true" | "1" | "yes");
        match parse_datetime(field(rec, &map, "created")) {
            Ok(ts) => row.added_at = ts,
            Err(reason) => {
                if row.error.is_none() {
                    row.error = Some(reason.into());
                }
            }
        }
        let href = field(rec, &map, "url");
        rows.push(finish_single(row, Some(href)));
    }
    Ok(rows)
}

// ---------------- Pinboard JSON / linq archive ----------------

fn json_string_field<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    match v.get(key) {
        Some(Value::String(s)) => Some(s.as_str()),
        _ => None,
    }
}

fn split_tags_value(v: Option<&Value>, by_whitespace: bool) -> Vec<String> {
    match v {
        Some(Value::String(s)) => {
            if by_whitespace {
                s.split_whitespace().map(|x| x.to_string()).collect()
            } else {
                s.split(',').map(|x| x.to_string()).collect()
            }
        }
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|x| x.as_str().map(|s| s.to_string()))
            .collect(),
        _ => Vec::new(),
    }
}

fn parse_pinboard_json(data: &[u8], max_items: usize) -> Result<Vec<ParsedBookmark>, ParseError> {
    let value: Value =
        serde_json::from_slice(data).map_err(|_| ParseError::Invalid("invalid JSON".into()))?;
    let arr = value.as_array().ok_or_else(|| {
        ParseError::UnsupportedFormat("JSON is not a Pinboard bookmark array".into())
    })?;
    let mut rows = Vec::new();
    for (idx, item) in arr.iter().enumerate() {
        let row_number = idx + 1;
        if row_number > max_items {
            return Err(ParseError::TooManyItems(max_items));
        }
        let mut row = ParsedBookmark {
            row_number,
            ..Default::default()
        };
        if !item.is_object() {
            row.error = Some("row is not an object".into());
            rows.push(finish_common(row));
            continue;
        }
        row.title = json_string_field(item, "description")
            .unwrap_or("")
            .to_string();
        row.description = json_string_field(item, "extended").map(|s| s.to_string());
        row.tags = clean_tags(split_tags_value(item.get("tags"), true));
        let toread = json_string_field(item, "toread")
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let toread_bool = item.get("toread").and_then(|v| v.as_bool());
        row.is_unread = toread_bool.unwrap_or(matches!(toread.as_str(), "yes" | "1" | "true"));
        let raw_time = json_string_field(item, "time").unwrap_or("");
        let raw_time = raw_time.split(',').next().unwrap_or(raw_time);
        match parse_datetime(raw_time) {
            Ok(ts) => row.added_at = ts,
            Err(reason) => row.error = Some(reason.into()),
        }
        let href = json_string_field(item, "href").or_else(|| json_string_field(item, "url"));
        rows.push(finish_single(row, href));
    }
    Ok(rows)
}

fn parse_archive_datetime(v: &Value, key: &str) -> Result<Option<OffsetDateTime>, &'static str> {
    match v.get(key) {
        Some(Value::String(s)) => parse_datetime(s),
        None | Some(Value::Null) => Ok(None),
        _ => Err("invalid date"),
    }
}

fn archive_folder_paths(folders: &[Value]) -> HashMap<String, String> {
    struct F {
        name: String,
        parent: Option<String>,
    }
    let mut map: HashMap<String, F> = HashMap::new();
    for f in folders {
        let Some(id) = json_string_field(f, "id") else {
            continue;
        };
        let name = json_string_field(f, "name").unwrap_or("").to_string();
        let parent = json_string_field(f, "parent_id").map(|s| s.to_string());
        map.insert(id.to_string(), F { name, parent });
    }
    let mut out = HashMap::new();
    for id in map.keys() {
        let mut names = Vec::new();
        let mut seen = HashSet::new();
        let mut cur = Some(id.clone());
        while let Some(cid) = cur {
            if !seen.insert(cid.clone()) {
                break;
            }
            let Some(node) = map.get(&cid) else { break };
            names.push(node.name.clone());
            cur = node.parent.clone();
        }
        names.reverse();
        out.insert(id.clone(), folder_path_string(&names));
    }
    out
}

fn parse_linq_json(value: &Value, max_items: usize) -> Result<Vec<ParsedBookmark>, ParseError> {
    let obj = value
        .as_object()
        .ok_or_else(|| ParseError::Invalid("invalid archive".into()))?;
    if obj.get("format").and_then(|v| v.as_str()) != Some("linq-archive") {
        return Err(ParseError::UnsupportedFormat(
            "JSON is not a linq archive".into(),
        ));
    }
    let version = obj.get("version").and_then(|v| v.as_i64()).unwrap_or(1);
    if version > 1 {
        return Err(ParseError::Invalid(format!(
            "archive version {version} is newer than supported version 1"
        )));
    }
    let folders = obj
        .get("folders")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let folder_paths = archive_folder_paths(&folders);
    let items = obj
        .get("items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut rows = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        let row_number = idx + 1;
        if row_number > max_items {
            return Err(ParseError::TooManyItems(max_items));
        }
        let mut row = ParsedBookmark {
            row_number,
            ..Default::default()
        };
        if !item.is_object() {
            row.error = Some("row is not an object".into());
            rows.push(finish_common(row));
            continue;
        }
        row.title = json_string_field(item, "title").unwrap_or("").to_string();
        row.description = json_string_field(item, "description").map(|s| s.to_string());
        row.icon = json_string_field(item, "icon").map(|s| s.to_string());
        row.color = json_string_field(item, "color").map(|s| s.to_string());
        row.item_type = json_string_field(item, "type").map(|s| s.to_string());
        row.tags = clean_tags(split_tags_value(item.get("tags"), false));
        row.is_favorite = item
            .get("is_favorite")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        row.is_unread = item
            .get("is_unread")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        row.is_archived = item
            .get("is_archived")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        row.is_reading_list = item
            .get("is_reading_list")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if let Some(fid) = json_string_field(item, "folder_id") {
            if let Some(p) = folder_paths.get(fid) {
                row.folder_path = p.clone();
            }
        }
        if row.folder_path.is_empty() {
            match item.get("folder_path") {
                Some(Value::String(s)) => {
                    row.folder_path = parse_raindrop_folder(s);
                }
                Some(Value::Array(arr)) => {
                    let segs: Vec<String> = arr
                        .iter()
                        .filter_map(|x| x.as_str().map(|s| s.to_string()))
                        .collect();
                    row.folder_path = folder_path_string(&segs);
                }
                _ => {}
            }
        }
        match parse_archive_datetime(item, "created_at") {
            Ok(ts) => row.added_at = ts,
            Err(reason) => row.error = Some(reason.into()),
        }
        match parse_archive_datetime(item, "updated_at") {
            Ok(ts) => row.modified_at = ts,
            Err(reason) => {
                if row.error.is_none() {
                    row.error = Some(reason.into());
                }
            }
        }
        let links = item.get("links").and_then(|v| v.as_array());
        if let Some(links) = links {
            for (li, l) in links.iter().enumerate() {
                let url = json_string_field(l, "url").unwrap_or("").to_string();
                let label = json_string_field(l, "label").map(|s| s.to_string());
                let icon = json_string_field(l, "icon").map(|s| s.to_string());
                let link_tags = split_tags_value(l.get("tags"), false);
                let sort_order = l
                    .get("sort_order")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(li as i64) as i32;
                row.links.push(ParsedLink {
                    url,
                    label,
                    icon,
                    tags: link_tags,
                    sort_order,
                });
            }
        }
        rows.push(finish_archive(row));
    }
    Ok(rows)
}

// ---------------- Netscape bookmark HTML ----------------

fn split_tag_name(inner: &str) -> (String, &str) {
    let s = inner.trim_start();
    let end = s
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(s.len());
    let (name, rest) = s.split_at(end);
    let name = name.trim_end_matches('/').to_string();
    (name, rest)
}

fn kept_html_attr(key: &str) -> bool {
    matches!(
        key,
        "href" | "add_date" | "last_modified" | "tags" | "toread" | "time_added" | "description"
    )
}

/// Parse attributes but only retain the small whitelist we use. In particular
/// Chrome/Firefox `ICON="data:image/png;base64,..."` values are scanned and
/// discarded, never allocated into a map for the whole file.
fn parse_html_attrs(rest: &str) -> Vec<(String, String)> {
    let b = rest.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        let ks = i;
        while i < b.len()
            && (b[i].is_ascii_alphanumeric() || b[i] == b'-' || b[i] == b':' || b[i] == b'_')
        {
            i += 1;
        }
        if i == ks {
            i += 1;
            continue;
        }
        let key = rest[ks..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() || b[i] != b'=' {
            continue;
        }
        i += 1;
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        let quote = b[i];
        let (vs, ve) = if quote == b'"' || quote == b'\'' {
            i += 1;
            let start = i;
            while i < b.len() && b[i] != quote {
                i += 1;
            }
            let end = i;
            if i < b.len() {
                i += 1;
            }
            (start, end)
        } else {
            let start = i;
            while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                i += 1;
            }
            (start, i)
        };
        if kept_html_attr(&key) {
            out.push((key, rest[vs..ve].trim().to_string()));
        }
    }
    out
}

fn attr_get<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

enum CaptureKind {
    H3,
    A,
    Dd,
}

struct Capture {
    kind: CaptureKind,
    attrs: Vec<(String, String)>,
    text: String,
}

enum HtmlEvent<'a> {
    Text(&'a str),
    Start {
        name: String,
        attrs: Vec<(String, String)>,
    },
    End {
        name: String,
    },
    Other,
}

struct HtmlScanner<'a> {
    html: &'a str,
    pos: usize,
}

impl<'a> HtmlScanner<'a> {
    fn new(html: &'a str) -> Self {
        Self { html, pos: 0 }
    }

    fn next(&mut self) -> Option<HtmlEvent<'a>> {
        if self.pos >= self.html.len() {
            return None;
        }
        let bytes = self.html.as_bytes();
        if bytes[self.pos] == b'<' {
            if self.html[self.pos..].starts_with("<!--") {
                self.pos += 4;
                if let Some(end) = self.html[self.pos..].find("-->") {
                    self.pos += end + 3;
                } else {
                    self.pos = self.html.len();
                }
                return Some(HtmlEvent::Other);
            }
            if self.pos + 1 < bytes.len()
                && (bytes[self.pos + 1] == b'!' || bytes[self.pos + 1] == b'?')
            {
                let mut i = self.pos + 1;
                while i < bytes.len() && bytes[i] != b'>' {
                    i += 1;
                }
                self.pos = (i + 1).min(self.html.len());
                return Some(HtmlEvent::Other);
            }
            let mut i = self.pos + 1;
            let mut quote = 0u8;
            while i < bytes.len() {
                let c = bytes[i];
                if quote != 0 {
                    if c == quote {
                        quote = 0;
                    }
                } else if c == b'"' || c == b'\'' {
                    quote = c;
                } else if c == b'>' {
                    break;
                }
                i += 1;
            }
            if i >= bytes.len() {
                self.pos = self.html.len();
                return None;
            }
            let inner = &self.html[self.pos + 1..i];
            self.pos = i + 1;
            let trimmed = inner.trim();
            if trimmed.is_empty() {
                return Some(HtmlEvent::Other);
            }
            if let Some(rest) = trimmed.strip_prefix('/') {
                let name = rest
                    .trim()
                    .split(|c: char| c.is_whitespace() || c == '/')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                return Some(HtmlEvent::End { name });
            }
            let (name, rest) = split_tag_name(trimmed);
            if name.is_empty() {
                return Some(HtmlEvent::Other);
            }
            let attrs = parse_html_attrs(rest);
            return Some(HtmlEvent::Start {
                name: name.to_ascii_lowercase(),
                attrs,
            });
        }
        let start = self.pos;
        let rel = self.html[start..]
            .find('<')
            .unwrap_or(self.html.len() - start);
        self.pos = start + rel;
        Some(HtmlEvent::Text(&self.html[start..self.pos]))
    }
}

fn parse_netscape_html(text: &str, max_items: usize) -> Result<Vec<ParsedBookmark>, ParseError> {
    let mut scanner = HtmlScanner::new(text.strip_prefix('\u{feff}').unwrap_or(text));
    let mut rows: Vec<ParsedBookmark> = Vec::new();
    let mut stack: Vec<Vec<String>> = Vec::new();
    let mut pending_folder: Option<String> = None;
    let mut capture: Option<Capture> = None;
    let mut last_bookmark: Option<usize> = None;

    fn finish_capture(
        capture: &mut Option<Capture>,
        stack: &[Vec<String>],
        pending_folder: &mut Option<String>,
        rows: &mut Vec<ParsedBookmark>,
        last_bookmark: &mut Option<usize>,
        max_items: usize,
        row_counter: &mut usize,
    ) -> Result<(), ParseError> {
        let Some(cap) = capture.take() else {
            return Ok(());
        };
        match cap.kind {
            CaptureKind::H3 => {
                let name = clean_title(&cap.text);
                if !name.is_empty() {
                    *pending_folder = Some(name);
                }
            }
            CaptureKind::Dd => {
                if let Some(idx) = *last_bookmark {
                    if let Some(row) = rows.get_mut(idx) {
                        if row.description.is_none() {
                            row.description = clean_description(&cap.text);
                        }
                    }
                }
            }
            CaptureKind::A => {
                *row_counter += 1;
                if *row_counter > max_items {
                    return Err(ParseError::TooManyItems(max_items));
                }
                let mut row = ParsedBookmark {
                    row_number: *row_counter,
                    title: cap.text,
                    folder_path: folder_path_string(
                        stack.last().map(|s| s.as_slice()).unwrap_or(&[]),
                    ),
                    ..Default::default()
                };
                if let Some(t) = attr_get(&cap.attrs, "tags") {
                    row.tags = t.split(',').map(|s| s.to_string()).collect();
                }
                if let Some(t) = attr_get(&cap.attrs, "toread") {
                    let v = t.trim().to_ascii_lowercase();
                    row.is_unread = matches!(v.as_str(), "1" | "yes" | "true");
                }
                // Old Pocket HTML exports used TIME_ADDED; the standard attr is ADD_DATE.
                let added =
                    attr_get(&cap.attrs, "add_date").or_else(|| attr_get(&cap.attrs, "time_added"));
                if let Some(raw) = added {
                    match parse_unix_seconds(raw) {
                        Ok(ts) => row.added_at = ts,
                        Err(reason) => row.error = Some(reason.into()),
                    }
                }
                if let Some(raw) = attr_get(&cap.attrs, "last_modified") {
                    match parse_unix_seconds(raw) {
                        Ok(ts) => row.modified_at = ts,
                        Err(reason) => {
                            if row.error.is_none() {
                                row.error = Some(reason.into());
                            }
                        }
                    }
                }
                let href = attr_get(&cap.attrs, "href");
                let row = finish_single(row, href);
                rows.push(row);
                *last_bookmark = Some(rows.len() - 1);
            }
        }
        Ok(())
    }

    let mut row_counter = 0usize;
    while let Some(ev) = scanner.next() {
        match ev {
            HtmlEvent::Text(t) => {
                if let Some(cap) = capture.as_mut() {
                    cap.text.push_str(t);
                }
            }
            HtmlEvent::End { name } => match name.as_str() {
                "h3" => {
                    finish_capture(
                        &mut capture,
                        &stack,
                        &mut pending_folder,
                        &mut rows,
                        &mut last_bookmark,
                        max_items,
                        &mut row_counter,
                    )?;
                }
                "a" => {
                    finish_capture(
                        &mut capture,
                        &stack,
                        &mut pending_folder,
                        &mut rows,
                        &mut last_bookmark,
                        max_items,
                        &mut row_counter,
                    )?;
                }
                "dd" => {
                    if matches!(capture.as_ref().map(|c| &c.kind), Some(CaptureKind::Dd)) {
                        finish_capture(
                            &mut capture,
                            &stack,
                            &mut pending_folder,
                            &mut rows,
                            &mut last_bookmark,
                            max_items,
                            &mut row_counter,
                        )?;
                    }
                }
                "dl" => {
                    finish_capture(
                        &mut capture,
                        &stack,
                        &mut pending_folder,
                        &mut rows,
                        &mut last_bookmark,
                        max_items,
                        &mut row_counter,
                    )?;
                    stack.pop();
                    pending_folder = None;
                }
                _ => {}
            },
            HtmlEvent::Start { name, attrs } => match name.as_str() {
                "dl" => {
                    finish_capture(
                        &mut capture,
                        &stack,
                        &mut pending_folder,
                        &mut rows,
                        &mut last_bookmark,
                        max_items,
                        &mut row_counter,
                    )?;
                    let mut path = stack.last().cloned().unwrap_or_default();
                    if let Some(folder) = pending_folder.take() {
                        path.push(folder);
                    }
                    stack.push(path);
                }
                "dt" | "hr" => {
                    if matches!(capture.as_ref().map(|c| &c.kind), Some(CaptureKind::Dd)) {
                        finish_capture(
                            &mut capture,
                            &stack,
                            &mut pending_folder,
                            &mut rows,
                            &mut last_bookmark,
                            max_items,
                            &mut row_counter,
                        )?;
                    }
                }
                "h3" => {
                    finish_capture(
                        &mut capture,
                        &stack,
                        &mut pending_folder,
                        &mut rows,
                        &mut last_bookmark,
                        max_items,
                        &mut row_counter,
                    )?;
                    pending_folder = None;
                    capture = Some(Capture {
                        kind: CaptureKind::H3,
                        attrs,
                        text: String::new(),
                    });
                }
                "a" => {
                    finish_capture(
                        &mut capture,
                        &stack,
                        &mut pending_folder,
                        &mut rows,
                        &mut last_bookmark,
                        max_items,
                        &mut row_counter,
                    )?;
                    capture = Some(Capture {
                        kind: CaptureKind::A,
                        attrs,
                        text: String::new(),
                    });
                }
                "dd" => {
                    finish_capture(
                        &mut capture,
                        &stack,
                        &mut pending_folder,
                        &mut rows,
                        &mut last_bookmark,
                        max_items,
                        &mut row_counter,
                    )?;
                    capture = Some(Capture {
                        kind: CaptureKind::Dd,
                        attrs: Vec::new(),
                        text: String::new(),
                    });
                }
                _ => {}
            },
            HtmlEvent::Other => {}
        }
    }
    finish_capture(
        &mut capture,
        &stack,
        &mut pending_folder,
        &mut rows,
        &mut last_bookmark,
        max_items,
        &mut row_counter,
    )?;
    Ok(rows)
}

// ---------------- detection / entry point ----------------

fn detect_csv_format(text: &str) -> Result<ImportFormat, ParseError> {
    let records = parse_csv_records(text)?;
    let Some(header_rec) = records.first() else {
        return Err(ParseError::EmptyFile);
    };
    let map = header_map(&header_rec.fields);
    if !map.contains_key("url") {
        return Err(ParseError::UnsupportedFormat(
            "CSV header has no url column".into(),
        ));
    }
    if map.contains_key("time_added") || (map.contains_key("status") && map.contains_key("title")) {
        return Ok(ImportFormat::PocketCsv);
    }
    if map.contains_key("excerpt")
        || map.contains_key("cover")
        || map.contains_key("highlights")
        || map.contains_key("folder")
        || map.contains_key("created")
        || map.contains_key("favorite")
    {
        return Ok(ImportFormat::RaindropCsv);
    }
    Err(ParseError::UnsupportedFormat(
        "CSV header does not match Pocket or Raindrop".into(),
    ))
}

pub fn detect_format(bytes: &[u8]) -> Result<ImportFormat, ParseError> {
    let data = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if data.iter().all(|b| b.is_ascii_whitespace()) {
        return Err(ParseError::EmptyFile);
    }
    if data.starts_with(b"PK\x03\x04") {
        return Err(ParseError::UnsupportedFormat(
            "ZIP exports are not supported directly; unzip the export and upload the HTML or CSV file inside".into(),
        ));
    }
    let text = String::from_utf8_lossy(data);
    let trimmed = text.trim_start();
    if trimmed.starts_with('<') {
        let head_lower = trimmed
            .chars()
            .take(4096)
            .collect::<String>()
            .to_ascii_lowercase();
        if head_lower.contains("netscape-bookmark-file-1")
            || (head_lower.contains("<dl")
                && head_lower.contains("<dt")
                && head_lower.contains("href"))
        {
            return Ok(ImportFormat::NetscapeHtml);
        }
        return Err(ParseError::UnsupportedFormat(
            "HTML file is not a Netscape bookmark export".into(),
        ));
    }
    if trimmed.starts_with('[') || trimmed.starts_with('{') {
        let value: Value =
            serde_json::from_slice(data).map_err(|_| ParseError::Invalid("invalid JSON".into()))?;
        return match &value {
            Value::Array(_) => Ok(ImportFormat::PinboardJson),
            Value::Object(obj)
                if obj.get("format").and_then(|v| v.as_str()) == Some("linq-archive") =>
            {
                Ok(ImportFormat::LinqJson)
            }
            _ => Err(ParseError::UnsupportedFormat(
                "JSON is not a Pinboard export or linq archive".into(),
            )),
        };
    }
    // Pocket HTML exports have a DOCTYPE; some old exports omit it.
    if text
        .to_ascii_lowercase()
        .contains("netscape-bookmark-file-1")
    {
        return Ok(ImportFormat::NetscapeHtml);
    }
    detect_csv_format(&text)
}

pub fn parse_import(bytes: &[u8], max_items: usize) -> Result<ParseOutcome, ParseError> {
    let data = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if data.iter().all(|b| b.is_ascii_whitespace()) {
        return Err(ParseError::EmptyFile);
    }
    let format = detect_format(data)?;
    let rows = match format {
        ImportFormat::NetscapeHtml => {
            let text = String::from_utf8_lossy(data);
            parse_netscape_html(&text, max_items)?
        }
        ImportFormat::PocketCsv => {
            let text = String::from_utf8_lossy(data);
            parse_pocket_csv(&text, max_items)?
        }
        ImportFormat::RaindropCsv => {
            let text = String::from_utf8_lossy(data);
            parse_raindrop_csv(&text, max_items)?
        }
        ImportFormat::PinboardJson => parse_pinboard_json(data, max_items)?,
        ImportFormat::LinqJson => {
            let value: Value = serde_json::from_slice(data)
                .map_err(|_| ParseError::Invalid("invalid JSON".into()))?;
            parse_linq_json(&value, max_items)?
        }
    };
    if rows.is_empty() {
        return Err(ParseError::Invalid("no bookmark rows found".into()));
    }
    Ok(ParseOutcome { format, rows })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_netscape() -> &'static str {
        r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<!-- This is an automatically generated file. -->
<META HTTP-EQUIV="Content-Type" CONTENT="text/html; charset=UTF-8">
<TITLE>Bookmarks</TITLE>
<H1>Bookmarks</H1>
<DL><p>
    <DT><H3 ADD_DATE="1698000000" PERSONAL_TOOLBAR_FOLDER="true">Bookmarks bar</H3>
    <DL><p>
        <DT><A HREF="https://example.com/?a=1&amp;b=2" ADD_DATE="1698000001" TAGS="alpha,beta" TOREAD="1" ICON="data:image/png;base64,AAAA">Example &amp; Co</A>
        <DD>First line
Second line
        <DT><A HREF="example.org/path" ADD_DATE="1698000002">No scheme</A>
        <DT><H3>Nested &lt;Folder&gt;</H3>
        <DL><p>
            <DT><A HREF="https://nested.example/x" ADD_DATE="1698000003">Nested</A>
        </DL><p>
    </DL><p>
    <DT><A HREF="https://top.example/" ADD_DATE="1698000004">Top</A>
</DL><p>"#
    }

    #[test]
    fn detects_all_formats_and_rejects_unknown() {
        assert_eq!(
            detect_format(sample_netscape().as_bytes()).unwrap(),
            ImportFormat::NetscapeHtml
        );
        assert_eq!(
            detect_format(b"title,url,time_added,tags,status\nT,https://x,1,a|b,unread\n").unwrap(),
            ImportFormat::PocketCsv
        );
        assert_eq!(
            detect_format(b"id,title,note,excerpt,url,folder,tags,created,cover,highlights,favorite\n1,T,n,e,https://x,,a,2024-01-01T00:00:00Z,,,false\n").unwrap(),
            ImportFormat::RaindropCsv
        );
        assert_eq!(
            detect_format(br#"[{"href":"https://x","description":"T","tags":"a"}]"#).unwrap(),
            ImportFormat::PinboardJson
        );
        assert_eq!(
            detect_format(br#"{"format":"linq-archive","version":1,"folders":[],"items":[]}"#)
                .unwrap(),
            ImportFormat::LinqJson
        );
        assert!(matches!(
            detect_format(b"just some text"),
            Err(ParseError::UnsupportedFormat(_))
        ));
        assert!(matches!(detect_format(b"   "), Err(ParseError::EmptyFile)));
        let zip = detect_format(b"PK\x03\x04rest").unwrap_err();
        assert_eq!(zip.code(), "unsupported_format");
        assert!(zip.message().contains("unzip"));
    }

    #[test]
    fn csv_parser_handles_quotes_newlines_crlf_and_bom() {
        let rows = parse_csv_records(
            "\u{feff}a,b,c\r\n\"x,1\",\"say \"\"hi\"\"\",\"line1\nline2\"\r\n,,\r\nlast,row,here",
        )
        .unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].fields, vec!["a", "b", "c"]);
        assert_eq!(rows[1].fields, vec!["x,1", "say \"hi\"", "line1\nline2"]);
        assert_eq!(rows[1].line, 2);
        assert_eq!(rows[2].fields, vec!["", "", ""]);
        assert_eq!(rows[3].fields, vec!["last", "row", "here"]);
        assert!(matches!(
            parse_csv_records("a,b\n\"unterminated,1\n"),
            Err(ParseError::Invalid(_))
        ));
    }

    #[test]
    fn pocket_csv_both_headers_tags_status_and_dates() {
        let five = b"title,url,time_added,tags,status\n\
\"Reading, review\",https://example.com/review,1709251200,research|reading,unread\n\
\"Renewal\",https://example.com/renewal,1709337600,,archive\n\
Bad,not a url,1709337600,tag,unread\n";
        let out = parse_import(five, 100).unwrap();
        assert_eq!(out.format, ImportFormat::PocketCsv);
        assert_eq!(out.rows.len(), 3);
        assert_eq!(out.rows[0].title, "Reading, review");
        assert_eq!(out.rows[0].tags, vec!["research", "reading"]);
        assert!(out.rows[0].is_unread && !out.rows[0].is_archived);
        assert_eq!(out.rows[1].title, "Renewal");
        assert!(out.rows[1].is_archived && !out.rows[1].is_unread);
        assert_eq!(out.rows[1].added_at.unwrap().unix_timestamp(), 1709337600);
        assert!(out.rows[2].error.is_some());
        assert!(out.rows[2].links.is_empty());

        let six = b"title,url,time_added,cursor,tags,status\n\
Six,https://six.example/a,1709251200,7187623980,one|two,unread\n";
        let out6 = parse_import(six, 100).unwrap();
        assert_eq!(out6.rows[0].tags, vec!["one", "two"]);
        assert!(out6.rows[0].is_unread);
    }

    #[test]
    fn raindrop_csv_keeps_notes_excerpt_folder_tags_date_favorite() {
        let csv = b"id,title,note,excerpt,url,folder,tags,created,cover,highlights,favorite\n\
42,Rust Book,\"My note\nwith newline\",\"Page excerpt, with comma\",https://doc.rust-lang.org/book/,Design / Fonts,\"rust, books\",2024-01-02T03:04:05.123Z,,,true\n\
43,Unsorted item,,,https://u.example/,,single,2024-01-03T00:00:00Z,,,false\n";
        let out = parse_import(csv, 100).unwrap();
        assert_eq!(out.format, ImportFormat::RaindropCsv);
        let r = &out.rows[0];
        assert_eq!(r.title, "Rust Book");
        assert_eq!(r.folder_path, "Design/Fonts");
        assert_eq!(r.tags, vec!["rust", "books"]);
        assert!(r.is_favorite);
        assert!(r
            .description
            .as_deref()
            .unwrap()
            .contains("My note\nwith newline"));
        assert!(r
            .description
            .as_deref()
            .unwrap()
            .contains("Page excerpt, with comma"));
        assert_eq!(r.added_at.unwrap().unix_timestamp(), 1704164645);
        assert_eq!(out.rows[1].folder_path, "");
        assert!(!out.rows[1].is_favorite);
    }

    #[test]
    fn pinboard_json_quirks() {
        let json = br#"[
          {"href":"https://example.com","description":"Example","extended":"Notes","time":"2024-01-01T00:00:00Z","shared":"yes","toread":"yes","tags":"foo bar"},
          {"href":"https://nodesc.com","description":false,"extended":"","time":"2024-06-15T12:00:00Z","shared":"no","toread":"no","tags":""},
          {"href":"www.no-scheme.com/a","description":"No scheme","time":"bad-date","toread":"no","tags":"x"}
        ]"#;
        let out = parse_import(json, 100).unwrap();
        assert_eq!(out.format, ImportFormat::PinboardJson);
        let a = &out.rows[0];
        assert_eq!(a.title, "Example");
        assert_eq!(a.description.as_deref(), Some("Notes"));
        assert_eq!(a.tags, vec!["foo", "bar"]);
        assert!(a.is_unread);
        assert_eq!(a.added_at.unwrap().unix_timestamp(), 1704067200);
        assert_eq!(out.rows[1].title, "nodesc.com");
        assert!(!out.rows[1].is_unread);
        assert_eq!(out.rows[2].raw_url.as_deref(), Some("www.no-scheme.com/a"));
        assert!(out.rows[2].error.is_some());
    }

    #[test]
    fn netscape_html_nested_folders_tags_descriptions_dates_and_errors() {
        let out = parse_import(sample_netscape().as_bytes(), 100).unwrap();
        assert_eq!(out.format, ImportFormat::NetscapeHtml);
        assert_eq!(out.rows.len(), 4);
        let r0 = &out.rows[0];
        assert_eq!(r0.title, "Example & Co");
        assert_eq!(r0.url, "https://example.com/?a=1&b=2");
        assert_eq!(r0.folder_path, "Bookmarks bar");
        assert_eq!(r0.tags, vec!["alpha", "beta"]);
        assert_eq!(r0.description.as_deref(), Some("First line\nSecond line"));
        assert!(r0.is_unread);
        assert_eq!(r0.added_at.unwrap().unix_timestamp(), 1698000001);
        let r1 = &out.rows[1];
        assert_eq!(r1.url, "https://example.org/path");
        assert_eq!(r1.title, "No scheme");
        assert_eq!(r1.folder_path, "Bookmarks bar");
        let r2 = &out.rows[2];
        assert_eq!(r2.folder_path, "Bookmarks bar/Nested <Folder>");
        assert_eq!(out.rows[3].folder_path, "");
        assert_eq!(out.rows[3].title, "Top");
    }

    #[test]
    fn netscape_html_keeps_large_icon_attr_out_of_attributes() {
        let html = "<!DOCTYPE NETSCAPE-Bookmark-file-1><DL><p><DT><A HREF=\"https://x.example\" ICON=\"data:image/png;base64,AAAA\" TAGS=\"a\">X</A></DL><p>";
        let out = parse_import(html.as_bytes(), 10).unwrap();
        assert_eq!(out.rows[0].tags, vec!["a"]);
    }

    #[test]
    fn netscape_html_handles_gt_inside_quoted_attribute_and_bom() {
        let html = "\u{feff}<!DOCTYPE NETSCAPE-Bookmark-file-1><DL><p><DT><H3>Folder</H3><DL><p><DT><A HREF=\"https://x.example/?q=a>b\" ADD_DATE=\"10\">Title</A></DL><p></DL><p>";
        let out = parse_import(html.as_bytes(), 10).unwrap();
        assert_eq!(out.rows[0].url, "https://x.example/?q=a>b");
        assert_eq!(out.rows[0].folder_path, "Folder");
    }

    #[test]
    fn netscape_html_missing_href_is_row_error() {
        let html = "<!DOCTYPE NETSCAPE-Bookmark-file-1><DL><p><DT><A ADD_DATE=\"1\">Broken</A><DT><A HREF=\"https://ok.example\">Good</A></DL><p>";
        let out = parse_import(html.as_bytes(), 10).unwrap();
        assert!(out.rows[0].error.is_some());
        assert!(out.rows[1].error.is_none());
    }

    #[test]
    fn linq_archive_roundtrip_fields_and_multiple_links() {
        let json = br##"{
          "format":"linq-archive","version":1,
          "folders":[{"id":"f1","name":"Media","parent_id":null},{"id":"f2","name":"Movies","parent_id":"f1"}],
          "items":[
            {"id":"i1","title":"Plex","description":"Core app","icon":"play","color":"#0a0a0a","type":"app",
             "folder_id":"f2","is_favorite":true,"is_unread":true,"is_archived":false,"is_reading_list":true,
             "tags":["media","infra"],
             "links":[{"url":"https://plex.example","label":"public","tags":["media"]},{"url":"192.168.1.2:32400","label":"lan","tags":[]}],
             "created_at":"2024-01-01T00:00:00Z","updated_at":"2024-02-01T00:00:00Z"},
            {"id":"i2","title":"Note item","description":"No links","folder_path":"Media/Notes","links":[]}
          ]
        }"##;
        let out = parse_import(json, 100).unwrap();
        assert_eq!(out.format, ImportFormat::LinqJson);
        let r = &out.rows[0];
        assert_eq!(r.title, "Plex");
        assert_eq!(r.folder_path, "Media/Movies");
        assert_eq!(r.tags, vec!["media", "infra"]);
        assert!(r.is_favorite && r.is_unread && !r.is_archived && r.is_reading_list);
        assert_eq!(r.links.len(), 2);
        assert_eq!(r.links[0].url, "https://plex.example");
        assert_eq!(r.links[0].label.as_deref(), Some("public"));
        assert_eq!(r.links[1].url, "http://192.168.1.2:32400");
        assert_eq!(r.added_at.unwrap().unix_timestamp(), 1704067200);
        assert_eq!(r.modified_at.unwrap().unix_timestamp(), 1706745600);
        let r2 = &out.rows[1];
        assert_eq!(r2.folder_path, "Media/Notes");
        assert!(r2.url.is_empty());
        assert!(r2.links.is_empty());
        assert!(r2.error.is_none());
    }

    #[test]
    fn url_validation_canonicalization_and_limits() {
        assert_eq!(
            validate_import_url("example.com/a").unwrap(),
            "https://example.com/a"
        );
        assert_eq!(
            validate_import_url("192.168.1.10:8080/x").unwrap(),
            "http://192.168.1.10:8080/x"
        );
        assert!(validate_import_url("javascript:alert(1)").is_err());
        assert!(validate_import_url("").is_err());
        assert_eq!(
            dedupe_url_key("HTTPS://Example.COM:443/a/?x=1#frag"),
            "https://example.com/a?x=1"
        );
        assert_eq!(
            dedupe_url_key("https://example.com/"),
            dedupe_url_key("https://example.com")
        );
        assert_eq!(
            folder_path_string(&[" A/B ".into(), "Sub".into(), "".into()]),
            "A B/Sub/Untitled folder"
        );
        let rows = parse_import(
            b"title,url,time_added,tags,status\nA,https://a.example,1,,unread\nB,https://b.example,2,,unread\n",
            1,
        );
        assert!(matches!(rows, Err(ParseError::TooManyItems(1))));
    }
}
