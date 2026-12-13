//! `drift.db`: the SQLite database behind history (and later bookmarks, downloads and
//! permissions). Opened only on the service worker thread, never on the UI thread (ADR 0008).
//!
//! Migrations are numbered SQL files built into the exe. `PRAGMA user_version` records how many
//! have run; each runs in its own transaction, so a crash leaves the schema at a known version.

use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, ErrorCode};
use thiserror::Error;
use tracing::warn;

/// Every schema change, in order. Never edit one that has shipped; add a new file instead.
const MIGRATIONS: &[&str] = &[
    include_str!("migrations/0001_history.sql"),
    include_str!("migrations/0002_favicons.sql"),
    include_str!("migrations/0003_bookmarks.sql"),
    include_str!("migrations/0004_zoom.sql"),
    include_str!("migrations/0005_downloads.sql"),
    include_str!("migrations/0006_permissions.sql"),
    include_str!("migrations/0007_unconfirmed_downloads.sql"),
];

/// Another Drift (or a writer still finishing) may hold the file for a moment.
const BUSY_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Debug, Error)]
pub enum DbError {
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    /// Written by a newer Drift: opening it with this schema could lose data.
    #[error("drift.db has schema version {found}; this Drift supports up to {supported}")]
    TooNew { found: i64, supported: i64 },
    #[error("couldn't move the damaged drift.db aside: {0}")]
    MoveAside(std::io::Error),
}

impl DbError {
    /// The file isn't a usable database (as opposed to locked, missing access, disk full…).
    fn is_corrupt(&self) -> bool {
        matches!(
            self,
            Self::Sqlite(e) if matches!(
                e.sqlite_error_code(),
                Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
            )
        )
    }
}

/// Opens (or creates) the database at `path` and brings its schema up to date.
///
/// A damaged file is renamed to `drift.db.corrupt-<unix ms>` and a fresh one is created: the
/// browser keeps working, and the old file is kept for inspection. Any other error is returned
/// unchanged and nothing is moved, so a file that is only locked never loses its data.
pub fn open(path: &Path) -> Result<Connection, DbError> {
    match open_and_migrate(path) {
        Err(e) if e.is_corrupt() => {
            let aside = move_aside(path).map_err(DbError::MoveAside)?;
            warn!(error = %e, moved_to = %aside.display(), "drift.db was damaged; starting a new one");
            open_and_migrate(path)
        }
        result => result,
    }
}

/// The database of an InPrivate window (ADR 0018): a new one in memory, gone when Drift closes.
/// It starts with the site icons and zoom levels of `path`. Bookmarks are the exception: the
/// file's bookmarks table is attached in place of the in-memory one, so the bookmarks bar shows
/// them and a bookmark added in an InPrivate window is kept. Nothing else reaches the file.
pub fn open_private(path: &Path) -> Result<Connection, DbError> {
    // The file gets the current schema first: it may not exist yet, or be older.
    drop(open(path)?);
    let mut conn = Connection::open_in_memory()?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.pragma_update(None, "foreign_keys", true)?;
    migrate(&mut conn)?;
    conn.execute(
        "ATTACH DATABASE ?1 AS disk",
        [path.to_string_lossy().as_ref()],
    )?;
    // Unqualified names look in `main` first, then in attached databases: with `main.bookmarks`
    // gone, `bookmarks` means the file's table.
    conn.execute_batch(
        "INSERT INTO main.favicons SELECT * FROM disk.favicons;
         INSERT INTO main.zoom_levels SELECT * FROM disk.zoom_levels;
         DROP TABLE main.bookmarks;",
    )?;
    Ok(conn)
}

/// An empty database in memory, fully migrated (tests).
#[cfg(test)]
pub fn open_in_memory() -> Connection {
    let mut conn = Connection::open_in_memory().expect("in-memory SQLite always opens");
    conn.pragma_update(None, "foreign_keys", true)
        .expect("pragma on an in-memory database");
    migrate(&mut conn).expect("migrations apply to an empty database");
    conn
}

fn open_and_migrate(path: &Path) -> Result<Connection, DbError> {
    let mut conn = Connection::open(path)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    // WAL: writers don't block readers (suggestion queries while history is written).
    // NORMAL is durable across app crashes in WAL mode; only a power cut can lose the last
    // transactions, which is acceptable for history.
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", true)?;
    migrate(&mut conn)?;
    Ok(conn)
}

fn migrate(conn: &mut Connection) -> Result<(), DbError> {
    let supported = MIGRATIONS.len() as i64;
    let found: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if found > supported {
        return Err(DbError::TooNew { found, supported });
    }
    for (done, sql) in MIGRATIONS.iter().enumerate().skip(found as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        // The version lives in the file header and is part of the transaction.
        tx.pragma_update(None, "user_version", done as i64 + 1)?;
        tx.commit()?;
    }
    Ok(())
}

/// Renames the database and its WAL files out of the way; returns the database's new path.
fn move_aside(path: &Path) -> std::io::Result<PathBuf> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let with_suffix = |p: &Path, suffix: &str| {
        let mut name = p.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    };
    let aside = with_suffix(path, &format!(".corrupt-{stamp}"));
    std::fs::rename(path, &aside)?;
    for wal in ["-wal", "-shm"] {
        let from = with_suffix(path, wal);
        if from.exists() {
            let _ = std::fs::rename(&from, with_suffix(&aside, wal));
        }
    }
    Ok(aside)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("drift-db-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn version(conn: &Connection) -> i64 {
        conn.pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn creates_the_schema_and_reopening_changes_nothing() {
        let dir = TempDir::new("fresh");
        let path = dir.0.join("drift.db");
        {
            let conn = open(&path).unwrap();
            assert_eq!(version(&conn), MIGRATIONS.len() as i64);
            conn.execute(
                "INSERT INTO urls (url, last_visit) VALUES ('https://a.test/', 1)",
                [],
            )
            .unwrap();
        }
        let conn = open(&path).unwrap();
        assert_eq!(version(&conn), MIGRATIONS.len() as i64);
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM urls", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 1);
        let mode: String = conn
            .pragma_query_value(None, "journal_mode", |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
    }

    #[test]
    fn an_inprivate_database_keeps_only_bookmarks_on_disk() {
        let dir = TempDir::new("private");
        let path = dir.0.join("drift.db");
        {
            let conn = open(&path).unwrap();
            conn.execute_batch(
                "INSERT INTO urls (url, last_visit) VALUES ('https://old.test/', 1);
                 INSERT INTO favicons (host, png, updated) VALUES ('old.test', x'01', 1);
                 INSERT INTO zoom_levels (host, percent) VALUES ('old.test', 150);",
            )
            .unwrap();
        }
        let count = |conn: &Connection, sql: &str| -> i64 {
            conn.query_row(sql, [], |r| r.get(0)).unwrap()
        };
        {
            let private = open_private(&path).unwrap();
            assert_eq!(
                count(&private, "SELECT COUNT(*) FROM urls"),
                0,
                "no history"
            );
            assert_eq!(count(&private, "SELECT COUNT(*) FROM favicons"), 1);
            assert_eq!(count(&private, "SELECT COUNT(*) FROM zoom_levels"), 1);
            private
                .execute_batch(
                    "INSERT INTO urls (url, last_visit) VALUES ('https://secret.test/', 2);
                     INSERT INTO favicons (host, png, updated) VALUES ('secret.test', x'01', 2);
                     INSERT INTO zoom_levels (host, percent) VALUES ('secret.test', 200);
                     INSERT INTO bookmarks (parent_id, kind, title, url, position, created)
                     VALUES (1, 1, 'Kept', 'https://kept.test/', 0, 2);",
                )
                .unwrap();
        }
        let conn = open(&path).unwrap();
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM urls"), 1);
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM favicons WHERE host = 'secret.test'"
            ),
            0
        );
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM zoom_levels"), 1);
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM bookmarks WHERE url = 'https://kept.test/'"
            ),
            1
        );
    }

    #[test]
    fn refuses_a_database_from_a_newer_drift() {
        let dir = TempDir::new("newer");
        let path = dir.0.join("drift.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "user_version", 99).unwrap();
        }
        assert!(matches!(
            open(&path),
            Err(DbError::TooNew { found: 99, .. })
        ));
        assert!(path.exists(), "a newer database is left alone");
    }

    #[test]
    fn moves_a_damaged_file_aside_and_starts_fresh() {
        let dir = TempDir::new("corrupt");
        let path = dir.0.join("drift.db");
        std::fs::write(&path, vec![0x5a; 8192]).unwrap();
        let conn = open(&path).unwrap();
        assert_eq!(version(&conn), MIGRATIONS.len() as i64);
        let kept = std::fs::read_dir(&dir.0)
            .unwrap()
            .filter_map(Result::ok)
            .any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("drift.db.corrupt-")
            });
        assert!(kept, "the damaged file is kept for inspection");
    }

    #[test]
    fn deleting_a_url_deletes_its_visits() {
        let conn = open_in_memory();
        conn.execute_batch(
            "INSERT INTO urls (id, url, last_visit) VALUES (1, 'https://a.test/', 1);
             INSERT INTO visits (url_id, visit_time, transition) VALUES (1, 1, 0);
             DELETE FROM urls WHERE id = 1;",
        )
        .unwrap();
        let visits: i64 = conn
            .query_row("SELECT COUNT(*) FROM visits", [], |r| r.get(0))
            .unwrap();
        assert_eq!(visits, 0);
    }
}
