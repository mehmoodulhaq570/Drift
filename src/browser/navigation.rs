//! Turns address-bar text into a URL to load: either the address itself or a search.

use std::net::Ipv4Addr;

use crate::{models::SearchProvider, tabs::manager::internal_page_url};

/// A search provider with a `{query}` placeholder in its URL template.
#[derive(Clone, Copy, Debug)]
pub struct SearchEngine {
    name: &'static str,
    template: &'static str,
}

impl SearchEngine {
    pub const GOOGLE: Self = Self {
        name: "Google",
        template: "https://www.google.com/search?q={query}",
    };

    pub const BING: Self = Self {
        name: "Bing",
        template: "https://www.bing.com/search?q={query}",
    };

    pub const DUCKDUCKGO: Self = Self {
        name: "DuckDuckGo",
        template: "https://duckduckgo.com/?q={query}",
    };

    pub fn for_provider(provider: SearchProvider) -> Self {
        match provider {
            SearchProvider::Google => Self::GOOGLE,
            SearchProvider::Bing => Self::BING,
            SearchProvider::DuckDuckGo => Self::DUCKDUCKGO,
        }
    }

    /// The URL template, with `{query}` where the encoded query goes.
    /// For "Search Google".
    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn template(&self) -> &'static str {
        self.template
    }

    pub fn url_for(&self, query: &str) -> String {
        self.template.replace("{query}", &encode_query(query))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Resolved {
    Url(String),
    Search(String),
}

impl Resolved {
    pub fn into_url(self) -> String {
        match self {
            Self::Url(url) | Self::Search(url) => url,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum InputError {
    Empty,
    /// `javascript:`, `data:` and similar are never accepted from the address bar.
    BlockedScheme,
    /// A `drift://` page that doesn't exist.
    UnknownInternalPage,
}

const ALLOWED_SCHEMES: [&str; 4] = ["http", "https", "file", "about"];
const BLOCKED_SCHEMES: [&str; 3] = ["javascript", "vbscript", "data"];

pub fn resolve(input: &str, search: &SearchEngine) -> Result<Resolved, InputError> {
    let text = input.trim();
    if text.is_empty() {
        return Err(InputError::Empty);
    }
    if let Some((scheme, _)) = text.split_once(':') {
        let scheme = scheme.to_ascii_lowercase();
        if scheme == "drift" {
            return internal_page_url(text)
                .map(|url| Resolved::Url(url.to_owned()))
                .ok_or(InputError::UnknownInternalPage);
        }
        if ALLOWED_SCHEMES.contains(&scheme.as_str()) {
            return Ok(Resolved::Url(text.to_owned()));
        }
        if BLOCKED_SCHEMES.contains(&scheme.as_str()) {
            return Err(InputError::BlockedScheme);
        }
    }
    if text.contains(char::is_whitespace) {
        return Ok(Resolved::Search(search.url_for(text)));
    }
    let host = host_of(text);
    if is_local_or_ip(host) {
        return Ok(Resolved::Url(format!("http://{text}")));
    }
    if looks_like_domain(host) {
        return Ok(Resolved::Url(format!("https://{text}")));
    }
    Ok(Resolved::Search(search.url_for(text)))
}

/// A command-line argument: a link from another program, or a file path from Explorer.
pub fn resolve_argument(arg: &str, search: &SearchEngine) -> Result<Resolved, InputError> {
    match file_url_for_path(arg.trim()) {
        Some(url) => Ok(Resolved::Url(url)),
        None => resolve(arg, search),
    }
}

/// `C:\a b\x.html` → `file:///C:/a%20b/x.html`, `\\server\share\x.html` → `file://server/share/x.html`.
fn file_url_for_path(text: &str) -> Option<String> {
    let b = text.as_bytes();
    let (prefix, rest) = if b.len() >= 3
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && matches!(b[2], b'\\' | b'/')
    {
        ("file:///", text)
    } else {
        ("file://", text.strip_prefix(r"\\")?)
    };
    let mut url = String::from(prefix);
    for c in rest.chars() {
        match c {
            '\\' => url.push('/'),
            ' ' => url.push_str("%20"),
            '%' => url.push_str("%25"),
            '#' => url.push_str("%23"),
            '?' => url.push_str("%3F"),
            c => url.push(c),
        }
    }
    Some(url)
}

/// The host part of scheme-less input: everything before the path, minus a numeric port.
fn host_of(text: &str) -> &str {
    let authority = text.split(['/', '?', '#']).next().unwrap_or(text);
    match authority.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => authority,
    }
}

fn is_local_or_ip(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<Ipv4Addr>().is_ok()
        || (host.starts_with('[') && host.ends_with(']'))
}

fn looks_like_domain(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 || labels.iter().any(|l| l.is_empty()) {
        return false;
    }
    let valid_chars = labels
        .iter()
        .all(|l| l.chars().all(|c| c.is_alphanumeric() || c == '-'));
    let tld = labels[labels.len() - 1];
    let tld_ok = (tld.chars().count() >= 2 && tld.chars().all(char::is_alphabetic))
        || tld.starts_with("xn--");
    valid_chars && tld_ok
}

/// `application/x-www-form-urlencoded` style: unreserved bytes kept, space as `+`.
fn encode_query(query: &str) -> String {
    let mut out = String::with_capacity(query.len());
    for byte in query.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(input: &str) -> Result<Resolved, InputError> {
        resolve(input, &SearchEngine::GOOGLE)
    }

    fn url(s: &str) -> Result<Resolved, InputError> {
        Ok(Resolved::Url(s.to_owned()))
    }

    #[test]
    fn file_paths_from_explorer_become_file_urls() {
        let arg = |a| resolve_argument(a, &SearchEngine::GOOGLE);
        assert_eq!(
            arg(r"C:\My Docs\a#1.html"),
            url("file:///C:/My%20Docs/a%231.html")
        );
        assert_eq!(arg("d:/x/100%.htm"), url("file:///d:/x/100%25.htm"));
        assert_eq!(
            arg(r"\\server\share\page.html"),
            url("file://server/share/page.html")
        );
        // Links and typed text resolve as in the address bar.
        assert_eq!(arg("https://example.com"), url("https://example.com"));
        assert_eq!(arg("example.com"), url("https://example.com"));
    }

    fn search(q: &str) -> Result<Resolved, InputError> {
        Ok(Resolved::Search(format!(
            "https://www.google.com/search?q={q}"
        )))
    }

    #[test]
    fn full_urls_pass_through() {
        assert_eq!(
            go("https://example.com/a?b=1"),
            url("https://example.com/a?b=1")
        );
        assert_eq!(go("HTTP://example.com"), url("HTTP://example.com"));
        assert_eq!(go("file:///C:/notes.txt"), url("file:///C:/notes.txt"));
        assert_eq!(go("about:blank"), url("about:blank"));
    }

    #[test]
    fn bare_domains_get_https() {
        assert_eq!(go("example.com"), url("https://example.com"));
        assert_eq!(
            go("  example.com/path?q=1  "),
            url("https://example.com/path?q=1")
        );
        assert_eq!(go("sub.example.co.uk"), url("https://sub.example.co.uk"));
        assert_eq!(go("café.fr"), url("https://café.fr"));
        assert_eq!(go("example.com:8443"), url("https://example.com:8443"));
    }

    #[test]
    fn local_hosts_and_ips_get_http() {
        assert_eq!(go("localhost"), url("http://localhost"));
        assert_eq!(go("localhost:3000/app"), url("http://localhost:3000/app"));
        assert_eq!(go("192.168.1.1"), url("http://192.168.1.1"));
        assert_eq!(go("[::1]:8080"), url("http://[::1]:8080"));
    }

    #[test]
    fn everything_else_is_a_search() {
        assert_eq!(go("rust"), search("rust"));
        assert_eq!(go("rust ownership"), search("rust+ownership"));
        assert_eq!(go("what is rust?"), search("what+is+rust%3F"));
        assert_eq!(go("v1.2"), search("v1.2"));
        assert_eq!(go("a@b.com"), search("a%40b.com"));
        assert_eq!(go("C++ & Rust"), search("C%2B%2B+%26+Rust"));
    }

    #[test]
    fn rejects_empty_and_dangerous_input() {
        assert_eq!(go("   "), Err(InputError::Empty));
        assert_eq!(go("javascript:alert(1)"), Err(InputError::BlockedScheme));
        assert_eq!(go("JavaScript:alert(1)"), Err(InputError::BlockedScheme));
        assert_eq!(go("data:text/html,hi"), Err(InputError::BlockedScheme));
    }

    #[test]
    fn non_ascii_queries_are_utf8_percent_encoded() {
        assert_eq!(go("ü ö"), search("%C3%BC+%C3%B6"));
    }

    #[test]
    fn drift_scheme_opens_internal_pages() {
        let g = SearchEngine::GOOGLE;
        assert_eq!(
            resolve("drift://performance", &g),
            Ok(Resolved::Url(
                "https://drift.internal/performance.html".to_owned()
            ))
        );
        assert_eq!(
            resolve("drift://flags", &g),
            Err(InputError::UnknownInternalPage)
        );
    }
}
