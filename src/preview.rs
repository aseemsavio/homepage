//! OpenGraph thumbnails for links, fetched server-side.
//!
//! This is deliberately an SSRF-sensitive path: the user supplies the URL, so
//! every hop is resolved here, checked against private/reserved ranges, pinned
//! to the checked address, size capped, and fetched without cookies. Nothing
//! here ever logs or labels a URL.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

const MAX_HTML: usize = 512 * 1024;
const MAX_IMAGE: usize = 2 * 1024 * 1024;
const MAX_FAVICON: usize = 256 * 1024;
const MAX_REDIRECTS: usize = 3;

pub struct Preview {
    pub image_url: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
}

pub struct ImageData {
    pub content_type: String,
    pub bytes: Vec<u8>,
}

pub struct PageMetadata {
    pub title: Option<String>,
    pub description: Option<String>,
    pub site_name: Option<String>,
    pub preview: Option<Preview>,
    pub favicon: Option<ImageData>,
}

/// True for addresses a server must not fetch on a user's behalf.
pub fn ip_is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => ipv4_is_private(v4),
        IpAddr::V6(v6) => ipv6_is_private(v6),
    }
}

fn ipv4_is_private(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    let u = u32::from_be_bytes(o);
    ip.is_loopback()
        || ip.is_private() // 10/8, 172.16/12, 192.168/16
        || ip.is_link_local() // 169.254/16, includes cloud metadata
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || o[0] == 0
        || (u & 0xFFC0_0000) == 0x6440_0000 // 100.64/10 carrier grade NAT
        || u >= 0xF000_0000
        || ip == Ipv4Addr::new(192, 0, 0, 0)
        || ip == Ipv4Addr::new(198, 18, 0, 0)
}

fn ipv6_is_private(ip: Ipv6Addr) -> bool {
    let seg = ip.segments();
    // IPv4-mapped (::ffff:a.b.c.d) is judged by the embedded address.
    if let Some(v4) = ip.to_ipv4_mapped() {
        return ipv4_is_private(v4);
    }
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (seg[0] & 0xfe00) == 0xfc00 // fc00::/7 unique local
        || (seg[0] & 0xffc0) == 0xfe80 // fe80::/10 link local
        || (seg[0] == 0x2001 && seg[1] == 0x0db8) // documentation
}

/// Resolve a host and return one address that is allowed to be fetched.
async fn checked_addr(
    host: &str,
    port: u16,
    allow_private: bool,
) -> Result<SocketAddr, &'static str> {
    let addrs = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| "dns")?;
    for a in addrs {
        if allow_private || !ip_is_private(a.ip()) {
            return Ok(a);
        }
    }
    Err("blocked address")
}

fn make_client(host: &str, addr: SocketAddr) -> Result<reqwest::Client, &'static str> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .connect_timeout(Duration::from_secs(3))
        .user_agent("linq-preview/0.1")
        // Pin the address we validated, so a second DNS answer cannot swap in
        // a private target between the check and the request.
        .resolve(host, addr)
        .build()
        .map_err(|_| "client")
}

async fn get_capped(
    start: &url::Url,
    allow_private: bool,
    cap: usize,
) -> Result<(String, Vec<u8>), &'static str> {
    let mut current = start.clone();
    for _ in 0..=MAX_REDIRECTS {
        match current.scheme() {
            "http" | "https" => {}
            _ => return Err("scheme"),
        }
        if !current.username().is_empty() || current.password().is_some() {
            return Err("credentials in url");
        }
        let host = current.host_str().ok_or("host")?.to_string();
        let port = current.port_or_known_default().ok_or("port")?;
        let addr = checked_addr(&host, port, allow_private).await?;
        let client = make_client(&host, addr)?;
        let mut resp = client
            .get(current.clone())
            .send()
            .await
            .map_err(|_| "fetch")?;
        if resp.status().is_redirection() {
            let loc = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or("redirect")?;
            current = current.join(loc).map_err(|_| "redirect target")?;
            continue;
        }
        if !resp.status().is_success() {
            return Err("status");
        }
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let mut buf: Vec<u8> = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|_| "read")? {
            if buf.len() + chunk.len() > cap {
                return Err("too large");
            }
            buf.extend_from_slice(&chunk);
        }
        return Ok((content_type, buf));
    }
    Err("too many redirects")
}

fn parse_attrs(tag: &str) -> Vec<(String, String)> {
    let b: Vec<char> = tag.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && (b[i].is_whitespace() || b[i] == '/' || b[i] == '<') {
            i += 1;
        }
        let ks = i;
        while i < b.len() && (b[i].is_alphanumeric() || b[i] == '-' || b[i] == ':' || b[i] == '_') {
            i += 1;
        }
        let key: String = b[ks..i].iter().collect::<String>().to_lowercase();
        while i < b.len() && b[i].is_whitespace() {
            i += 1;
        }
        if i >= b.len() || b[i] != '=' {
            // bare attribute or end of tag
            if key.is_empty() {
                i += 1;
            }
            continue;
        }
        i += 1;
        while i < b.len() && b[i].is_whitespace() {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        let quote = b[i];
        let val = if quote == '"' || quote == '\'' {
            i += 1;
            let vs = i;
            while i < b.len() && b[i] != quote {
                i += 1;
            }
            let v: String = b[vs..i].iter().collect();
            i += 1;
            v
        } else {
            let vs = i;
            while i < b.len() && !b[i].is_whitespace() && b[i] != '>' {
                i += 1;
            }
            b[vs..i].iter().collect()
        };
        if !key.is_empty() {
            out.push((key, val));
        }
    }
    out
}

/// Pull the first og:image (or Twitter fallback) out of an HTML document.
pub fn find_og_image(html: &str) -> Option<String> {
    const KEYS: [&str; 4] = [
        "og:image",
        "og:image:url",
        "twitter:image",
        "twitter:image:src",
    ];
    let lower = html.to_lowercase();
    let mut idx = 0usize;
    while let Some(rel) = lower[idx..].find("<meta") {
        let start = idx + rel;
        let end = match lower[start..].find('>') {
            Some(e) => (start + e).min(html.len()),
            None => html.len(),
        };
        // Byte offsets from the lowercased copy are only safe on ASCII; the
        // meta tag itself is ASCII so fall back to the original slice guard.
        if start >= html.len() || end > html.len() {
            break;
        }
        let tag = &html[start..end];
        let attrs = parse_attrs(tag);
        let key = attrs
            .iter()
            .find(|(k, _)| k == "property" || k == "name")
            .map(|(_, v)| v.trim().to_lowercase());
        if let Some(k) = key {
            if KEYS.contains(&k.as_str()) {
                if let Some((_, v)) = attrs.iter().find(|(a, _)| a == "content") {
                    let v = v.trim();
                    if !v.is_empty() {
                        return Some(v.to_string());
                    }
                }
            }
        }
        idx = end.max(start + 1);
    }
    None
}

fn find_ci(haystack: &str, needle: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || n.len() > h.len() {
        return None;
    }
    h.windows(n.len()).position(|w| {
        w.iter()
            .zip(n.iter())
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
    })
}

fn decode_html_entities(raw: &str) -> String {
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

fn clean_title(raw: &str) -> Option<String> {
    let decoded = decode_html_entities(raw);
    let collapsed = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let clipped: String = collapsed.chars().take(300).collect();
    Some(clipped.trim().to_string()).filter(|s| !s.is_empty())
}

fn find_meta_title(html: &str) -> Option<String> {
    let mut idx = 0usize;
    while let Some(rel) = find_ci(&html[idx..], "<meta") {
        let start = idx + rel;
        let end = match find_ci(&html[start..], ">") {
            Some(e) => (start + e).min(html.len()),
            None => html.len(),
        };
        if start >= html.len() || end > html.len() {
            break;
        }
        let tag = &html[start..end];
        let attrs = parse_attrs(tag);
        let key = attrs
            .iter()
            .find(|(k, _)| k == "property" || k == "name")
            .map(|(_, v)| v.trim().to_lowercase());
        if let Some(k) = key {
            if k == "og:title" || k == "twitter:title" {
                if let Some((_, v)) = attrs.iter().find(|(a, _)| a == "content") {
                    if let Some(title) = clean_title(v) {
                        return Some(title);
                    }
                }
            }
        }
        idx = end.max(start + 1);
    }
    None
}

fn find_html_title(html: &str) -> Option<String> {
    let start = find_ci(html, "<title")?;
    let open_end = find_ci(&html[start..], ">")? + start;
    let body_start = open_end + 1;
    let close = find_ci(&html[body_start..], "</title")? + body_start;
    clean_title(&html[body_start..close])
}

/// Extract a human page title: OpenGraph/Twitter title first, then `<title>`.
pub fn find_page_title(html: &str) -> Option<String> {
    find_meta_title(html).or_else(|| find_html_title(html))
}

fn clean_meta_text(raw: &str, max_chars: usize) -> Option<String> {
    let decoded = decode_html_entities(raw);
    let collapsed = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    Some(collapsed.chars().take(max_chars).collect::<String>())
}

fn find_meta_content(html: &str, keys: &[&str]) -> Option<String> {
    let mut idx = 0usize;
    while let Some(rel) = find_ci(&html[idx..], "<meta") {
        let start = idx + rel;
        let end = match find_ci(&html[start..], ">") {
            Some(e) => (start + e).min(html.len()),
            None => html.len(),
        };
        if start >= html.len() || end > html.len() {
            break;
        }
        let tag = &html[start..end];
        let attrs = parse_attrs(tag);
        let key = attrs
            .iter()
            .find(|(k, _)| k == "property" || k == "name")
            .map(|(_, v)| v.trim().to_lowercase());
        if let Some(k) = key {
            if keys.iter().any(|want| *want == k) {
                if let Some((_, v)) = attrs.iter().find(|(a, _)| a == "content") {
                    if let Some(cleaned) = clean_meta_text(v, 1000) {
                        return Some(cleaned);
                    }
                }
            }
        }
        idx = end.max(start + 1);
    }
    None
}

fn find_favicon_href(html: &str) -> Option<String> {
    let mut idx = 0usize;
    while let Some(rel) = find_ci(&html[idx..], "<link") {
        let start = idx + rel;
        let end = match find_ci(&html[start..], ">") {
            Some(e) => (start + e).min(html.len()),
            None => html.len(),
        };
        if start >= html.len() || end > html.len() {
            break;
        }
        let tag = &html[start..end];
        let attrs = parse_attrs(tag);
        let is_icon = attrs
            .iter()
            .find(|(k, _)| k == "rel")
            .map(|(_, v)| {
                v.to_ascii_lowercase()
                    .split_whitespace()
                    .any(|t| t == "icon" || t == "shortcut" || t == "apple-touch-icon")
            })
            .unwrap_or(false);
        if is_icon {
            if let Some((_, href)) = attrs.iter().find(|(k, _)| k == "href") {
                let href = decode_html_entities(href.trim());
                if !href.is_empty() && !href.starts_with("data:") {
                    return Some(href);
                }
            }
        }
        idx = end.max(start + 1);
    }
    None
}

fn favicon_type_ok(content_type: &str) -> bool {
    let ct = content_type.to_ascii_lowercase();
    [
        "image/x-icon",
        "image/vnd.microsoft.icon",
        "image/ico",
        "image/png",
        "image/jpeg",
        "image/webp",
        "image/gif",
    ]
    .iter()
    .any(|t| ct.starts_with(t))
}

/// Fetch page metadata for background enrichment: title, description, site
/// name, OpenGraph preview image and favicon. Uses the same guarded fetch path
/// as previews; optional sub-fetches (image/favicon) degrade to None instead
/// of failing the whole metadata result.
pub async fn fetch_metadata(
    page_url: &str,
    allow_private: bool,
) -> Result<PageMetadata, &'static str> {
    let url = url::Url::parse(page_url.trim()).map_err(|_| "invalid url")?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("credentials in url");
    }
    let (page_type, page) = get_capped(&url, allow_private, MAX_HTML).await?;
    if !page_type.to_ascii_lowercase().contains("html") {
        return Err("not html");
    }
    let html = String::from_utf8_lossy(&page);
    let title = find_page_title(&html);
    let description = find_meta_content(
        &html,
        &["og:description", "description", "twitter:description"],
    );
    let site_name = find_meta_content(&html, &["og:site_name"])
        .map(|s| s.chars().take(200).collect::<String>());

    let preview = match find_og_image(&html) {
        Some(raw) => match url.join(raw.trim()) {
            Ok(image_url) => match get_capped(&image_url, allow_private, MAX_IMAGE).await {
                Ok((content_type, bytes)) if image_type_ok(&content_type) => Some(Preview {
                    image_url: image_url.to_string(),
                    content_type,
                    bytes,
                }),
                _ => None,
            },
            Err(_) => None,
        },
        None => None,
    };

    let favicon = match find_favicon_href(&html) {
        Some(raw) => match url.join(raw.trim()) {
            Ok(icon_url) => match get_capped(&icon_url, allow_private, MAX_FAVICON).await {
                Ok((content_type, bytes)) if favicon_type_ok(&content_type) => Some(ImageData {
                    content_type,
                    bytes,
                }),
                _ => None,
            },
            Err(_) => None,
        },
        None => None,
    };

    Ok(PageMetadata {
        title,
        description,
        site_name,
        preview,
        favicon,
    })
}

/// Fetch a page's title over the same guarded, pinned, capped path as previews.
pub async fn fetch_page_title(page_url: &str, allow_private: bool) -> Result<String, &'static str> {
    let url = url::Url::parse(page_url.trim()).map_err(|_| "invalid url")?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("credentials in url");
    }
    let (content_type, body) = get_capped(&url, allow_private, MAX_HTML).await?;
    if !content_type.to_ascii_lowercase().contains("html") {
        return Err("not html");
    }
    let html = String::from_utf8_lossy(&body);
    find_page_title(&html).ok_or("no title")
}

fn image_type_ok(content_type: &str) -> bool {
    let ct = content_type.to_ascii_lowercase();
    // SVG is excluded on purpose: it can carry script, and only raster images
    // are useful as a thumbnail anyway.
    [
        "image/png",
        "image/jpeg",
        "image/webp",
        "image/gif",
        "image/avif",
    ]
    .iter()
    .any(|t| ct.starts_with(t))
}

pub async fn fetch_preview(page_url: &str, allow_private: bool) -> Result<Preview, &'static str> {
    let url = url::Url::parse(page_url.trim()).map_err(|_| "invalid url")?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("credentials in url");
    }
    let (page_type, page) = get_capped(&url, allow_private, MAX_HTML).await?;
    if !page_type.to_ascii_lowercase().contains("html") {
        return Err("not html");
    }
    let html = String::from_utf8_lossy(&page);
    let raw = find_og_image(&html).ok_or("no image")?;
    let image_url = url.join(raw.trim()).map_err(|_| "invalid image url")?;
    let (content_type, bytes) = get_capped(&image_url, allow_private, MAX_IMAGE).await?;
    if !image_type_ok(&content_type) {
        return Err("not an image");
    }
    Ok(Preview {
        image_url: image_url.to_string(),
        content_type,
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_ranges_are_blocked() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.9",
            "192.168.1.1",
            "169.254.169.254",
            "0.0.0.0",
            "100.64.0.1",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(ip_is_private(ip.parse().unwrap()), "{}", ip);
        }
        for ip in ["1.1.1.1", "93.184.216.34", "2606:4700:4700::1111"] {
            assert!(!ip_is_private(ip.parse().unwrap()), "{}", ip);
        }
    }

    #[test]
    fn og_image_is_extracted_in_both_attribute_orders() {
        let a = r#"<html><head><meta property="og:image" content="https://cdn.example/a.png"></head></html>"#;
        assert_eq!(
            find_og_image(a).as_deref(),
            Some("https://cdn.example/a.png")
        );
        let b = r#"<meta content='/img/b.jpg' property='og:image'/>"#;
        assert_eq!(find_og_image(b).as_deref(), Some("/img/b.jpg"));
        let c = r#"<meta name="twitter:image" content="https://cdn.example/c.png">"#;
        assert_eq!(
            find_og_image(c).as_deref(),
            Some("https://cdn.example/c.png")
        );
        assert_eq!(find_og_image("<html><body>none</body></html>"), None);
    }

    #[test]
    fn svg_is_not_served_as_a_preview() {
        assert!(!image_type_ok("image/svg+xml"));
        assert!(image_type_ok("image/png; charset=binary"));
        assert!(!image_type_ok("text/html"));
    }

    #[test]
    fn meta_description_site_name_and_favicon_extraction() {
        let html = r#"
            <html><head>
            <meta property="og:site_name" content="Example &amp; Co">
            <meta name="description" content="  A   plain description &amp; more ">
            <link rel="shortcut icon" href="/favicon.ico">
            </head></html>"#;
        assert_eq!(
            find_meta_content(html, &["og:description", "description"]).as_deref(),
            Some("A plain description & more")
        );
        assert_eq!(
            find_meta_content(html, &["og:site_name"]).as_deref(),
            Some("Example & Co")
        );
        assert_eq!(find_favicon_href(html).as_deref(), Some("/favicon.ico"));
        assert!(!favicon_type_ok("image/svg+xml"));
        assert!(favicon_type_ok("image/x-icon"));
    }

    #[test]
    fn page_titles_prefer_open_graph_and_decode_entities() {
        let html = r#"
            <html><head>
            <title>  Plain &amp; Simple   Page </title>
            <meta content="OG &quot;Title&quot;" property="og:title">
            </head></html>"#;
        assert_eq!(find_page_title(html).as_deref(), Some("OG \"Title\""));
        let plain = "<html><head><title>  A &amp; B\n  page </title></head></html>";
        assert_eq!(find_page_title(plain).as_deref(), Some("A & B page"));
        let twitter = r#"<meta name="twitter:title" content="Twitter &#39;title&#39;">"#;
        assert_eq!(find_page_title(twitter).as_deref(), Some("Twitter 'title'"));
        assert_eq!(find_page_title("<html><body>none</body></html>"), None);
        assert_eq!(
            find_page_title("<title>Fallback</title><meta property=\"og:title\" content=\"\">")
                .as_deref(),
            Some("Fallback")
        );
    }
}
