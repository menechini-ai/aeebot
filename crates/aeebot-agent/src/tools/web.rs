//! Web tools — keyless search (DuckDuckGo) and SSRF-protected fetch.
//!
//! Port of nanobot's `agent/tools/web.py`.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};
use tokio::net::lookup_host;
use tracing::debug;
use url::Url;

use super::base::{optional_i64, require_string, Tool, ToolEffect};

/// User-Agent header.
const USER_AGENT: &str =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_7_2) AppleWebKit/537.36 (KHTML, like Gecko)";

/// Max chars for fetched content.
const DEFAULT_MAX_CHARS: usize = 50_000;

/// Max search results.
const DEFAULT_MAX_RESULTS: usize = 5;

/// Max response body read by `web_fetch`.
const MAX_BODY_BYTES: usize = 2_000_000;

/// Max redirects followed by `web_fetch` (each hop is re-validated).
const MAX_REDIRECTS: usize = 5;

// ─────────────────────────────────────────────
// SSRF protection
// ─────────────────────────────────────────────

fn is_disallowed_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_unspecified()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // CGNAT 100.64/10
        || (o[0] == 192 && o[1] == 0 && o[2] == 2)
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
}

fn is_disallowed_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_disallowed_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_disallowed_v4(v4);
            }
            let s = v6.segments();
            v6.is_unspecified()
                || v6.is_loopback()
                || (s[0] & 0xfe00) == 0xfc00 // unique local
                || (s[0] & 0xffc0) == 0xfe80 // link local
                || (s[0] & 0xff00) == 0xff00 // multicast
        }
    }
}

/// Validate scheme/host, block loopback/private/link-local/metadata targets,
/// and return the validated addresses so the client can be pinned to them
/// (closing the DNS-rebinding window).
async fn resolve_public_target(url_str: &str) -> Result<(Url, Vec<SocketAddr>), String> {
    let parsed = Url::parse(url_str).map_err(|e| format!("URL validation failed: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(format!(
            "Only http/https allowed, got '{}'",
            parsed.scheme()
        ));
    }
    let host = parsed.host_str().ok_or("Missing domain")?.to_string();
    let lower = host.to_lowercase();
    if lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
    {
        return Err(format!("Blocked host '{host}' (private/local address)"));
    }
    let port = parsed.port_or_known_default().unwrap_or(80);
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = bare.parse::<IpAddr>() {
        if is_disallowed_ip(ip) {
            return Err(format!("Blocked host '{host}' (private/local address)"));
        }
        return Ok((parsed, vec![SocketAddr::new(ip, port)]));
    }
    let addrs: Vec<SocketAddr> = lookup_host((host.as_str(), port))
        .await
        .map_err(|e| format!("DNS resolution failed for {host}: {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("DNS resolution returned no addresses for {host}"));
    }
    if addrs.iter().any(|a| is_disallowed_ip(a.ip())) {
        return Err(format!(
            "Blocked host '{host}' (resolves to private/local address)"
        ));
    }
    Ok((parsed, addrs))
}

// ─────────────────────────────────────────────
// WebSearchTool (DuckDuckGo, no API key)
// ─────────────────────────────────────────────

/// Searches the web through DuckDuckGo's HTML endpoint. Needs no API key.
pub struct WebSearchTool {
    client: Client,
}

impl WebSearchTool {
    pub fn new() -> Self {
        Self {
            client: Client::builder()
                .user_agent(USER_AGENT)
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(15))
                .build()
                .unwrap_or_default(),
        }
    }
}

impl Default for WebSearchTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for WebSearchTool {
    fn name(&self) -> &str {
        "web_search"
    }

    fn effect(&self) -> ToolEffect {
        ToolEffect::ReadOnly
    }

    fn timeout_secs(&self) -> u64 {
        30
    }

    fn description(&self) -> &str {
        "Search the web using DuckDuckGo (no API key). Returns a numbered list of results with titles, URLs, and snippets."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "The search query"
                },
                "count": {
                    "type": "integer",
                    "description": "Number of results (1-10, default 5)",
                    "minimum": 1,
                    "maximum": 10
                }
            },
            "required": ["query"]
        })
    }

    async fn execute(&self, params: HashMap<String, Value>) -> anyhow::Result<String> {
        let query = require_string(&params, "query")?;
        let count = optional_i64(&params, "count").unwrap_or(DEFAULT_MAX_RESULTS as i64);
        let count = count.clamp(1, 10) as usize;

        debug!(query = %query, count = count, "searching web");

        let resp = self
            .client
            .get("https://html.duckduckgo.com/html/")
            .query(&[("q", query.as_str())])
            .send()
            .await
            .map_err(|e| anyhow::anyhow!("Search request failed: {e}"))?;
        if !resp.status().is_success() {
            anyhow::bail!("Search returned HTTP {}", resp.status());
        }
        let body = resp
            .text()
            .await
            .map_err(|e| anyhow::anyhow!("Failed to read search response: {e}"))?;

        let results = parse_ddg_results(&body, count);
        if results.is_empty() {
            return Ok("No results found.".into());
        }
        Ok(results
            .iter()
            .enumerate()
            .map(|(i, r)| format!("{}. {}\n   {}\n   {}", i + 1, r.title, r.url, r.snippet))
            .collect::<Vec<_>>()
            .join("\n\n"))
    }
}

struct SearchResult {
    title: String,
    url: String,
    snippet: String,
}

/// DuckDuckGo wraps result links as `//duckduckgo.com/l/?uddg=<encoded>`;
/// return the real destination.
fn unwrap_ddg_url(href: &str) -> String {
    let full = if href.starts_with("//") {
        format!("https:{href}")
    } else {
        href.to_string()
    };
    Url::parse(&full)
        .ok()
        .and_then(|u| {
            u.query_pairs()
                .find(|(k, _)| k == "uddg")
                .map(|(_, v)| v.into_owned())
        })
        .unwrap_or(full)
}

/// Value of `attr="..."` (or single-quoted) inside an opening tag.
fn tag_attr(tag: &str, attr: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let idx = lower.find(&format!("{attr}="))? + attr.len() + 1;
    let rest = &tag[idx..];
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let rest = &rest[1..];
    Some(rest[..rest.find(quote)?].to_string())
}

fn parse_ddg_results(html: &str, max: usize) -> Vec<SearchResult> {
    let lower = html.to_ascii_lowercase();
    let mut results = Vec::new();
    let mut pos = 0;
    while results.len() < max {
        let Some(start) = lower[pos..].find("<a ").map(|i| pos + i) else {
            break;
        };
        let Some(tag_end) = lower[start..].find('>').map(|i| start + i) else {
            break;
        };
        let tag = &html[start..=tag_end];
        pos = tag_end + 1;
        if !lower[start..=tag_end].contains("result__a") {
            continue;
        }
        let Some(close) = lower[pos..].find("</a>").map(|i| pos + i) else {
            break;
        };
        let title = strip_html_tags(&html[pos..close]).trim().to_string();
        let url = tag_attr(tag, "href")
            .map(|h| unwrap_ddg_url(&h))
            .unwrap_or_default();

        // Snippet: next `result__snippet` element before the next result link.
        let next_result = lower[close..]
            .find("result__a")
            .map(|i| close + i)
            .unwrap_or(lower.len());
        let snippet = lower[close..next_result]
            .find("result__snippet")
            .and_then(|i| {
                let from = close + i;
                let open_start = html[..from].rfind('<')?;
                let name: String = lower[open_start + 1..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric())
                    .collect();
                let open_end = html[from..].find('>')? + from + 1;
                let end = lower[open_end..].find(&format!("</{name}>"))? + open_end;
                Some(strip_html_tags(&html[open_end..end]).trim().to_string())
            })
            .unwrap_or_default();

        pos = close + 4;
        if !url.is_empty() && !title.is_empty() {
            results.push(SearchResult {
                title,
                url,
                snippet,
            });
        }
    }
    results
}

// ─────────────────────────────────────────────
// WebFetchTool
// ─────────────────────────────────────────────

/// Fetches and extracts content from a web page. Blocks private, loopback,
/// link-local and metadata addresses (SSRF), pins DNS to the validated
/// addresses and re-validates every redirect hop.
pub struct WebFetchTool;

impl WebFetchTool {
    pub fn new() -> Self {
        Self
    }

    fn pinned_client(url: &Url, addrs: &[SocketAddr]) -> anyhow::Result<Client> {
        let host = url
            .host_str()
            .unwrap_or_default()
            .trim_matches(|c| c == '[' || c == ']');
        Client::builder()
            .user_agent(USER_AGENT)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .resolve_to_addrs(host, addrs)
            .build()
            .map_err(|e| anyhow::anyhow!("Failed to build HTTP client: {e}"))
    }
}

impl Default for WebFetchTool {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Tool for WebFetchTool {
    fn name(&self) -> &str {
        "web_fetch"
    }

    fn effect(&self) -> ToolEffect {
        ToolEffect::ReadOnly
    }

    fn timeout_secs(&self) -> u64 {
        90
    }

    fn description(&self) -> &str {
        "Fetch and extract the main text content from a public web page URL. \
         Supports HTML (converted to text) and JSON. Private/local addresses are blocked."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "The URL to fetch"
                },
                "maxChars": {
                    "type": "integer",
                    "description": "Maximum characters to return (default 50000)",
                    "minimum": 100
                }
            },
            "required": ["url"]
        })
    }

    async fn execute(&self, params: HashMap<String, Value>) -> anyhow::Result<String> {
        let url = require_string(&params, "url")?;
        let max_chars =
            optional_i64(&params, "maxChars").unwrap_or(DEFAULT_MAX_CHARS as i64) as usize;
        let max_chars = max_chars.max(100);

        debug!(url = %url, "fetching web page");

        let mut current = url.clone();
        let mut resp = None;
        for _ in 0..=MAX_REDIRECTS {
            let (parsed, addrs) = resolve_public_target(&current)
                .await
                .map_err(|e| anyhow::anyhow!(e))?;
            let r = Self::pinned_client(&parsed, &addrs)?
                .get(parsed.clone())
                .send()
                .await
                .map_err(|e| anyhow::anyhow!("HTTP request failed: {e}"))?;
            if r.status().is_redirection() {
                let Some(loc) = r.headers().get("location").and_then(|v| v.to_str().ok()) else {
                    resp = Some(r);
                    break;
                };
                current = parsed
                    .join(loc)
                    .map_err(|e| anyhow::anyhow!("Invalid redirect target: {e}"))?
                    .to_string();
                continue;
            }
            resp = Some(r);
            break;
        }
        let mut resp =
            resp.ok_or_else(|| anyhow::anyhow!("Too many redirects (max {MAX_REDIRECTS})"))?;

        let status = resp.status().as_u16();
        let final_url = current;
        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();

        let mut bytes: Vec<u8> = Vec::new();
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| anyhow::anyhow!("Failed to read response body: {e}"))?
        {
            bytes.extend_from_slice(&chunk);
            if bytes.len() >= MAX_BODY_BYTES {
                bytes.truncate(MAX_BODY_BYTES);
                break;
            }
        }
        let body = String::from_utf8_lossy(&bytes).into_owned();

        // Choose extraction method
        let (text, extractor) = if content_type.contains("json") {
            match serde_json::from_str::<Value>(&body) {
                Ok(v) => (serde_json::to_string_pretty(&v).unwrap_or(body), "json"),
                Err(_) => (body, "raw"),
            }
        } else if content_type.contains("html") || body.trim_start().starts_with('<') {
            (strip_html_tags(&body), "text")
        } else {
            (body, "raw")
        };

        // Truncate (on a char boundary)
        let truncated = text.len() > max_chars;
        let text = if truncated {
            text[..text.floor_char_boundary(max_chars)].to_string()
        } else {
            text
        };

        let result = json!({
            "url": url,
            "finalUrl": final_url,
            "status": status,
            "extractor": extractor,
            "truncated": truncated,
            "length": text.len(),
            "text": text,
        });

        Ok(serde_json::to_string_pretty(&result).unwrap_or_default())
    }
}

// ─────────────────────────────────────────────
// HTML helpers
// ─────────────────────────────────────────────

/// Remove HTML tags, scripts, and styles, then collapse whitespace.
///
/// Simple regex-free approach suitable for LLM consumption.
fn strip_html_tags(html: &str) -> String {
    let mut result = String::with_capacity(html.len());
    let mut in_tag = false;
    let mut in_script = false;
    let mut in_style = false;
    let mut tag_name = String::new();
    let mut collecting_tag_name = false;

    for ch in html.chars() {
        if ch == '<' {
            in_tag = true;
            collecting_tag_name = true;
            tag_name.clear();
            continue;
        }
        if ch == '>' {
            in_tag = false;
            collecting_tag_name = false;
            let lower = tag_name.to_lowercase();
            if lower == "script" {
                in_script = true;
            } else if lower == "/script" {
                in_script = false;
            } else if lower == "style" {
                in_style = true;
            } else if lower == "/style" {
                in_style = false;
            } else if lower == "br"
                || lower == "br/"
                || lower == "br /"
                || lower == "p"
                || lower == "/p"
                || lower == "div"
                || lower == "/div"
            {
                result.push('\n');
            }
            continue;
        }
        if in_tag {
            if collecting_tag_name && (ch.is_alphanumeric() || ch == '/') {
                tag_name.push(ch);
            } else {
                collecting_tag_name = false;
            }
            continue;
        }
        if in_script || in_style {
            continue;
        }
        // Decode common entities
        result.push(ch);
    }

    // Decode a few HTML entities
    let result = result
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");

    // Collapse whitespace
    let mut prev_space = false;
    let collapsed: String = result
        .chars()
        .filter_map(|c| {
            if c == '\n' {
                prev_space = false;
                Some('\n')
            } else if c.is_whitespace() {
                if prev_space {
                    None
                } else {
                    prev_space = true;
                    Some(' ')
                }
            } else {
                prev_space = false;
                Some(c)
            }
        })
        .collect();

    // Collapse multiple newlines
    let mut final_text = String::with_capacity(collapsed.len());
    let mut prev_newline = false;
    for ch in collapsed.chars() {
        if ch == '\n' {
            if !prev_newline {
                final_text.push('\n');
            }
            prev_newline = true;
        } else {
            prev_newline = false;
            final_text.push(ch);
        }
    }

    final_text.trim().to_string()
}

// ─────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strip_html_basic() {
        let html = "<html><body><h1>Title</h1><p>Hello <b>world</b></p></body></html>";
        let text = strip_html_tags(html);
        assert!(text.contains("Title"));
        assert!(text.contains("Hello world"));
        assert!(!text.contains("<"));
    }

    #[test]
    fn test_strip_html_script() {
        let html = "<p>Before</p><script>alert('xss');</script><p>After</p>";
        let text = strip_html_tags(html);
        assert!(text.contains("Before"));
        assert!(text.contains("After"));
        assert!(!text.contains("alert"));
    }

    #[test]
    fn test_strip_html_style() {
        let html = "<style>body { color: red; }</style><p>Content</p>";
        let text = strip_html_tags(html);
        assert!(text.contains("Content"));
        assert!(!text.contains("color"));
    }

    #[test]
    fn test_strip_html_entities() {
        let html = "<p>A &amp; B &lt; C &gt; D</p>";
        let text = strip_html_tags(html);
        assert!(text.contains("A & B < C > D"));
    }

    #[test]
    fn test_strip_html_br() {
        let html = "Line1<br>Line2<br/>Line3";
        let text = strip_html_tags(html);
        assert!(text.contains("Line1\nLine2\nLine3"));
    }

    #[test]
    fn test_web_search_definition() {
        let tool = WebSearchTool::new();
        let def = tool.to_definition();
        assert_eq!(def.function.name, "web_search");
    }

    #[test]
    fn test_web_fetch_definition() {
        let tool = WebFetchTool::new();
        let def = tool.to_definition();
        assert_eq!(def.function.name, "web_fetch");
    }

    #[tokio::test]
    async fn test_web_fetch_invalid_url() {
        let tool = WebFetchTool::new();
        let mut params = HashMap::new();
        params.insert("url".into(), json!("not-a-url"));
        let result = tool.execute(params).await;
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("URL validation failed"));
    }

    #[tokio::test]
    async fn test_web_fetch_blocks_non_http_scheme() {
        let err = resolve_public_target("file:///etc/passwd")
            .await
            .unwrap_err();
        assert!(err.contains("Only http/https"));
    }

    #[tokio::test]
    async fn test_web_fetch_blocks_private_targets() {
        for url in [
            "http://localhost:8080/",
            "http://127.0.0.1/",
            "http://10.0.0.5/",
            "http://192.168.1.1/",
            "http://169.254.169.254/latest/meta-data/",
            "http://[::1]/",
            "http://[::ffff:127.0.0.1]/",
            "http://metadata.internal/",
        ] {
            let err = resolve_public_target(url).await.unwrap_err();
            assert!(err.contains("Blocked host"), "{url}: {err}");
        }
    }

    #[test]
    fn test_ip_classification() {
        assert!(is_disallowed_ip("100.64.0.1".parse().unwrap()));
        assert!(is_disallowed_ip("fc00::1".parse().unwrap()));
        assert!(is_disallowed_ip("fe80::1".parse().unwrap()));
        assert!(!is_disallowed_ip("8.8.8.8".parse().unwrap()));
        assert!(!is_disallowed_ip("2606:4700:4700::1111".parse().unwrap()));
    }

    #[test]
    fn test_parse_ddg_results() {
        let html = r#"
            <div class="result"><h2><a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fspiffe.io%2F&amp;rut=abc">SPIFFE &amp; SPIRE</a></h2>
            <a class="result__snippet" href="x">Secure <b>identity</b> framework</a></div>
            <div class="result"><a class="result__a" href="https://example.com/two">Two</a>
            <a class="result__snippet">Second snippet</a></div>
        "#;
        let r = parse_ddg_results(html, 5);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].url, "https://spiffe.io/");
        assert_eq!(r[0].title, "SPIFFE & SPIRE");
        assert_eq!(r[0].snippet, "Secure identity framework");
        assert_eq!(r[1].url, "https://example.com/two");
        assert_eq!(parse_ddg_results(html, 1).len(), 1);
    }

    #[test]
    fn test_web_search_needs_no_key() {
        let tool = WebSearchTool::new();
        assert!(tool.parameters()["required"] == json!(["query"]));
    }
}
