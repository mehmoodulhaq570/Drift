//! Browsing history in `drift.db`: which pages are recorded and how a visit is written.
//! Runs on the service worker thread; the dispatcher decides *when* a visit happens.

use rusqlite::{Connection, OptionalExtension, params};

use crate::models::url_host;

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
    /// A site's icon (small PNG), for the history page.
    Icon { host: String, png: Vec<u8> },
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
        HistoryWrite::Icon { host, png } => {
            conn.execute(
                "INSERT INTO favicons (host, png, updated) VALUES (?1, ?2, ?3)
                 ON CONFLICT (host) DO UPDATE SET png = excluded.png, updated = excluded.updated",
                params![host, png, now],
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

// ---- History page --------------------------------------------------------------------------

/// How long history is kept, like Chrome.
pub const RETENTION_DAYS: i64 = 90;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// Where a page of results starts: just after this visit (newest first).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub time: i64,
    pub visit: i64,
}

/// One page of the history list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryQuery {
    /// Matched against titles and addresses (case-insensitive for ASCII); empty for all.
    pub text: String,
    /// `None` for the newest visits.
    pub after: Option<Cursor>,
    pub limit: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisitRow {
    pub visit: i64,
    /// unix ms
    pub time: i64,
    pub url: String,
    pub title: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryPage {
    /// Newest first.
    pub visits: Vec<VisitRow>,
    /// Icons of the sites in `visits`, by host.
    pub icons: Vec<(String, Vec<u8>)>,
    /// More visits match after the last one.
    pub more: bool,
}

pub fn query(conn: &Connection, q: &HistoryQuery) -> rusqlite::Result<HistoryPage> {
    let pattern = format!("%{}%", escape_like(q.text.trim()));
    let (time, visit) = q.after.map_or((i64::MAX, i64::MAX), |c| (c.time, c.visit));
    let limit = q.limit.max(1);
    let mut stmt = conn.prepare_cached(
        "SELECT v.id, v.visit_time, u.url, u.title
         FROM visits v JOIN urls u ON u.id = v.url_id
         WHERE (v.visit_time, v.id) < (?1, ?2)
           AND (?3 = '%%' OR u.title LIKE ?3 ESCAPE '\\' OR u.url LIKE ?3 ESCAPE '\\')
         ORDER BY v.visit_time DESC, v.id DESC
         LIMIT ?4",
    )?;
    let mut visits = stmt
        .query_map(params![time, visit, pattern, i64::from(limit) + 1], |r| {
            Ok(VisitRow {
                visit: r.get(0)?,
                time: r.get(1)?,
                url: r.get(2)?,
                title: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let more = visits.len() > limit as usize;
    visits.truncate(limit as usize);

    let mut hosts: Vec<String> = visits.iter().map(|v| url_host(&v.url)).collect();
    hosts.sort_unstable();
    hosts.dedup();
    let mut icon = conn.prepare_cached("SELECT png FROM favicons WHERE host = ?1")?;
    let mut icons = Vec::new();
    for host in hosts.into_iter().filter(|h| !h.is_empty()) {
        if let Some(png) = icon
            .query_row([&host], |r| r.get::<_, Vec<u8>>(0))
            .optional()?
        {
            icons.push((host, png));
        }
    }
    Ok(HistoryPage {
        visits,
        icons,
        more,
    })
}

/// Deletes these visits; pages left without visits go too, and the others' counts are
/// recounted (suggestions rank by them). Returns how many visits were deleted.
pub fn delete_visits(conn: &mut Connection, visits: &[i64]) -> rusqlite::Result<usize> {
    let tx = conn.transaction()?;
    let mut urls = Vec::new();
    {
        let mut delete = tx.prepare_cached("DELETE FROM visits WHERE id = ?1 RETURNING url_id")?;
        for id in visits {
            if let Some(url) = delete.query_row([id], |r| r.get::<_, i64>(0)).optional()? {
                urls.push(url);
            }
        }
    }
    let deleted = urls.len();
    refresh_urls(&tx, urls)?;
    tx.commit()?;
    Ok(deleted)
}

/// Removes visits older than [`RETENTION_DAYS`] and icons not seen for as long. Returns how
/// many visits were removed.
pub fn expire(conn: &mut Connection, now: i64) -> rusqlite::Result<usize> {
    let cutoff = now - RETENTION_DAYS * DAY_MS;
    let tx = conn.transaction()?;
    let urls = {
        let mut stmt = tx.prepare("DELETE FROM visits WHERE visit_time < ?1 RETURNING url_id")?;
        stmt.query_map([cutoff], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let removed = urls.len();
    refresh_urls(&tx, urls)?;
    tx.execute("DELETE FROM favicons WHERE updated < ?1", [cutoff])?;
    tx.commit()?;
    Ok(removed)
}

/// Brings these pages' counts and last visit in line with their remaining visits; deletes
/// the ones that have none left.
fn refresh_urls(tx: &rusqlite::Transaction, mut urls: Vec<i64>) -> rusqlite::Result<()> {
    urls.sort_unstable();
    urls.dedup();
    let mut stmt = tx.prepare_cached(
        "UPDATE urls SET
           visit_count = (SELECT COUNT(*) FROM visits WHERE url_id = ?1),
           typed_count = (SELECT COUNT(*) FROM visits WHERE url_id = ?1 AND transition = ?2),
           last_visit = COALESCE((SELECT MAX(visit_time) FROM visits WHERE url_id = ?1), last_visit)
         WHERE id = ?1",
    )?;
    let mut orphan = tx.prepare_cached(
        "DELETE FROM urls WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM visits WHERE url_id = ?1)",
    )?;
    for id in urls {
        if orphan.execute([id])? == 0 {
            stmt.execute(params![id, TRANSITION_TYPED])?;
        }
    }
    Ok(())
}

/// `text` for a `LIKE` pattern with `\` as the escape character.
fn escape_like(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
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

    fn all(text: &str) -> HistoryQuery {
        HistoryQuery {
            text: text.into(),
            after: None,
            limit: 100,
        }
    }

    fn urls_in(page: &HistoryPage) -> Vec<&str> {
        page.visits.iter().map(|v| v.url.as_str()).collect()
    }

    #[test]
    fn queries_are_newest_first_and_search_titles_and_addresses() {
        let mut conn = db::open_in_memory();
        apply(
            &mut conn,
            &visit("https://a.test/rust", "Learning Rust", false),
            10,
        )
        .unwrap();
        apply(&mut conn, &visit("https://b.test/", "Bees", false), 20).unwrap();
        apply(
            &mut conn,
            &visit("https://c.test/100%_done", "Done", false),
            30,
        )
        .unwrap();

        let page = query(&conn, &all("")).unwrap();
        assert_eq!(
            urls_in(&page),
            [
                "https://c.test/100%_done",
                "https://b.test/",
                "https://a.test/rust"
            ]
        );
        assert!(!page.more);
        assert_eq!(
            urls_in(&query(&conn, &all("RUST")).unwrap()),
            ["https://a.test/rust"]
        );
        assert_eq!(
            urls_in(&query(&conn, &all("b.test")).unwrap()),
            ["https://b.test/"]
        );
        // `%` and `_` are matched literally, not as wildcards.
        assert_eq!(
            urls_in(&query(&conn, &all("0%_")).unwrap()),
            ["https://c.test/100%_done"]
        );
        assert!(query(&conn, &all("%")).unwrap().visits.len() == 1);
    }

    #[test]
    fn pages_continue_after_the_cursor_even_with_equal_times() {
        let mut conn = db::open_in_memory();
        for i in 0..5 {
            apply(
                &mut conn,
                &visit(&format!("https://{i}.test/"), "", false),
                100,
            )
            .unwrap();
        }
        let mut q = HistoryQuery {
            limit: 2,
            ..all("")
        };
        let mut seen = Vec::new();
        loop {
            let page = query(&conn, &q).unwrap();
            seen.extend(page.visits.iter().map(|v| v.visit));
            let last = page.visits.last().unwrap();
            q.after = Some(Cursor {
                time: last.time,
                visit: last.visit,
            });
            if !page.more {
                break;
            }
        }
        assert_eq!(seen, [5, 4, 3, 2, 1]);
    }

    #[test]
    fn results_carry_the_icons_of_their_sites() {
        let mut conn = db::open_in_memory();
        apply(&mut conn, &visit("https://a.test/x", "", false), 10).unwrap();
        let icon = HistoryWrite::Icon {
            host: "a.test".into(),
            png: vec![1, 2, 3],
        };
        apply(&mut conn, &icon, 10).unwrap();
        let page = query(&conn, &all("")).unwrap();
        assert_eq!(page.icons, vec![("a.test".to_owned(), vec![1, 2, 3])]);
    }

    #[test]
    fn deleting_visits_recounts_pages_and_drops_empty_ones() {
        let mut conn = db::open_in_memory();
        apply(&mut conn, &visit("https://a.test/", "A", true), 10).unwrap();
        apply(&mut conn, &visit("https://a.test/", "A", false), 20).unwrap();
        apply(&mut conn, &visit("https://b.test/", "B", false), 30).unwrap();
        // Visits 2 (a, link) and 3 (b); 99 doesn't exist.
        assert_eq!(delete_visits(&mut conn, &[2, 3, 99]).unwrap(), 2);
        assert_eq!(row(&conn, "https://a.test/"), ("A".into(), 1, 1, 10));
        let b: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM urls WHERE url = 'https://b.test/'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(b, 0);
    }

    #[test]
    fn history_older_than_90_days_expires() {
        let mut conn = db::open_in_memory();
        let now = 200 * DAY_MS;
        let old = now - (RETENTION_DAYS + 1) * DAY_MS;
        apply(&mut conn, &visit("https://old.test/", "", false), old).unwrap();
        apply(&mut conn, &visit("https://both.test/", "", true), old).unwrap();
        apply(
            &mut conn,
            &visit("https://both.test/", "", false),
            now - DAY_MS,
        )
        .unwrap();
        let icon = |host: &str| HistoryWrite::Icon {
            host: host.into(),
            png: vec![1],
        };
        apply(&mut conn, &icon("old.test"), old).unwrap();
        apply(&mut conn, &icon("both.test"), now).unwrap();

        assert_eq!(expire(&mut conn, now).unwrap(), 2);
        let urls = urls_in(&query(&conn, &all("")).unwrap())
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        assert_eq!(urls, ["https://both.test/"]);
        assert_eq!(row(&conn, "https://both.test/").1, 1);
        assert_eq!(
            row(&conn, "https://both.test/").2,
            0,
            "the typed visit expired"
        );
        let icons: Vec<String> = conn
            .prepare("SELECT host FROM favicons")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(icons, ["both.test"]);
    }

    /// Prints query times on 10 000 visits (the history page's worst case is a search that
    /// matches nothing: every row is scanned). Run with `--ignored --nocapture` in release.
    #[test]
    #[ignore = "timing; run by hand"]
    fn query_timing_on_10_000_visits() {
        let mut conn = db::open_in_memory();
        let tx = conn.transaction().unwrap();
        for i in 0..10_000i64 {
            let url = format!("https://site{}.test/page/{i}", i % 700);
            let title = format!("Page {i} about topic {}", i % 37);
            record_visit_in(&tx, &url, &title, i);
        }
        tx.commit().unwrap();
        for text in ["", "topic 3", "no such thing"] {
            let mut times: Vec<f64> = (0..50)
                .map(|_| {
                    let started = std::time::Instant::now();
                    query(&conn, &all(text)).unwrap();
                    started.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            times.sort_by(f64::total_cmp);
            println!(
                "search {text:?}: median {:.2} ms, p95 {:.2} ms",
                times[25], times[47]
            );
        }
    }

    fn record_visit_in(tx: &rusqlite::Transaction, url: &str, title: &str, now: i64) {
        let id: i64 = tx
            .query_row(
                "INSERT INTO urls (url, title, visit_count, last_visit) VALUES (?1, ?2, 1, ?3)
                 ON CONFLICT (url) DO UPDATE SET visit_count = visit_count + 1 RETURNING id",
                params![url, title, now],
                |r| r.get(0),
            )
            .unwrap();
        tx.execute(
            "INSERT INTO visits (url_id, visit_time, transition) VALUES (?1, ?2, 0)",
            params![id, now],
        )
        .unwrap();
    }
}
