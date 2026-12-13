//! Downloads in `drift.db` (ADR 0014): one row per download, written when it starts and when its
//! state changes (not on every progress report). Runs on the service worker thread.

use std::{path::Path, sync::OnceLock};

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;
use tracing::warn;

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
        /// Where a dangerous file goes once kept (ADR 0016).
        keep_as: Option<String>,
        mime: String,
        total: Option<u64>,
    },
    /// A dangerous download the user discarded: its file is deleted.
    Discard { key: DownloadId },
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
            Self::Discard { .. } => "discard download",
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
            keep_as,
            mime,
            total,
        } => {
            conn.execute(
                "INSERT OR REPLACE INTO downloads
                   (run, key, url, path, mime, total_bytes, state, started, keep_as)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    run(),
                    key.0 as i64,
                    url,
                    path,
                    mime,
                    total.map(|t| t as i64),
                    DownloadState::InProgress.code(),
                    now,
                    keep_as
                ],
            )?;
        }
        DownloadWrite::Discard { key } => {
            let unconfirmed: Option<(String, String)> = conn
                .query_row(
                    "SELECT path, keep_as FROM downloads
                     WHERE run = ?1 AND key = ?2 AND keep_as IS NOT NULL",
                    params![run(), key.0 as i64],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((path, keep_as)) = unconfirmed {
                delete_unconfirmed(&path);
                conn.execute(
                    "UPDATE downloads SET state = ?3, path = ?4, keep_as = NULL, ended = ?5
                     WHERE run = ?1 AND key = ?2",
                    params![
                        run(),
                        key.0 as i64,
                        DownloadState::Cancelled.code(),
                        keep_as,
                        now
                    ],
                )?;
            }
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
                    "DELETE FROM downloads
                     WHERE id = ?1 AND state NOT IN (0, 1) AND keep_as IS NULL",
                )?;
                for id in ids {
                    stmt.execute([id])?;
                }
            }
            tx.commit()?;
        }
        DownloadWrite::Clear => {
            // A dangerous file waiting to be kept stays listed, so it is deleted if nobody does.
            conn.execute(
                "DELETE FROM downloads WHERE state NOT IN (0, 1) AND keep_as IS NULL",
                [],
            )?;
        }
    }
    Ok(())
}

/// Deletes the temporary file of a dangerous download; a file already gone is fine.
fn delete_unconfirmed(path: &str) {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => warn!(error = %e, "couldn't delete a discarded download"),
    }
}

/// `path`, or `name (1).ext`, `name (2).ext`… if a file of that name exists.
fn free_path(path: &str) -> String {
    if !Path::new(path).exists() {
        return path.to_owned();
    }
    let name = file_name(path);
    let folder = &path[..path.len() - name.len()];
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    (1..1000)
        .map(|n| format!("{folder}{stem} ({n}){ext}"))
        .find(|p| !Path::new(p).exists())
        .unwrap_or_else(|| path.to_owned())
}

/// "Clear browsing data" (ADR 0017): removes the finished downloads started since `since` (Unix
/// ms; 0 for all) from the list, as "Clear list" does. Returns the keys of this run's ones,
/// which the browser also holds. Files stay.
pub fn clear_since(conn: &Connection, since: i64) -> rusqlite::Result<Vec<u64>> {
    let mut stmt = conn.prepare(
        "DELETE FROM downloads
         WHERE state NOT IN (0, 1) AND keep_as IS NULL AND started >= ?1
         RETURNING run, key",
    )?;
    let rows = stmt.query_map([since], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
    let mut keys = Vec::new();
    for row in rows {
        let (from, key) = row?;
        if from == run() {
            keys.push(key as u64);
        }
    }
    Ok(keys)
}

/// The user kept a dangerous download of this run: its file gets its real name (or a free one
/// next to it). The path it now has, or `None` if it couldn't be renamed (logged).
pub fn keep(conn: &Connection, key: DownloadId) -> rusqlite::Result<Option<String>> {
    let unconfirmed: Option<(String, String)> = conn
        .query_row(
            "SELECT path, keep_as FROM downloads
             WHERE run = ?1 AND key = ?2 AND keep_as IS NOT NULL",
            params![run(), key.0 as i64],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((from, to)) = unconfirmed else {
        return Ok(None);
    };
    let to = free_path(&to);
    if let Err(e) = std::fs::rename(&from, &to) {
        warn!(error = %e, "couldn't give a kept download its name");
        return Ok(None);
    }
    conn.execute(
        "UPDATE downloads SET path = ?3, keep_as = NULL WHERE run = ?1 AND key = ?2",
        params![run(), key.0 as i64, to],
    )?;
    Ok(Some(to))
}

/// At startup: downloads an earlier run left running or paused can't go on (the engine doesn't
/// resume across restarts), and rows past retention go.
pub fn tidy(conn: &Connection, now: i64) -> rusqlite::Result<()> {
    // Dangerous files an earlier run never kept are deleted, as in other browsers.
    let unconfirmed: Vec<(i64, String)> = conn
        .prepare("SELECT id, path FROM downloads WHERE keep_as IS NOT NULL AND run <> ?1")?
        .query_map([run()], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, path) in unconfirmed {
        delete_unconfirmed(&path);
        conn.execute(
            "UPDATE downloads SET state = ?2, path = keep_as, keep_as = NULL,
               ended = COALESCE(ended, ?3)
             WHERE id = ?1",
            params![id, DownloadState::Cancelled.code(), now],
        )?;
    }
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
        "SELECT id, run, key, url, path, state, error, received_bytes, total_bytes, started, ended,
           keep_as
         FROM downloads ORDER BY started DESC, id DESC LIMIT ?1",
    )?;
    let current = run();
    stmt.query_map([MAX_LISTED as i64], |r| row(r, current))?
        .collect()
}

fn row(r: &Row<'_>, current: i64) -> rusqlite::Result<DownloadRow> {
    let path: String = r.get(4)?;
    // A dangerous file not kept yet is listed under its real name.
    let shown: Option<String> = r.get(11)?;
    Ok(DownloadRow {
        id: r.get(0)?,
        key: (r.get::<_, i64>(1)? == current)
            .then(|| r.get::<_, i64>(2).map(|k| k as u64))
            .transpose()?,
        url: r.get(3)?,
        file_name: file_name(shown.as_deref().unwrap_or(&path)).to_owned(),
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
    // A dangerous file nobody kept yet isn't opened.
    conn.query_row(
        "SELECT path FROM downloads WHERE id = ?1 AND keep_as IS NULL",
        [id],
        |r| r.get(0),
    )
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
            keep_as: None,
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
    fn clearing_since_a_time_keeps_older_and_running_downloads() {
        let mut conn = db::open_in_memory();
        for (key, at) in [(1, 1_000), (2, 5_000), (3, 6_000)] {
            started(&mut conn, key, at);
        }
        changed(&mut conn, 1, DownloadState::Completed, 100);
        changed(&mut conn, 2, DownloadState::Completed, 100);
        assert_eq!(clear_since(&conn, 4_000).unwrap(), vec![2]);
        let left: Vec<_> = list(&conn).unwrap().iter().map(|r| r.key).collect();
        assert_eq!(
            left.len(),
            2,
            "the older one and the running one stay: {left:?}"
        );
        assert!(left.contains(&Some(1)) && left.contains(&Some(3)));
        assert_eq!(clear_since(&conn, 0).unwrap(), vec![1]);
    }

    /// A completed dangerous download of this run, saved in `dir` under a temporary name.
    fn unconfirmed(conn: &mut Connection, dir: &Path, key: u64) -> (String, String) {
        let temp = dir.join(format!("Unconfirmed {key}.download"));
        std::fs::write(&temp, b"x").unwrap();
        let (temp, real) = (
            temp.display().to_string(),
            dir.join("setup.exe").display().to_string(),
        );
        let write = DownloadWrite::Started {
            key: DownloadId(key),
            url: "https://a.test/setup.exe".into(),
            path: temp.clone(),
            keep_as: Some(real.clone()),
            mime: String::new(),
            total: Some(1),
        };
        apply(conn, &write, 1_000).unwrap();
        changed(conn, key, DownloadState::Completed, 1);
        (temp, real)
    }

    #[test]
    fn dangerous_downloads_are_kept_under_a_free_name_or_discarded() {
        let dir = std::env::temp_dir().join(format!("drift-unconfirmed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut conn = db::open_in_memory();
        let (temp, real) = unconfirmed(&mut conn, &dir, 1);
        let row = &list(&conn).unwrap()[0];
        assert_eq!(row.file_name, "setup.exe", "listed under its real name");
        assert_eq!(
            path(&conn, row.id).unwrap(),
            None,
            "not opened before it is kept"
        );
        std::fs::write(&real, b"older").unwrap();
        let kept = keep(&conn, DownloadId(1)).unwrap().unwrap();
        assert_eq!(kept, dir.join("setup (1).exe").display().to_string());
        assert!(!Path::new(&temp).exists() && Path::new(&kept).exists());
        assert_eq!(path(&conn, row.id).unwrap().as_deref(), Some(kept.as_str()));
        assert_eq!(keep(&conn, DownloadId(1)).unwrap(), None, "kept once");

        let (temp, _) = unconfirmed(&mut conn, &dir, 2);
        apply(
            &mut conn,
            &DownloadWrite::Discard { key: DownloadId(2) },
            3_000,
        )
        .unwrap();
        assert!(!Path::new(&temp).exists());
        let row = &list(&conn).unwrap()[0];
        assert_eq!(
            (row.state, row.file_name.as_str()),
            (DownloadState::Cancelled, "setup.exe")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tidy_deletes_dangerous_files_an_earlier_run_never_kept() {
        let dir = std::env::temp_dir().join(format!("drift-tidy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let temp = dir.join("Unconfirmed 7.download");
        std::fs::write(&temp, b"x").unwrap();
        let conn = db::open_in_memory();
        conn.execute(
            "INSERT INTO downloads (run, key, url, path, state, started, ended, keep_as)
             VALUES (0, 1, 'https://a.test/x.exe', ?1, 3, 1000, 1500, 'C:\\x.exe')",
            [temp.display().to_string()],
        )
        .unwrap();
        tidy(&conn, 2_000).unwrap();
        assert!(!temp.exists());
        let row = &list(&conn).unwrap()[0];
        assert_eq!(
            (row.state, row.file_name.as_str()),
            (DownloadState::Cancelled, "x.exe")
        );
        assert_eq!(row.ended, Some(1500));
        let _ = std::fs::remove_dir_all(&dir);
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
