//! Downloads in `drift.db` (ADR 0014): one row per download, written when it starts and when its
//! state changes (not on every progress report). Runs on the service worker thread.

use std::sync::OnceLock;

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;

use crate::models::{DownloadError, DownloadId, DownloadState, file_name};

/// Rows kept: the list is for finding a file again, not an archive.
pub const RETENTION_DAYS: i64 = 90;
/// Rows sent to the downloads page at most.
pub const MAX_LISTED: usize = 1000;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// This process's run: rows written by an earlier run can't be running any more.
fn run() -> i64 {
    static RUN: OnceLock<i64> = OnceLock::new();
    *RUN.get_or_init(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64)
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadWrite {
    Started {
        key: DownloadId,
        url: String,
        path: String,
        mime: String,
        total: Option<u64>,
    },
    Changed {
        key: DownloadId,
        state: DownloadState,
        error: Option<DownloadError>,
        received: u64,
    },
    /// Removes finished downloads from the list (the files stay).
    Remove(Vec<i64>),
    /// Removes every finished download from the list.
    Clear,
}

impl DownloadWrite {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Started { .. } => "download started",
            Self::Changed { .. } => "download changed",
            Self::Remove(_) => "remove downloads",
            Self::Clear => "clear downloads",
        }
    }
}

/// A download as the downloads page shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadRow {
    pub id: i64,
    /// The engine's number while it is from this run (live updates use it).
    pub key: Option<u64>,
    pub url: String,
    pub path: String,
    pub file_name: String,
    pub state: DownloadState,
    pub error: Option<DownloadError>,
    pub received: u64,
    pub total: Option<u64>,
    pub started: i64,
    pub ended: Option<i64>,
}

pub fn apply(conn: &mut Connection, write: &DownloadWrite, now: i64) -> rusqlite::Result<()> {
    match write {
        DownloadWrite::Started {
            key,
            url,
            path,
            mime,
            total,
        } => {
            conn.execute(
                "INSERT OR REPLACE INTO downloads
                   (run, key, url, path, mime, total_bytes, state, started)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    run(),
                    key.0 as i64,
                    url,
                    path,
                    mime,
                    total.map(|t| t as i64),
                    DownloadState::InProgress.code(),
                    now
                ],
            )?;
        }
        DownloadWrite::Changed {
            key,
            state,
            error,
            received,
        } => {
            let ended = (!state.is_active()).then_some(now);
            let total = (*state == DownloadState::Completed).then_some(*received as i64);
            conn.execute(
                "UPDATE downloads SET state = ?3, error = ?4, received_bytes = ?5, ended = ?6,
                   total_bytes = COALESCE(?7, total_bytes)
                 WHERE run = ?1 AND key = ?2",
                params![
                    run(),
                    key.0 as i64,
                    state.code(),
                    error.map(DownloadError::code),
                    *received as i64,
                    ended,
                    total
                ],
            )?;
        }
        DownloadWrite::Remove(ids) => {
            let tx = conn.transaction()?;
            {
                let mut stmt = tx.prepare_cached(
                    "DELETE FROM downloads WHERE id = ?1 AND state NOT IN (0, 1)",
                )?;
                for id in ids {
                    stmt.execute([id])?;
                }
            }
            tx.commit()?;
        }
        DownloadWrite::Clear => {
            conn.execute("DELETE FROM downloads WHERE state NOT IN (0, 1)", [])?;
        }
    }
    Ok(())
}

/// At startup: downloads an earlier run left running or paused can't go on (the engine doesn't
/// resume across restarts), and rows past retention go.
pub fn tidy(conn: &Connection, now: i64) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE downloads SET state = ?1, error = ?2, ended = ?3
         WHERE state IN (0, 1) AND run <> ?4",
        params![
            DownloadState::Failed.code(),
            DownloadError::Shutdown.code(),
            now,
            run()
        ],
    )?;
    conn.execute(
        "DELETE FROM downloads WHERE started < ?1",
        [now - RETENTION_DAYS * DAY_MS],
    )?;
    Ok(())
}

/// Newest first.
pub fn list(conn: &Connection) -> rusqlite::Result<Vec<DownloadRow>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, run, key, url, path, state, error, received_bytes, total_bytes, started, ended
         FROM downloads ORDER BY started DESC, id DESC LIMIT ?1",
    )?;
    let current = run();
    stmt.query_map([MAX_LISTED as i64], |r| row(r, current))?
        .collect()
}

fn row(r: &Row<'_>, current: i64) -> rusqlite::Result<DownloadRow> {
    let path: String = r.get(4)?;
    Ok(DownloadRow {
        id: r.get(0)?,
        key: (r.get::<_, i64>(1)? == current)
            .then(|| r.get::<_, i64>(2).map(|k| k as u64))
            .transpose()?,
        url: r.get(3)?,
        file_name: file_name(&path).to_owned(),
        path,
        state: DownloadState::from_code(r.get(5)?).unwrap_or(DownloadState::Failed),
        error: r
            .get::<_, Option<i64>>(6)?
            .and_then(DownloadError::from_code),
        received: r.get::<_, i64>(7)?.max(0) as u64,
        total: r.get::<_, Option<i64>>(8)?.map(|t| t.max(0) as u64),
        started: r.get(9)?,
        ended: r.get(10)?,
    })
}

/// The saved file of a download in the list (for open and show in folder).
pub fn path(conn: &Connection, id: i64) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT path FROM downloads WHERE id = ?1", [id], |r| {
        r.get(0)
    })
    .optional()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::db;

    fn started(conn: &mut Connection, key: u64, now: i64) {
        let write = DownloadWrite::Started {
            key: DownloadId(key),
            url: format!("https://a.test/{key}.zip"),
            path: format!(r"C:\Downloads\{key}.zip"),
            mime: "application/zip".into(),
            total: Some(100),
        };
        apply(conn, &write, now).unwrap();
    }

    fn changed(conn: &mut Connection, key: u64, state: DownloadState, received: u64) {
        let write = DownloadWrite::Changed {
            key: DownloadId(key),
            state,
            error: None,
            received,
        };
        apply(conn, &write, 2_000).unwrap();
    }

    #[test]
    fn records_a_download_from_start_to_end() {
        let mut conn = db::open_in_memory();
        started(&mut conn, 1, 1_000);
        let rows = list(&conn).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].key, Some(1), "from this run");
        assert_eq!(rows[0].file_name, "1.zip");
        assert_eq!(rows[0].state, DownloadState::InProgress);
        changed(&mut conn, 1, DownloadState::Completed, 120);
        let row = &list(&conn).unwrap()[0];
        assert_eq!(row.state, DownloadState::Completed);
        assert_eq!(
            (row.received, row.total, row.ended),
            (120, Some(120), Some(2_000))
        );
        assert_eq!(
            path(&conn, row.id).unwrap().as_deref(),
            Some(r"C:\Downloads\1.zip")
        );
        assert_eq!(path(&conn, 999).unwrap(), None);
    }

    #[test]
    fn remove_and_clear_keep_running_downloads() {
        let mut conn = db::open_in_memory();
        started(&mut conn, 1, 1_000);
        started(&mut conn, 2, 1_001);
        started(&mut conn, 3, 1_002);
        changed(&mut conn, 2, DownloadState::Completed, 100);
        changed(&mut conn, 3, DownloadState::Cancelled, 10);
        let ids: Vec<i64> = list(&conn).unwrap().iter().map(|r| r.id).collect();
        apply(&mut conn, &DownloadWrite::Remove(ids), 3_000).unwrap();
        let left: Vec<Option<u64>> = list(&conn).unwrap().iter().map(|r| r.key).collect();
        assert_eq!(left, vec![Some(1)], "the running one stays");
        changed(&mut conn, 1, DownloadState::Failed, 50);
        apply(&mut conn, &DownloadWrite::Clear, 3_000).unwrap();
        assert!(list(&conn).unwrap().is_empty());
    }

    #[test]
    fn tidy_ends_earlier_runs_downloads_and_drops_old_rows() {
        let mut conn = db::open_in_memory();
        let now = 100 * DAY_MS;
        conn.execute(
            "INSERT INTO downloads (run, key, url, path, state, started)
             VALUES (1, 1, 'u', 'p', 0, ?1), (1, 2, 'u', 'p', 3, ?2)",
            params![now - DAY_MS, now - (RETENTION_DAYS + 1) * DAY_MS],
        )
        .unwrap();
        started(&mut conn, 7, now);
        tidy(&conn, now).unwrap();
        let rows = list(&conn).unwrap();
        assert_eq!(rows.len(), 2, "the old completed row is gone");
        let earlier = rows.iter().find(|r| r.key.is_none()).unwrap();
        assert_eq!(earlier.state, DownloadState::Failed);
        assert_eq!(earlier.error, Some(DownloadError::Shutdown));
        let current = rows.iter().find(|r| r.key == Some(7)).unwrap();
        assert_eq!(
            current.state,
            DownloadState::InProgress,
            "this run's stays running"
        );
    }
}
