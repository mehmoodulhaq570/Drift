//! Browsing history in `drift.db`: which pages are recorded and how a visit is written.
//! Runs on the service worker thread; the dispatcher decides *when* a visit happens.

use rusqlite::{Connection, params};

/// Longer URLs (usually `data:`-like payloads in the query) aren't worth keeping.
const MAX_URL_LEN: usize = 8 * 1024;
/// Titles are for display; anything past this is noise.
const MAX_TITLE_CHARS: usize = 1024;

/// `visits.transition` values.
const TRANSITION_LINK: i64 = 0;
const TRANSITION_TYPED: i64 = 1;

/// A change to the history, sent from the UI thread to the worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryWrite {
    /// The user visited `url` (already passed through [`recordable_url`]).
    Visit {
        url: String,
        title: String,
        typed: bool,
    },
    /// The page at `url` set its title after the visit was recorded.
    Title { url: String, title: String },
}

/// The form of `url` stored in history, or `None` if it isn't recorded at all: only web pages
/// and local files are (not `drift://`, `about:`, `data:`, `blob:`…), and a user name or
/// password in the address is removed.
pub fn recordable_url(url: &str) -> Option<String> {
    if url.len() > MAX_URL_LEN {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    if scheme.eq_ignore_ascii_case("file") {
        return Some(url.to_owned());
    }
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return None;
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(authority_end);
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if host.is_empty() {
        return None;
    }
    Some(format!("{scheme}://{host}{path}"))
}

/// `url` without its `#fragment`: jumping within a page isn't a new visit.
pub fn without_fragment(url: &str) -> &str {
    url.split_once('#').map_or(url, |(page, _)| page)
}

/// Applies one change. `now` is unix ms.
pub fn apply(conn: &mut Connection, write: &HistoryWrite, now: i64) -> rusqlite::Result<()> {
    match write {
        HistoryWrite::Visit { url, title, typed } => record_visit(conn, url, title, *typed, now),
        HistoryWrite::Title { url, title } => {
            conn.execute(
                "UPDATE urls SET title = ?2 WHERE url = ?1",
                params![url, clean_title(title)],
            )?;
            Ok(())
        }
    }
}

fn record_visit(
    conn: &mut Connection,
    url: &str,
    title: &str,
    typed: bool,
    now: i64,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    // An empty title (not known yet) keeps the one from an earlier visit.
    let url_id: i64 = tx.query_row(
        "INSERT INTO urls (url, title, visit_count, typed_count, last_visit)
         VALUES (?1, ?2, 1, ?3, ?4)
         ON CONFLICT (url) DO UPDATE SET
           visit_count = visit_count + 1,
           typed_count = typed_count + excluded.typed_count,
           last_visit = excluded.last_visit,
           title = CASE WHEN excluded.title = '' THEN title ELSE excluded.title END
         RETURNING id",
        params![url, clean_title(title), i64::from(typed), now],
        |row| row.get(0),
    )?;
    let transition = if typed {
        TRANSITION_TYPED
    } else {
        TRANSITION_LINK
    };
    tx.execute(
        "INSERT INTO visits (url_id, visit_time, transition) VALUES (?1, ?2, ?3)",
        params![url_id, now, transition],
    )?;
    tx.commit()
}

fn clean_title(title: &str) -> String {
    title.trim().chars().take(MAX_TITLE_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::db;

    fn visit(url: &str, title: &str, typed: bool) -> HistoryWrite {
        HistoryWrite::Visit {
            url: url.into(),
            title: title.into(),
            typed,
        }
    }

    /// (title, visit_count, typed_count, last_visit)
    fn row(conn: &Connection, url: &str) -> (String, i64, i64, i64) {
        conn.query_row(
            "SELECT title, visit_count, typed_count, last_visit FROM urls WHERE url = ?1",
            [url],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap()
    }

    #[test]
    fn only_web_pages_and_files_are_recorded() {
        for url in [
            "https://example.com/",
            "http://example.com/a?b=c#d",
            "file:///C:/notes.html",
        ] {
            assert_eq!(recordable_url(url).as_deref(), Some(url), "{url}");
        }
        // Drift's own pages are served from a virtual https host; the dispatcher skips those.
        for url in [
            "drift://performance",
            "about:blank",
            "data:text/html,hi",
            "blob:https://example.com/123",
            "javascript:alert(1)",
            "https://",
        ] {
            assert_eq!(recordable_url(url), None, "{url}");
        }
        let long = format!("https://example.com/?q={}", "x".repeat(MAX_URL_LEN));
        assert_eq!(recordable_url(&long), None);
    }

    #[test]
    fn user_names_and_passwords_are_removed() {
        assert_eq!(
            recordable_url("https://me:secret@example.com/path?x=a@b").as_deref(),
            Some("https://example.com/path?x=a@b")
        );
        assert_eq!(
            recordable_url("http://me@example.com").as_deref(),
            Some("http://example.com")
        );
    }

    #[test]
    fn fragments_are_ignored_when_comparing_pages() {
        assert_eq!(without_fragment("https://a.test/p#top"), "https://a.test/p");
        assert_eq!(without_fragment("https://a.test/p"), "https://a.test/p");
    }

    #[test]
    fn visits_are_counted_per_url() {
        let mut conn = db::open_in_memory();
        apply(&mut conn, &visit("https://a.test/", "A", true), 10).unwrap();
        apply(&mut conn, &visit("https://a.test/", "", false), 20).unwrap();
        apply(&mut conn, &visit("https://b.test/", "B", false), 30).unwrap();
        assert_eq!(row(&conn, "https://a.test/"), ("A".into(), 2, 1, 20));
        assert_eq!(row(&conn, "https://b.test/"), ("B".into(), 1, 0, 30));
        let visits: Vec<(i64, i64)> = conn
            .prepare("SELECT visit_time, transition FROM visits ORDER BY visit_time")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            visits,
            vec![
                (10, TRANSITION_TYPED),
                (20, TRANSITION_LINK),
                (30, TRANSITION_LINK)
            ]
        );
    }

    #[test]
    fn a_later_title_replaces_the_stored_one() {
        let mut conn = db::open_in_memory();
        apply(&mut conn, &visit("https://a.test/", "Loading…", false), 10).unwrap();
        let title = HistoryWrite::Title {
            url: "https://a.test/".into(),
            title: "  Real title  ".into(),
        };
        apply(&mut conn, &title, 11).unwrap();
        assert_eq!(row(&conn, "https://a.test/").0, "Real title");
        // A title for a page that was never recorded changes nothing.
        let other = HistoryWrite::Title {
            url: "https://never.test/".into(),
            title: "X".into(),
        };
        apply(&mut conn, &other, 12).unwrap();
    }
}
