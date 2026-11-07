use serde::{Deserialize, Serialize};

/// How aggressively Drift trades background-tab responsiveness for memory (ADR 0005).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceMode {
    /// Keep background tabs running longer; suspend late, discard only as a last resort.
    Performance,
    /// Adapt to system memory pressure. The default.
    #[default]
    Balanced,
    /// Put inactive tabs to sleep sooner and discard more readily under pressure.
    MemorySaver,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResourcePreferences {
    pub mode: ResourceMode,
    /// Master switch for automatic Suspend/Discard. Off still allows the free
    /// low-memory hint, which has no visible effect.
    pub automatic_tab_suspension: bool,
    pub protect_pinned_tabs: bool,
    pub protect_audio_tabs: bool,
    /// Sites whose tabs are never put to sleep or discarded (the low memory target still
    /// applies). An entry covers the site and its subdomains: `youtube.com` also matches
    /// `www.youtube.com`. Full URLs and `*.` prefixes are accepted.
    pub never_sleep_sites: Vec<String>,
}

impl Default for ResourcePreferences {
    fn default() -> Self {
        Self {
            mode: ResourceMode::Balanced,
            automatic_tab_suspension: true,
            protect_pinned_tabs: true,
            protect_audio_tabs: true,
            never_sleep_sites: Vec::new(),
        }
    }
}

impl ResourcePreferences {
    /// The page at `host` (lower case, as from [`url_host`]) must never sleep.
    pub fn never_sleeps(&self, host: &str) -> bool {
        !host.is_empty()
            && self
                .never_sleep_sites
                .iter()
                .any(|entry| site_matches(entry, host))
    }
}

/// Lower-case host of a URL (`https://user@WWW.Example.com:8080/x` → `www.example.com`);
/// empty for URLs without one (`about:blank`, `data:`). Also accepts a bare host or
/// `host/path` without a scheme.
pub fn url_host(url: &str) -> String {
    let rest = url.trim();
    let rest = match rest.find("://") {
        Some(i) => &rest[i + 3..],
        // `about:blank`, `data:…`, `mailto:…`: a scheme but no authority, so no host.
        None if rest.contains(':') && !rest.contains('.') => return String::new(),
        None => rest,
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_port = authority.rsplit('@').next().unwrap_or_default();
    let host = if let Some(v6) = host_port.strip_prefix('[') {
        v6.split(']').next().unwrap_or_default()
    } else {
        host_port.split(':').next().unwrap_or_default()
    };
    host.trim_end_matches('.').to_ascii_lowercase()
}

/// A never-sleep entry, as typed by the user, against a page's lower-case host.
fn site_matches(entry: &str, host: &str) -> bool {
    let site = url_host(entry);
    let site = site.trim_start_matches("*.").trim_start_matches('.');
    if site.is_empty() {
        return false;
    }
    host == site
        || host
            .strip_suffix(site)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balanced_is_the_default() {
        assert_eq!(ResourceMode::default(), ResourceMode::Balanced);
        assert_eq!(ResourcePreferences::default().mode, ResourceMode::Balanced);
        assert!(ResourcePreferences::default().never_sleep_sites.is_empty());
    }

    #[test]
    fn url_host_extracts_the_lower_case_host() {
        assert_eq!(
            url_host("https://www.YouTube.com/watch?v=1"),
            "www.youtube.com"
        );
        assert_eq!(url_host("http://user:pw@example.com:8080/x"), "example.com");
        assert_eq!(url_host("https://[::1]:3000/"), "::1");
        assert_eq!(url_host("https://example.com./"), "example.com");
        assert_eq!(url_host("example.com/path"), "example.com");
        assert_eq!(url_host("about:blank"), "");
        assert_eq!(url_host(""), "");
    }

    fn prefs(sites: &[&str]) -> ResourcePreferences {
        ResourcePreferences {
            never_sleep_sites: sites.iter().map(|s| (*s).to_owned()).collect(),
            ..ResourcePreferences::default()
        }
    }

    #[test]
    fn an_entry_covers_the_site_and_its_subdomains_only() {
        let p = prefs(&["youtube.com"]);
        assert!(p.never_sleeps("youtube.com"));
        assert!(p.never_sleeps("www.youtube.com"));
        assert!(p.never_sleeps("music.m.youtube.com"));
        assert!(!p.never_sleeps("notyoutube.com"));
        assert!(!p.never_sleeps("youtube.com.evil.net"));
        assert!(!p.never_sleeps(""));
    }

    #[test]
    fn entries_are_forgiving_about_how_they_are_typed() {
        for entry in [
            "YouTube.com",
            " youtube.com ",
            "*.youtube.com",
            ".youtube.com",
            "https://www.youtube.com/watch?v=1",
            "youtube.com/",
        ] {
            let p = prefs(&[entry]);
            assert!(p.never_sleeps("www.youtube.com"), "{entry:?}");
        }
        // A full URL with a subdomain covers that subdomain, not its parent.
        assert!(!prefs(&["https://music.youtube.com/"]).never_sleeps("youtube.com"));
    }

    #[test]
    fn empty_or_junk_entries_match_nothing() {
        let p = prefs(&["", "   ", "*.", "about:blank"]);
        assert!(!p.never_sleeps("example.com"));
    }
}
