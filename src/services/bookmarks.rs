//! Bookmarks in `drift.db`: a tree of folders and pages under two fixed roots, the bookmarks bar
//! and "Other bookmarks". Runs on the service worker thread. After every change the worker sends
//! the whole tree to the UI thread as a [`Snapshot`], which the star button, the bookmarks bar and
//! the bookmarks page read without asking the database.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use tracing::debug;

use crate::{
    models::url_host,
    services::{
        history::{self, Candidate, clean_title, recordable_url},
        import::{self, Imported},
    },
};

/// The bookmarks bar folder.
pub const BAR: i64 = 1;
/// The "Other bookmarks" folder.
pub const OTHER: i64 = 2;

const KIND_FOLDER: i64 = 0;
const KIND_PAGE: i64 = 1;
/// Deeper folders are left out of the snapshot; it is built recursively. Nobody nests this deep,
/// and the rows stay in the database.
const MAX_DEPTH: usize = 64;
/// Bounds the walk up the tree when checking a move (the tree has no cycles unless damaged).
const MAX_WALK: usize = 10_000;

/// A change to the bookmarks, sent from the UI thread (star, bar, bookmarks page).
/// Requests that don't make sense (moving a root, a folder into itself, an address that can't be
/// bookmarked) change nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BookmarkWrite {
    /// Bookmarks `url` at the end of folder `parent`.
    Add {
        parent: i64,
        title: String,
        url: String,
    },
    /// Removes every bookmark of `url` (clicking the filled star).
    RemoveUrl { url: String },
    /// A new empty folder at the end of `parent`.
    AddFolder { parent: i64, title: String },
    /// A new title, and for a page a new address if `url` is given. The roots keep their names.
    Edit {
        id: i64,
        title: String,
        url: Option<String>,
    },
    /// Moves `id` into folder `parent` so that it ends up at `index` (clamped to the end).
    Move { id: i64, parent: i64, index: usize },
    /// Deletes these bookmarks, folders with everything in them. Not the roots.
    Delete { ids: Vec<i64> },
}

impl BookmarkWrite {
    /// For logs: never a URL or title.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Add { .. } => "add bookmark",
            Self::RemoveUrl { .. } => "remove bookmark",
            Self::AddFolder { .. } => "add bookmark folder",
            Self::Edit { .. } => "edit bookmark",
            Self::Move { .. } => "move bookmark",
            Self::Delete { .. } => "delete bookmarks",
        }
    }
}

/// A folder (`url` is `None`) or a page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bookmark {
    pub id: i64,
    pub title: String,
    pub url: Option<String>,
    /// In order; always empty for a page.
    pub children: Vec<Bookmark>,
}

impl Bookmark {
    pub fn is_folder(&self) -> bool {
        self.url.is_none()
    }
}

/// All bookmarks, as the UI thread sees them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub bar: Bookmark,
    pub other: Bookmark,
    /// Every bookmarked address (the star is filled for these).
    pub urls: HashSet<String>,
    /// Icons (PNG) of the sites of the pages directly on the bar, by host.
    pub icons: Vec<(String, Vec<u8>)>,
}

/// Applies one change. `now` is unix ms.
pub fn apply(conn: &mut Connection, write: &BookmarkWrite, now: i64) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    let changed = match write {
        BookmarkWrite::Add { parent, title, url } => match recordable_url(url) {
            Some(url) if is_folder(&tx, *parent)? => {
                let title = clean_title(title);
                let title = if title.is_empty() { url.clone() } else { title };
                insert(&tx, *parent, KIND_PAGE, &title, Some(&url), now)?;
                true
            }
            _ => false,
        },
        BookmarkWrite::RemoveUrl { url } => {
            let Some(url) = recordable_url(url) else {
                return Ok(());
            };
            let ids = {
                let mut stmt = tx.prepare("SELECT id FROM bookmarks WHERE url = ?1")?;
                stmt.query_map([&url], |r| r.get::<_, i64>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
            for id in &ids {
                delete(&tx, *id)?;
            }
            !ids.is_empty()
        }
        BookmarkWrite::AddFolder { parent, title } if is_folder(&tx, *parent)? => {
            let title = clean_title(title);
            let title = if title.is_empty() {
                "New folder".to_owned()
            } else {
                title
            };
            insert(&tx, *parent, KIND_FOLDER, &title, None, now)?;
            true
        }
        BookmarkWrite::AddFolder { .. } => false,
        BookmarkWrite::Edit { id, title, url } => edit(&tx, *id, title, url.as_deref())?,
        BookmarkWrite::Move { id, parent, index } => move_to(&tx, *id, *parent, *index)?,
        BookmarkWrite::Delete { ids } => {
            let mut any = false;
            for id in ids {
                any |= delete(&tx, *id)?;
            }
            any
        }
    };
    if changed {
        tx.commit()
    } else {
        debug!(write = write.name(), "bookmark change ignored");
        Ok(())
    }
}

fn is_root(id: i64) -> bool {
    id == BAR || id == OTHER
}

fn kind(tx: &Transaction, id: i64) -> rusqlite::Result<Option<i64>> {
    tx.query_row("SELECT kind FROM bookmarks WHERE id = ?1", [id], |r| {
        r.get(0)
    })
    .optional()
}

fn is_folder(tx: &Transaction, id: i64) -> rusqlite::Result<bool> {
    Ok(kind(tx, id)? == Some(KIND_FOLDER))
}

/// `(parent, position)`; the roots have no parent.
fn place(tx: &Transaction, id: i64) -> rusqlite::Result<Option<(Option<i64>, i64)>> {
    tx.query_row(
        "SELECT parent_id, position FROM bookmarks WHERE id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

fn child_count(tx: &Transaction, parent: i64) -> rusqlite::Result<i64> {
    tx.query_row(
        "SELECT count(*) FROM bookmarks WHERE parent_id = ?1",
        [parent],
        |r| r.get(0),
    )
}

fn insert(
    tx: &Transaction,
    parent: i64,
    kind: i64,
    title: &str,
    url: Option<&str>,
    now: i64,
) -> rusqlite::Result<i64> {
    let position = child_count(tx, parent)?;
    insert_at(tx, parent, position, kind, title, url, now)
}

/// Inserts at `position`, which must be the end of `parent`; returns the new id.
fn insert_at(
    tx: &Transaction,
    parent: i64,
    position: i64,
    kind: i64,
    title: &str,
    url: Option<&str>,
    now: i64,
) -> rusqlite::Result<i64> {
    tx.execute(
        "INSERT INTO bookmarks (parent_id, kind, title, url, position, created)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![parent, kind, title, url, position, now],
    )?;
    Ok(tx.last_insert_rowid())
}

/// Adds bookmarks from another browser in a new folder `title` at the end of the bar: the
/// bar's bookmarks, then "Other bookmarks" and "Mobile bookmarks" as folders in it (ADR 0021).
/// Returns the pages added; nothing at all is added if there are none.
pub fn import(
    conn: &mut Connection,
    title: &str,
    imported: &Imported,
    now: i64,
) -> rusqlite::Result<usize> {
    if imported.pages == 0 {
        return Ok(0);
    }
    let tx = conn.transaction()?;
    let folder = insert(&tx, BAR, KIND_FOLDER, &clean_title(title), None, now)?;
    let mut added = 0;
    let mut position = insert_items(&tx, folder, 0, &imported.bar, now, &mut added)?;
    for (name, items) in [
        ("Other bookmarks", &imported.other),
        ("Mobile bookmarks", &imported.mobile),
    ] {
        if !items.is_empty() {
            let sub = insert_at(&tx, folder, position, KIND_FOLDER, name, None, now)?;
            position += 1;
            insert_items(&tx, sub, 0, items, now, &mut added)?;
        }
    }
    tx.commit()?;
    Ok(added)
}

/// Inserts `items` into the empty end of `parent` from `position`; returns the next position.
fn insert_items(
    tx: &Transaction,
    parent: i64,
    mut position: i64,
    items: &[import::Item],
    now: i64,
    added: &mut usize,
) -> rusqlite::Result<i64> {
    for item in items {
        match item {
            import::Item::Page { title, url } => {
                let title = clean_title(title);
                let title = if title.is_empty() { url.clone() } else { title };
                insert_at(tx, parent, position, KIND_PAGE, &title, Some(url), now)?;
                *added += 1;
            }
            import::Item::Folder { title, children } => {
                let title = clean_title(title);
                let title = if title.is_empty() {
                    "New folder".to_owned()
                } else {
                    title
                };
                let id = insert_at(tx, parent, position, KIND_FOLDER, &title, None, now)?;
                insert_items(tx, id, 0, children, now, added)?;
            }
        }
        position += 1;
    }
    Ok(position)
}

/// Shifts the bookmarks after `position` in `parent` back by one.
fn close_gap(tx: &Transaction, parent: i64, position: i64) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE bookmarks SET position = position - 1 WHERE parent_id = ?1 AND position > ?2",
        params![parent, position],
    )?;
    Ok(())
}

fn delete(tx: &Transaction, id: i64) -> rusqlite::Result<bool> {
    let Some((Some(parent), position)) = place(tx, id)? else {
        // A root, or already gone (deleted with its folder earlier in the same request).
        return Ok(false);
    };
    // Foreign keys are on: the folder's contents go with it.
    tx.execute("DELETE FROM bookmarks WHERE id = ?1", [id])?;
    close_gap(tx, parent, position)?;
    Ok(true)
}

fn edit(tx: &Transaction, id: i64, title: &str, url: Option<&str>) -> rusqlite::Result<bool> {
    let title = clean_title(title);
    if is_root(id) || title.is_empty() {
        return Ok(false);
    }
    match kind(tx, id)? {
        Some(KIND_FOLDER) if url.is_none() => {
            tx.execute(
                "UPDATE bookmarks SET title = ?2 WHERE id = ?1",
                params![id, title],
            )?;
            Ok(true)
        }
        Some(KIND_PAGE) => {
            let url = match url {
                Some(url) => match recordable_url(url) {
                    Some(url) => Some(url),
                    None => return Ok(false),
                },
                None => None,
            };
            tx.execute(
                "UPDATE bookmarks SET title = ?2, url = COALESCE(?3, url) WHERE id = ?1",
                params![id, title, url],
            )?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn move_to(tx: &Transaction, id: i64, parent: i64, index: usize) -> rusqlite::Result<bool> {
    let Some((Some(old_parent), old_position)) = place(tx, id)? else {
        return Ok(false);
    };
    if !is_folder(tx, parent)? {
        return Ok(false);
    }
    // A folder can't go into itself or anything inside it.
    let mut at = Some(parent);
    for _ in 0..MAX_WALK {
        match at {
            Some(folder) if folder == id => return Ok(false),
            Some(folder) => at = place(tx, folder)?.and_then(|(up, _)| up),
            None => break,
        }
    }
    if at.is_some() {
        return Ok(false);
    }
    close_gap(tx, old_parent, old_position)?;
    let others: i64 = tx.query_row(
        "SELECT count(*) FROM bookmarks WHERE parent_id = ?1 AND id != ?2",
        params![parent, id],
        |r| r.get(0),
    )?;
    let index = i64::try_from(index).unwrap_or(i64::MAX).min(others);
    tx.execute(
        "UPDATE bookmarks SET position = position + 1
         WHERE parent_id = ?1 AND position >= ?2 AND id != ?3",
        params![parent, index, id],
    )?;
    tx.execute(
        "UPDATE bookmarks SET parent_id = ?2, position = ?3 WHERE id = ?1",
        params![id, parent, index],
    )?;
    Ok(true)
}

/// Reads the whole tree.
pub fn snapshot(conn: &Connection) -> rusqlite::Result<Snapshot> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, parent_id, title, url FROM bookmarks ORDER BY parent_id, position",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut urls = HashSet::new();
    let mut roots = HashMap::new();
    let mut children: HashMap<i64, Vec<Bookmark>> = HashMap::new();
    for (id, parent, title, url) in rows {
        if let Some(url) = &url {
            urls.insert(url.clone());
        }
        let node = Bookmark {
            id,
            title,
            url,
            children: Vec::new(),
        };
        match parent {
            Some(parent) => children.entry(parent).or_default().push(node),
            None => {
                roots.insert(id, node);
            }
        }
    }
    let mut root = |id| {
        let mut node = roots.remove(&id).unwrap_or(Bookmark {
            id,
            ..Bookmark::default()
        });
        fill(&mut node, &mut children, 0);
        node
    };
    let (bar, other) = (root(BAR), root(OTHER));
    let icons = history::icons_for(
        conn,
        bar.children
            .iter()
            .filter_map(|b| b.url.as_deref())
            .map(url_host),
    )?;
    Ok(Snapshot {
        bar,
        other,
        urls,
        icons,
    })
}

fn fill(node: &mut Bookmark, children: &mut HashMap<i64, Vec<Bookmark>>, depth: usize) {
    if depth >= MAX_DEPTH {
        return;
    }
    if let Some(mut kids) = children.remove(&node.id) {
        for kid in &mut kids {
            fill(kid, children, depth + 1);
        }
        node.children = kids;
    }
}

/// Bookmarks handed to the address bar's ranking; it keeps a handful.
const MAX_SUGGEST_CANDIDATES: u32 = 200;

/// Bookmarked pages whose address or bookmark title contains every word of `text`
/// (case-insensitive for ASCII), pages whose site starts with the first word first, with their
/// history counts for ranking (zero if never visited). An address bookmarked twice comes once,
/// with its first title. Empty `text` matches nothing.
pub fn suggest_candidates(conn: &Connection, text: &str) -> rusqlite::Result<Vec<Candidate>> {
    let terms = history::like_terms(text);
    let Some(first) = text.split_whitespace().next() else {
        return Ok(Vec::new());
    };
    // Filter and cut first, then look up history only for what's kept.
    let mut inner = String::from("SELECT id, url, title FROM bookmarks WHERE kind = 1");
    for i in 0..terms.len() {
        // Parameters 1 and 2 are the site prefixes; terms start at 3.
        let p = i + 3;
        inner.push_str(&format!(
            " AND (url LIKE ?{p} ESCAPE '\\' OR title LIKE ?{p} ESCAPE '\\')"
        ));
    }
    inner.push_str(&format!(
        " ORDER BY (url LIKE ?1 ESCAPE '\\' OR url LIKE ?2 ESCAPE '\\') DESC, id
         LIMIT {MAX_SUGGEST_CANDIDATES}"
    ));
    let sql = format!(
        "SELECT b.url, b.title, coalesce(u.visit_count, 0), coalesce(u.typed_count, 0),
                coalesce(u.last_visit, 0)
         FROM ({inner}) b LEFT JOIN urls u ON u.url = b.url"
    );
    let first = history::escape_like(first);
    let mut params: Vec<String> =
        vec![format!("http%://{first}%"), format!("http%://www.{first}%")];
    params.extend(terms);
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(params.iter()), |r| {
        Ok(Candidate {
            url: r.get(0)?,
            title: r.get(1)?,
            visit_count: r.get(2)?,
            typed_count: r.get(3)?,
            last_visit: r.get(4)?,
        })
    })?;
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for c in rows {
        let c = c?;
        if seen.insert(c.url.clone()) {
            found.push(c);
        }
    }
    Ok(found)
}

/// Hosts of every bookmarked page: their icons are kept however old (the bar shows them).
pub fn hosts(conn: &Connection) -> rusqlite::Result<HashSet<String>> {
    let mut stmt = conn.prepare_cached("SELECT url FROM bookmarks WHERE url IS NOT NULL")?;
    let urls = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut hosts = HashSet::new();
    for url in urls {
        hosts.insert(url_host(&url?));
    }
    Ok(hosts)
}

/// Whether a page directly on the bar is on `host` (its icon is in the snapshot).
pub fn bar_has_host(conn: &Connection, host: &str) -> rusqlite::Result<bool> {
    let mut stmt =
        conn.prepare_cached("SELECT url FROM bookmarks WHERE parent_id = ?1 AND url IS NOT NULL")?;
    let urls = stmt.query_map([BAR], |r| r.get::<_, String>(0))?;
    for url in urls {
        if url_host(&url?) == host {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::db;

    fn add(conn: &mut Connection, parent: i64, title: &str, url: &str) {
        let write = BookmarkWrite::Add {
            parent,
            title: title.into(),
            url: url.into(),
        };
        apply(conn, &write, 1).unwrap();
    }

    fn folder(conn: &mut Connection, parent: i64, title: &str) -> i64 {
        let write = BookmarkWrite::AddFolder {
            parent,
            title: title.into(),
        };
        apply(conn, &write, 1).unwrap();
        conn.last_insert_rowid()
    }

    #[test]
    fn import_adds_one_folder_at_the_end_of_the_bar() {
        let mut conn = db::open_in_memory();
        add(&mut conn, BAR, "mine", "https://mine.test/");
        let page = |title: &str, url: &str| import::Item::Page {
            title: title.into(),
            url: url.into(),
        };
        let imported = Imported {
            bar: vec![
                page("GitHub", "https://github.com/"),
                import::Item::Folder {
                    title: "Work".into(),
                    children: vec![page("", "https://docs.rs/")],
                },
            ],
            other: vec![page("Example", "https://example.com/")],
            mobile: Vec::new(),
            pages: 3,
        };
        assert_eq!(
            import(&mut conn, "Imported from Edge", &imported, 5).unwrap(),
            3
        );
        let s = snapshot(&conn).unwrap();
        assert_eq!(titles(&s.bar), ["mine", "Imported from Edge"]);
        let folder = &s.bar.children[1];
        assert_eq!(titles(folder), ["GitHub", "Work", "Other bookmarks"]);
        assert_eq!(titles(&folder.children[1]), ["https://docs.rs/"]);
        assert_eq!(titles(&folder.children[2]), ["Example"]);
        assert!(s.urls.contains("https://example.com/"));
        assert_dense(&conn);

        assert_eq!(
            import(&mut conn, "Empty", &Imported::default(), 6).unwrap(),
            0
        );
        assert_eq!(snapshot(&conn).unwrap().bar.children.len(), 2);
    }

    fn titles(b: &Bookmark) -> Vec<&str> {
        b.children.iter().map(|c| c.title.as_str()).collect()
    }

    /// Every folder's positions are exactly 0..n.
    fn assert_dense(conn: &Connection) {
        let gaps: i64 = conn
            .query_row(
                "SELECT count(*) FROM (SELECT parent_id, count(*) AS n, max(position) AS m,
                 count(DISTINCT position) AS d FROM bookmarks WHERE parent_id IS NOT NULL
                 GROUP BY parent_id) WHERE m != n - 1 OR d != n",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(gaps, 0, "positions must be 0..n in every folder");
    }

    #[test]
    fn starts_with_two_empty_roots() {
        let conn = db::open_in_memory();
        let s = snapshot(&conn).unwrap();
        assert_eq!((s.bar.id, s.bar.title.as_str()), (BAR, "Bookmarks bar"));
        assert_eq!(
            (s.other.id, s.other.title.as_str()),
            (OTHER, "Other bookmarks")
        );
        assert!(s.bar.children.is_empty() && s.other.children.is_empty() && s.urls.is_empty());
    }

    #[test]
    fn adds_pages_in_order_and_cleans_addresses() {
        let mut conn = db::open_in_memory();
        add(&mut conn, BAR, " GitHub ", "https://github.com/");
        add(&mut conn, BAR, "", "https://user:pw@example.com/a");
        add(&mut conn, BAR, "Internal", "drift://history");
        let s = snapshot(&conn).unwrap();
        assert_eq!(titles(&s.bar), ["GitHub", "https://example.com/a"]);
        assert_eq!(
            s.bar.children[1].url.as_deref(),
            Some("https://example.com/a")
        );
        assert!(s.urls.contains("https://github.com/"));
        assert!(s.urls.contains("https://example.com/a"));
        assert!(!s.urls.contains("https://github.com/x"));
        assert_dense(&conn);
    }

    #[test]
    fn remove_url_removes_every_copy_and_closes_gaps() {
        let mut conn = db::open_in_memory();
        add(&mut conn, BAR, "a", "https://a.test/");
        add(&mut conn, BAR, "b", "https://b.test/");
        add(&mut conn, BAR, "c", "https://c.test/");
        add(&mut conn, OTHER, "b again", "https://b.test/");
        let write = BookmarkWrite::RemoveUrl {
            url: "https://b.test/".into(),
        };
        apply(&mut conn, &write, 2).unwrap();
        let s = snapshot(&conn).unwrap();
        assert_eq!(titles(&s.bar), ["a", "c"]);
        assert!(s.other.children.is_empty());
        assert!(!s.urls.contains("https://b.test/"));
        assert_dense(&conn);
    }

    #[test]
    fn folders_nest_and_delete_with_their_contents() {
        let mut conn = db::open_in_memory();
        let work = folder(&mut conn, BAR, "Work");
        let docs = folder(&mut conn, work, "");
        add(&mut conn, docs, "Spec", "https://spec.test/");
        add(&mut conn, BAR, "After", "https://after.test/");
        let s = snapshot(&conn).unwrap();
        assert_eq!(titles(&s.bar), ["Work", "After"]);
        assert!(s.bar.children[0].is_folder());
        assert_eq!(s.bar.children[0].children[0].title, "New folder");
        assert_eq!(s.bar.children[0].children[0].children[0].title, "Spec");

        let write = BookmarkWrite::Delete {
            ids: vec![docs, work, BAR, OTHER],
        };
        apply(&mut conn, &write, 2).unwrap();
        let s = snapshot(&conn).unwrap();
        assert_eq!(titles(&s.bar), ["After"]);
        assert!(!s.urls.contains("https://spec.test/"));
        let left: i64 = conn
            .query_row("SELECT count(*) FROM bookmarks", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 3, "the two roots and one page");
        assert_dense(&conn);
    }

    #[test]
    fn moves_within_and_between_folders() {
        let mut conn = db::open_in_memory();
        for name in ["a", "b", "c", "d"] {
            add(&mut conn, BAR, name, &format!("https://{name}.test/"));
        }
        let ids: Vec<i64> = snapshot(&conn)
            .unwrap()
            .bar
            .children
            .iter()
            .map(|b| b.id)
            .collect();
        let mv = |conn: &mut Connection, id, parent, index| {
            apply(conn, &BookmarkWrite::Move { id, parent, index }, 2).unwrap();
            assert_dense(conn);
            snapshot(conn).unwrap()
        };
        // "a" to the end of its own folder, then back to the front.
        assert_eq!(
            titles(&mv(&mut conn, ids[0], BAR, 3).bar),
            ["b", "c", "d", "a"]
        );
        assert_eq!(
            titles(&mv(&mut conn, ids[0], BAR, 0).bar),
            ["a", "b", "c", "d"]
        );
        // An index past the end means the end.
        assert_eq!(
            titles(&mv(&mut conn, ids[1], BAR, 99).bar),
            ["a", "c", "d", "b"]
        );
        // To another folder.
        let s = mv(&mut conn, ids[2], OTHER, 0);
        assert_eq!(
            (titles(&s.bar), titles(&s.other)),
            (vec!["a", "d", "b"], vec!["c"])
        );
    }

    #[test]
    fn refuses_moves_that_break_the_tree() {
        let mut conn = db::open_in_memory();
        let outer = folder(&mut conn, BAR, "outer");
        let inner = folder(&mut conn, outer, "inner");
        add(&mut conn, BAR, "page", "https://p.test/");
        let page = conn.last_insert_rowid();
        let before = snapshot(&conn).unwrap();
        for (id, parent) in [
            (outer, outer),
            (outer, inner),
            (BAR, OTHER),
            (inner, page),
            (page, 999),
        ] {
            apply(
                &mut conn,
                &BookmarkWrite::Move {
                    id,
                    parent,
                    index: 0,
                },
                2,
            )
            .unwrap();
        }
        assert_eq!(snapshot(&conn).unwrap(), before);
    }

    #[test]
    fn edits_titles_and_addresses_but_not_roots() {
        let mut conn = db::open_in_memory();
        add(&mut conn, BAR, "Old", "https://old.test/");
        let page = conn.last_insert_rowid();
        let edit = |conn: &mut Connection, id, title: &str, url: Option<&str>| {
            let write = BookmarkWrite::Edit {
                id,
                title: title.into(),
                url: url.map(Into::into),
            };
            apply(conn, &write, 2).unwrap();
        };
        edit(&mut conn, page, "New", Some("https://new.test/"));
        edit(&mut conn, page, "Newer", None);
        edit(&mut conn, page, "Bad", Some("javascript:alert(1)"));
        edit(&mut conn, page, "  ", None);
        edit(&mut conn, BAR, "Renamed bar", None);
        let s = snapshot(&conn).unwrap();
        assert_eq!(s.bar.title, "Bookmarks bar");
        assert_eq!(s.bar.children[0].title, "Newer");
        assert_eq!(s.bar.children[0].url.as_deref(), Some("https://new.test/"));
        assert!(!s.urls.contains("https://old.test/"));
    }

    #[test]
    fn snapshot_carries_icons_of_bar_sites_only() {
        let mut conn = db::open_in_memory();
        add(&mut conn, BAR, "a", "https://a.test/x");
        add(&mut conn, OTHER, "b", "https://b.test/");
        for host in ["a.test", "b.test"] {
            let write = history::HistoryWrite::Icon {
                host: host.into(),
                png: vec![1, 2, 3],
            };
            history::apply(&mut conn, &write, 1).unwrap();
        }
        let s = snapshot(&conn).unwrap();
        assert_eq!(s.icons, vec![("a.test".to_owned(), vec![1, 2, 3])]);
        assert!(bar_has_host(&conn, "a.test").unwrap());
        assert!(!bar_has_host(&conn, "b.test").unwrap());
        let hosts = hosts(&conn).unwrap();
        assert!(hosts.contains("a.test") && hosts.contains("b.test"));
    }

    fn visit(conn: &mut Connection, url: &str, typed: bool) {
        let write = history::HistoryWrite::Visit {
            url: url.into(),
            title: String::new(),
            typed,
        };
        history::apply(conn, &write, 5).unwrap();
    }

    #[test]
    fn suggestions_match_every_word_in_title_or_address_with_history_counts() {
        let mut conn = db::open_in_memory();
        add(
            &mut conn,
            BAR,
            "Rust book",
            "https://doc.rust-lang.org/book/",
        );
        add(
            &mut conn,
            OTHER,
            "Same page again",
            "https://doc.rust-lang.org/book/",
        );
        add(&mut conn, OTHER, "100% cotton", "https://shop.test/");
        let work = folder(&mut conn, BAR, "Rust folder");
        add(&mut conn, work, "Crates", "https://crates.io/");
        visit(&mut conn, "https://doc.rust-lang.org/book/", true);
        visit(&mut conn, "https://doc.rust-lang.org/book/", false);

        let found = suggest_candidates(&conn, "RUST book").unwrap();
        assert_eq!(
            found.len(),
            1,
            "a page bookmarked twice comes once: {found:?}"
        );
        assert_eq!(found[0].url, "https://doc.rust-lang.org/book/");
        assert_eq!(found[0].title, "Rust book");
        assert_eq!((found[0].visit_count, found[0].typed_count), (2, 1));

        // Never visited: zero counts. Folders never match.
        let found = suggest_candidates(&conn, "crates").unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].visit_count, found[0].last_visit), (0, 0));
        assert!(suggest_candidates(&conn, "folder").unwrap().is_empty());

        // % and _ are plain characters; empty text matches nothing.
        assert_eq!(suggest_candidates(&conn, "100%").unwrap().len(), 1);
        assert!(suggest_candidates(&conn, "1_0").unwrap().is_empty());
        assert!(suggest_candidates(&conn, "  ").unwrap().is_empty());
    }

    #[test]
    #[ignore = "timing; run by hand"]
    fn suggestion_timing_on_5_000_bookmarks() {
        let mut conn = db::open_in_memory();
        let tx = conn.transaction().unwrap();
        for i in 0..5_000i64 {
            let url = format!("https://site{}.test/page/{i}", i % 700);
            let title = format!("Page {i} about topic {}", i % 37);
            insert(&tx, BAR + i % 2, KIND_PAGE, &title, Some(&url), i).unwrap();
        }
        tx.commit().unwrap();
        for text in ["s", "topic 3", "no such thing"] {
            let mut times: Vec<f64> = (0..50)
                .map(|_| {
                    let started = std::time::Instant::now();
                    let found = suggest_candidates(&conn, text).unwrap();
                    let _ = history::rank(found, text, 10_000);
                    started.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            times.sort_by(f64::total_cmp);
            println!(
                "{text:>14}: median {:.2} ms, p95 {:.2} ms",
                times[25], times[47]
            );
        }
        let started = std::time::Instant::now();
        let snapshot = snapshot(&conn).unwrap();
        println!(
            "snapshot of 5 000: {:.2} ms ({} on the bar)",
            started.elapsed().as_secs_f64() * 1000.0,
            snapshot.bar.children.len()
        );
    }
}
