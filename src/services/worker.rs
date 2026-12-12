//! The service worker thread (ADR 0008): owns the `drift.db` connection and runs jobs from the
//! UI thread in order, so no SQLite call ever runs on the UI thread. Dropping the worker runs
//! the jobs already queued, then stops it.
//!
//! If the database can't be opened the browser keeps working: jobs are dropped and history
//! isn't recorded for this run.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::mpsc::{self, Sender},
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use rusqlite::Connection;
use tracing::{error, info, warn};

use crate::{
    services::history::{self, HistoryWrite},
    storage::db,
};

/// A job slower than this is logged: the reply-based jobs to come (address bar suggestions)
/// have to answer within 50 ms.
const SLOW_JOB: Duration = Duration::from_millis(50);

/// Work for the service thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Job {
    History(HistoryWrite),
}

impl Job {
    /// For logs: never the URL or title, which are private.
    fn name(&self) -> &'static str {
        match self {
            Self::History(HistoryWrite::Visit { .. }) => "record visit",
            Self::History(HistoryWrite::Title { .. }) => "update title",
        }
    }
}

pub struct ServiceWorker {
    tx: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl ServiceWorker {
    /// Starts the thread; the database is opened there, so this returns at once.
    pub fn start(db_path: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel::<Job>();
        let thread = std::thread::Builder::new()
            .name("drift-services".into())
            .spawn(move || {
                let mut conn = open(db_path);
                while let Ok(job) = rx.recv() {
                    if let Some(conn) = conn.as_mut() {
                        run(conn, &job);
                    }
                }
            });
        match thread {
            Ok(thread) => Self {
                tx: Some(tx),
                thread: Some(thread),
            },
            Err(e) => {
                warn!(error = %e, "couldn't start the service thread; history won't be recorded");
                Self {
                    tx: None,
                    thread: None,
                }
            }
        }
    }

    /// Queues a job; never blocks.
    pub fn send(&self, job: Job) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(job);
        }
    }
}

impl Drop for ServiceWorker {
    fn drop(&mut self) {
        // Closing the channel lets the thread finish the queued jobs and exit.
        drop(self.tx.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn open(path: PathBuf) -> Option<Connection> {
    let started = Instant::now();
    match db::open(&path) {
        Ok(conn) => {
            info!(ms = started.elapsed().as_millis(), "drift.db opened");
            Some(conn)
        }
        Err(e) => {
            warn!(error = %e, "couldn't open drift.db; history won't be recorded this time");
            None
        }
    }
}

fn run(conn: &mut Connection, job: &Job) {
    let started = Instant::now();
    let now = unix_ms();
    // A bug in one job must not stop the others (any open transaction rolls back on unwind).
    let result = catch_unwind(AssertUnwindSafe(|| match job {
        Job::History(write) => history::apply(conn, write, now),
    }));
    match result {
        Ok(Ok(())) => {}
        Ok(Err(e)) => warn!(error = %e, job = job.name(), "service job failed"),
        Err(_) => error!(job = job.name(), "service job panicked"),
    }
    let elapsed = started.elapsed();
    if elapsed > SLOW_JOB {
        warn!(
            ms = elapsed.as_millis(),
            job = job.name(),
            "slow service job"
        );
    }
}

fn unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visit(url: &str) -> Job {
        Job::History(HistoryWrite::Visit {
            url: url.into(),
            title: String::new(),
            typed: false,
        })
    }

    #[test]
    fn runs_queued_jobs_before_stopping() {
        let dir = std::env::temp_dir().join(format!("drift-worker-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("drift.db");
        {
            let worker = ServiceWorker::start(path.clone());
            for i in 0..50 {
                worker.send(visit(&format!("https://{}.test/", i % 5)));
            }
        }
        let conn = db::open(&path).unwrap();
        let (urls, visits): (i64, i64) = conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM urls), (SELECT COUNT(*) FROM visits)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((urls, visits), (5, 50));
        drop(conn);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_database_that_wont_open_drops_jobs_without_hanging() {
        // A folder can't be opened as a database file.
        let dir = std::env::temp_dir().join(format!("drift-worker-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        {
            let worker = ServiceWorker::start(dir.clone());
            worker.send(visit("https://a.test/"));
        }
        assert!(dir.is_dir());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
