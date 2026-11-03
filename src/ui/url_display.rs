//! How the address bar shows a URL when it isn't being edited: a security indicator, the host in
//! its own chip and the rest of the address as secondary text (tokens.md §8, "Site chip").

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    /// `https:`.
    Secure,
    /// `http:`; shown with a warning.
    NotSecure,
    /// `file:`, `about:` and anything else without a host worth a chip.
    Plain,
}

#[derive(Debug, PartialEq, Eq)]
pub struct UrlDisplay<'a> {
    pub security: Security,
    /// Shown in the chip; empty means no chip.
    pub host: &'a str,
    /// Path, query and fragment — or the whole URL when there is no chip.
    pub rest: &'a str,
}

pub fn describe(url: &str) -> UrlDisplay<'_> {
    let (security, after_scheme) = if let Some(rest) = strip_scheme(url, "https://") {
        (Security::Secure, rest)
    } else if let Some(rest) = strip_scheme(url, "http://") {
        (Security::NotSecure, rest)
    } else {
        return UrlDisplay {
            security: Security::Plain,
            host: "",
            rest: url,
        };
    };
    let split = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let (authority, rest) = after_scheme.split_at(split);
    // Never show credentials (`user:pass@host`) in the chip.
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    UrlDisplay {
        security,
        host,
        rest: if rest == "/" { "" } else { rest },
    }
}

fn strip_scheme<'a>(url: &'a str, scheme: &str) -> Option<&'a str> {
    url.get(..scheme.len())
        .filter(|s| s.eq_ignore_ascii_case(scheme))
        .map(|_| &url[scheme.len()..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_splits_host_and_path() {
        assert_eq!(
            describe("https://en.wikipedia.org/wiki/Rust_(programming_language)"),
            UrlDisplay {
                security: Security::Secure,
                host: "en.wikipedia.org",
                rest: "/wiki/Rust_(programming_language)",
            }
        );
    }

    #[test]
    fn bare_root_path_is_hidden() {
        let d = describe("https://example.com/");
        assert_eq!((d.host, d.rest), ("example.com", ""));
        assert_eq!(describe("https://example.com").rest, "");
        assert_eq!(describe("https://example.com?q=1").rest, "?q=1");
    }

    #[test]
    fn http_is_not_secure_and_keeps_the_port() {
        let d = describe("HTTP://localhost:3000/app");
        assert_eq!(d.security, Security::NotSecure);
        assert_eq!((d.host, d.rest), ("localhost:3000", "/app"));
    }

    #[test]
    fn credentials_never_reach_the_chip() {
        assert_eq!(
            describe("https://user:secret@example.com/x").host,
            "example.com"
        );
    }

    #[test]
    fn other_schemes_show_plainly() {
        let d = describe("file:///C:/notes.txt");
        assert_eq!(d.security, Security::Plain);
        assert_eq!((d.host, d.rest), ("", "file:///C:/notes.txt"));
    }
}
