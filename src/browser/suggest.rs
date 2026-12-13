//! Address bar suggestions: from what's typed, the history and bookmark candidates the service
//! worker found and the open tabs, build the rows of the dropdown and the inline completion. Pure.
//!
//! The first row is always what Enter does with the text as it stands (open it, or search).
//! Then come matching open tabs, bookmarks and history, in that order. Candidates arrive ranked
//! (`services::history::rank`, ADR 0010).

use super::navigation::{self, Resolved, SearchEngine};
pub use crate::services::history::typed_form;
use crate::{
    models::{TabId, url_host},
    services::history::Candidate,
};

/// Rows in the dropdown, the first included.
pub const MAX_ROWS: usize = 7;
const MAX_TAB_ROWS: usize = 2;
/// Bookmarks rank above history, but leave room for it.
const MAX_BOOKMARK_ROWS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Search for the text.
    Search,
    /// Open the text as an address.
    Url,
    /// A page from history.
    History,
    /// A bookmarked page.
    Bookmark,
    /// An open tab: Enter switches to it.
    Tab(TabId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub kind: Kind,
    /// Main text: the page title, the address or the search words.
    pub primary: String,
    /// Smaller text after it: the address, "Search Google", "Switch to tab".
    pub secondary: String,
    /// Where the row goes (for `Search`, the text searched for).
    pub target: String,
    /// Site of the row's icon; empty for none.
    pub host: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Suggestions {
    pub rows: Vec<Suggestion>,
    /// The full text to show when the typed text is completed inline (the typed part stays,
    /// the rest is selected). Only when it starts with the typed text.
    pub inline: Option<String>,
}

/// An open tab the user may want to switch to.
#[derive(Clone, Copy, Debug)]
pub struct OpenTab<'a> {
    pub id: TabId,
    pub title: &'a str,
    pub url: &'a str,
}

/// The dropdown for `input`. `ranked` are history pages matching it and `bookmarks` bookmarked
/// pages matching it, each best first; `tabs` are the open tabs other than the active one.
pub fn build(
    input: &str,
    ranked: &[Candidate],
    bookmarks: &[Candidate],
    tabs: &[OpenTab],
    search: &SearchEngine,
) -> Suggestions {
    let text = input.trim();
    if text.is_empty() {
        return Suggestions::default();
    }
    let lower = text.to_lowercase();
    let terms: Vec<&str> = lower.split_whitespace().collect();

    let inline = inline_completion(&lower, text, ranked, bookmarks);
    let mut rows = Vec::with_capacity(MAX_ROWS);
    rows.push(first_row(
        text,
        inline.as_deref(),
        ranked,
        bookmarks,
        search,
    ));
    // Searching for the words stays one key away when the first row opens an address.
    if rows[0].kind != Kind::Search {
        rows.push(search_row(text, search));
    }

    // Open tabs that match, then bookmarks, then history; an open page is offered as "Switch to
    // tab", and a page shows once.
    let open_tab = |url: &str| tabs.iter().find(|t| t.url == url).map(|t| t.id);
    for tab in tabs
        .iter()
        .filter(|t| matches_all(&terms, t.url, t.title))
        .take(MAX_TAB_ROWS)
    {
        push_unique(&mut rows, tab_row(tab.id, tab.title, tab.url));
    }
    let mut added = 0;
    for c in bookmarks {
        if added == MAX_BOOKMARK_ROWS {
            break;
        }
        let row = match open_tab(&c.url) {
            Some(id) => tab_row(id, &c.title, &c.url),
            None => page_row(Kind::Bookmark, c),
        };
        if push_unique(&mut rows, row) {
            added += 1;
        }
    }
    for c in ranked {
        if rows.len() >= MAX_ROWS {
            break;
        }
        let row = match open_tab(&c.url) {
            Some(id) => tab_row(id, &c.title, &c.url),
            None => page_row(Kind::History, c),
        };
        push_unique(&mut rows, row);
    }
    rows.truncate(MAX_ROWS);
    Suggestions { rows, inline }
}

fn page_row(kind: Kind, c: &Candidate) -> Suggestion {
    Suggestion {
        kind,
        primary: if c.title.is_empty() {
            typed_form(&c.url).to_owned()
        } else {
            c.title.clone()
        },
        secondary: typed_form(&c.url).to_owned(),
        target: c.url.clone(),
        host: url_host(&c.url),
    }
}

fn matches_all(terms: &[&str], url: &str, title: &str) -> bool {
    let (url, title) = (url.to_lowercase(), title.to_lowercase());
    terms.iter().all(|t| url.contains(t) || title.contains(t))
}

/// Completes `text` to a site (or address) the user goes to on purpose: typed before, visited
/// more than once, or bookmarked. A prefix of a site completes to the site, not a deep link.
fn inline_completion(
    lower: &str,
    text: &str,
    ranked: &[Candidate],
    bookmarks: &[Candidate],
) -> Option<String> {
    // Byte offsets of `text` and `lower` must agree to splice the completion.
    if text.contains(char::is_whitespace) || lower.len() != text.len() {
        return None;
    }
    let used = ranked
        .iter()
        .filter(|c| c.typed_count > 0 || c.visit_count >= 2);
    used.chain(bookmarks).find_map(|c| {
        let host = typed_form(&url_host(&c.url)).to_owned();
        let url = typed_form(&c.url).trim_end_matches('/');
        let completion = if host.to_lowercase().starts_with(lower) {
            host
        } else if url.to_lowercase().starts_with(lower) {
            url.to_owned()
        } else {
            return None;
        };
        // Keep what was typed as typed (its case), add the rest.
        (completion.len() > text.len() && completion.is_char_boundary(text.len()))
            .then(|| format!("{text}{}", &completion[text.len()..]))
    })
}

fn first_row(
    text: &str,
    inline: Option<&str>,
    ranked: &[Candidate],
    bookmarks: &[Candidate],
    search: &SearchEngine,
) -> Suggestion {
    if let Some(full) = inline {
        // The page the completion leads to, for its title.
        let title = ranked
            .iter()
            .chain(bookmarks)
            .find(|c| typed_form(&c.url).trim_end_matches('/') == full.to_lowercase())
            .map(|c| c.title.clone())
            .unwrap_or_default();
        return url_row(full, title);
    }
    match navigation::resolve(text, search) {
        Ok(Resolved::Url(url)) => url_row(&url, String::new()),
        _ => search_row(text, search),
    }
}

fn search_row(text: &str, search: &SearchEngine) -> Suggestion {
    Suggestion {
        kind: Kind::Search,
        primary: text.to_owned(),
        secondary: format!("Search {}", search.name()),
        target: text.to_owned(),
        host: String::new(),
    }
}

fn url_row(address: &str, title: String) -> Suggestion {
    let shown = typed_form(address).to_owned();
    let (primary, secondary) = if title.is_empty() {
        (shown, String::new())
    } else {
        (title, shown)
    };
    Suggestion {
        kind: Kind::Url,
        primary,
        secondary,
        target: address.to_owned(),
        host: url_host(address),
    }
}

fn tab_row(id: TabId, title: &str, url: &str) -> Suggestion {
    Suggestion {
        kind: Kind::Tab(id),
        primary: if title.is_empty() {
            typed_form(url).to_owned()
        } else {
            title.to_owned()
        },
        secondary: "Switch to tab".to_owned(),
        target: url.to_owned(),
        host: url_host(url),
    }
}

/// Adds `row` unless a row already leads to the same place or there's no room; `true` if added.
fn push_unique(rows: &mut Vec<Suggestion>, row: Suggestion) -> bool {
    let same = |a: &str, b: &str| {
        typed_form(a).trim_end_matches('/') == typed_form(b).trim_end_matches('/')
    };
    let add = rows.len() < MAX_ROWS
        && !rows
            .iter()
            .any(|r| r.kind != Kind::Search && same(&r.target, &row.target));
    if add {
        rows.push(row);
    }
    add
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY_MS: i64 = 24 * 60 * 60 * 1000;
    const NOW: i64 = 1_000 * DAY_MS;

    fn page(url: &str, title: &str, visits: i64, typed: i64, days_ago: i64) -> Candidate {
        Candidate {
            url: url.into(),
            title: title.into(),
            visit_count: visits,
            typed_count: typed,
            last_visit: NOW - days_ago * DAY_MS,
        }
    }

    fn build_for(input: &str, ranked: &[Candidate]) -> Suggestions {
        build(input, ranked, &[], &[], &SearchEngine::GOOGLE)
    }

    #[test]
    fn nothing_typed_means_no_dropdown() {
        assert_eq!(build_for("  ", &[]), Suggestions::default());
    }

    #[test]
    fn the_first_row_is_what_enter_does() {
        let search = build_for("rust ownership", &[]);
        assert_eq!(search.rows.len(), 1);
        assert_eq!(search.rows[0].kind, Kind::Search);
        assert_eq!(search.rows[0].secondary, "Search Google");

        let url = build_for("example.com", &[]);
        assert_eq!(url.rows[0].kind, Kind::Url);
        assert_eq!(url.rows[0].target, "https://example.com");
        assert_eq!(url.rows[0].primary, "example.com");
        // Searching for it stays one row down.
        assert_eq!(url.rows[1].kind, Kind::Search);
        assert_eq!(url.rows.len(), 2);
    }

    #[test]
    fn sites_used_on_purpose_complete_inline() {
        let candidates = [
            page(
                "https://github.com/rust-lang/rust",
                "rust-lang/rust",
                5,
                0,
                1,
            ),
            page("https://github.com/", "GitHub", 1, 1, 1),
        ];
        let s = build_for("Git", &candidates);
        assert_eq!(s.inline.as_deref(), Some("Github.com"));
        assert_eq!(s.rows[0].kind, Kind::Url);
        assert_eq!(s.rows[0].primary, "GitHub");
        // Typing into a path completes the address.
        let s = build_for("github.com/ru", &candidates);
        assert_eq!(s.inline.as_deref(), Some("github.com/rust-lang/rust"));
        // Nothing to add, a single untyped visit, or several words: no completion.
        assert_eq!(build_for("github.com", &candidates).inline, None);
        let once = [page("https://gitlab.com/", "GitLab", 1, 0, 1)];
        assert_eq!(build_for("gitl", &once).inline, None);
        assert_eq!(build_for("git hub", &candidates).inline, None);
    }

    #[test]
    fn open_tabs_are_offered_as_switch_to_tab_without_duplicates() {
        let candidates = [page("https://docs.rs/serde", "serde - Rust", 5, 0, 1)];
        let tabs = [OpenTab {
            id: TabId(4),
            title: "serde - Rust",
            url: "https://docs.rs/serde",
        }];
        let s = build("serde", &candidates, &[], &tabs, &SearchEngine::GOOGLE);
        assert_eq!(s.rows.len(), 2, "{s:?}");
        assert_eq!(s.rows[1].kind, Kind::Tab(TabId(4)));
        assert_eq!(s.rows[1].secondary, "Switch to tab");
    }

    #[test]
    fn bookmarks_come_above_history_and_each_page_shows_once() {
        let history = [
            page("https://often.test/", "Rust often", 50, 5, 0),
            page("https://marked.test/a", "Rust marked", 2, 0, 3),
        ];
        let marked = [
            page("https://marked.test/a", "Rust marked", 2, 0, 3),
            page("https://never.test/", "Rust never visited", 0, 0, 0),
        ];
        let s = build("rust", &history, &marked, &[], &SearchEngine::GOOGLE);
        let kinds: Vec<(Kind, &str)> = s.rows.iter().map(|r| (r.kind, r.target.as_str())).collect();
        assert_eq!(
            kinds,
            vec![
                (Kind::Search, "rust"),
                (Kind::Bookmark, "https://marked.test/a"),
                (Kind::Bookmark, "https://never.test/"),
                (Kind::History, "https://often.test/"),
            ]
        );
        assert_eq!(s.rows[1].secondary, "marked.test/a");
    }

    #[test]
    fn bookmark_rows_are_capped_and_an_open_bookmark_is_a_tab() {
        let marked: Vec<Candidate> = (0..6)
            .map(|i| page(&format!("https://m{i}.test/"), "docs", 0, 0, 0))
            .collect();
        let history = [page("https://h.test/", "docs", 3, 0, 0)];
        let tabs = [OpenTab {
            id: TabId(9),
            title: "docs",
            url: "https://m0.test/",
        }];
        let s = build("docs", &history, &marked, &tabs, &SearchEngine::GOOGLE);
        let kinds: Vec<Kind> = s.rows.iter().map(|r| r.kind).collect();
        assert_eq!(
            kinds,
            vec![
                Kind::Search,
                Kind::Tab(TabId(9)),
                Kind::Bookmark,
                Kind::Bookmark,
                Kind::Bookmark,
                Kind::History,
            ]
        );
    }

    #[test]
    fn a_bookmarked_site_completes_inline_even_if_never_visited() {
        let marked = [page("https://docs.rs/", "Docs.rs", 0, 0, 0)];
        let s = build("doc", &[], &marked, &[], &SearchEngine::GOOGLE);
        assert_eq!(s.inline.as_deref(), Some("docs.rs"));
        assert_eq!(s.rows[0].kind, Kind::Url);
        assert_eq!(s.rows[0].primary, "Docs.rs");
        // A history page used on purpose wins over a bookmark.
        let history = [page("https://dock.test/", "Dock", 1, 1, 0)];
        let s = build("doc", &history, &marked, &[], &SearchEngine::GOOGLE);
        assert_eq!(s.inline.as_deref(), Some("dock.test"));
    }

    #[test]
    fn at_most_seven_rows() {
        let candidates: Vec<Candidate> = (0..20)
            .map(|i| page(&format!("https://site{i}.test/"), "rust", 1, 0, 1))
            .collect();
        assert_eq!(build_for("rust", &candidates).rows.len(), MAX_ROWS);
    }
}
