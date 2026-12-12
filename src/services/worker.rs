//! The service worker thread (ADR 0008): owns the `drift.db` connection and runs jobs from the
//! UI thread in order, so no SQLite call ever runs on the UI thread. Jobs that answer put a
//! [`Reply`] in a queue and call `notify` (which posts a window message); the UI thread takes
//! the replies with [`ServiceWorker::take_replies`]. Dropping the worker runs the jobs already
//! queued, then stops it.
//!
//! If the database can't be opened the browser keeps working: writes are dropped and queries
//! answer [`HistoryReply::Failed`].

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{self, RecvTimeoutError, Sender},
    },
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use rusqlite::Connection;
use tracing::{error, info, warn};

use crate::{
    models::TabId,
    services::history::{self, HistoryPage, HistoryQuery, HistoryWrite},
    storage::db,
};

/// A job slower than this is logged: address bar suggestions (step 3) must answer within it.
const SLOW_JOB: Duration = Duration::from_millis(50);
/// Old history is removed when the database opens and then this often.
const EXPIRE_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// Who asked: the tab whose page sent the request, and the page's request id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReplyTo {
    pub tab: TabId,
    pub request: u64,
}

/// Work for the service thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Job {
    History(HistoryWrite),
    HistoryQuery { to: ReplyTo, query: HistoryQuery },
    HistoryDelete { to: ReplyTo, visits: Vec<i64> },
}

impl Job {
    /// For logs: never the URL, title or search text, which are private.
    fn name(&self) -> &'static str {
        match self {
            Self::History(HistoryWrite::Visit { .. }) => "record visit",
            Self::History(HistoryWrite::Title { .. }) => "update title",
            Self::History(HistoryWrite::Icon { .. }) => "store icon",
            Self::HistoryQuery { .. } => "history query",
            Self::HistoryDelete { .. } => "delete history",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryReply {
    Page(HistoryPage),
    Deleted(usize),
    /// The database is unavailable or the job failed (logged).
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub to: ReplyTo,
    pub reply: HistoryReply,
}

type Replies = Arc<Mutex<Vec<Reply>>>;

pub struct ServiceWorker {
    tx: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
    replies: Replies,
}

impl ServiceWorker {
    /// Starts the thread; the database is opened there, so this returns at once. `notify` is
    /// called on the worker thread after each reply is queued.
    pub fn start(db_path: PathBuf, notify: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel::<Job>();
        let replies = Replies::default();
        let out = replies.clone();
        let thread = std::thread::Builder::new()
            .name("drift-services".into())
            .spawn(move || {
                let mut conn = open(db_path);
                let mut next_expiry = Instant::now();
                loop {
                    if let Some(conn) = conn.as_mut()
                        && Instant::now() >= next_expiry
                    {
                        expire(conn);
                        next_expiry = Instant::now() + EXPIRE_EVERY;
                    }
                    let wait = next_expiry.saturating_duration_since(Instant::now());
                    match rx.recv_timeout(wait) {
                        Ok(job) => {
                            if let Some(reply) = run(conn.as_mut(), &job) {
                                lock(&out).push(reply);
                                notify();
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            });
        match thread {
            Ok(thread) => Self {
                tx: Some(tx),
                thread: Some(thread),
                replies,
            },
            Err(e) => {
                warn!(error = %e, "couldn't start the service thread; history won't be recorded");
                Self {
                    tx: None,
                    thread: None,
                    replies,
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

    /// The replies that arrived since the last call, oldest first.
    pub fn take_replies(&self) -> Vec<Reply> {
        std::mem::take(&mut *lock(&self.replies))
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

/// A panic while holding the lock can only come from `Vec::push` running out of memory; the
/// queue is still a valid `Vec`, so keep using it.
fn lock(replies: &Replies) -> std::sync::MutexGuard<'_, Vec<Reply>> {
    replies.lock().unwrap_or_else(PoisonError::into_inner)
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

fn expire(conn: &mut Connection) {
    let started = Instant::now();
    match history::expire(conn, unix_ms()) {
        Ok(removed) => info!(
            removed,
            ms = started.elapsed().as_millis(),
            "history older than {} days removed",
            history::RETENTION_DAYS
        ),
        Err(e) => warn!(error = %e, "couldn't remove old history"),
    }
}

/// Runs one job; returns its reply, if it has one.
fn run(conn: Option<&mut Connection>, job: &Job) -> Option<Reply> {
    let started = Instant::now();
    let now = unix_ms();
    let result = match conn {
        // A bug in one job must not stop the others (an open transaction rolls back on unwind).
        Some(conn) => {
            catch_unwind(AssertUnwindSafe(|| execute(conn, job, now))).unwrap_or_else(|_| {
                error!(job = job.name(), "service job panicked");
                Err(None)
            })
        }
        None => Err(None),
    };
    let elapsed = started.elapsed();
    if elapsed > SLOW_JOB {
        warn!(
            ms = elapsed.as_millis(),
            job = job.name(),
            "slow service job"
        );
    }
    let reply = match result {
        Ok(reply) => reply,
        Err(e) => {
            if let Some(e) = e {
                warn!(error = %e, job = job.name(), "service job failed");
            }
            Some(HistoryReply::Failed)
        }
    };
    let to = match job {
        Job::History(_) => return None,
        Job::HistoryQuery { to, .. } | Job::HistoryDelete { to, .. } => *to,
    };
    reply.map(|reply| Reply { to, reply })
}

/// The job's reply (`None` for writes). `Err(None)`: failed with nothing more to log (a panic,
/// already logged, or no database).
type Outcome = Result<Option<HistoryReply>, Option<rusqlite::Error>>;

fn execute(conn: &mut Connection, job: &Job, now: i64) -> Outcome {
    Ok(match job {
        Job::History(write) => {
            history::apply(conn, write, now)?;
            None
        }
        Job::HistoryQuery { query, .. } => Some(HistoryReply::Page(history::query(conn, query)?)),
        Job::HistoryDelete { visits, .. } => {
            Some(HistoryReply::Deleted(history::delete_visits(conn, visits)?))
        }
    })
}

fn unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn visit(url: &str) -> Job {
        Job::History(HistoryWrite::Visit {
            url: url.into(),
            title: String::new(),
            typed: false,
        })
    }

    fn query(request: u64) -> Job {
        Job::HistoryQuery {
            to: ReplyTo {
                tab: TabId(7),
                request,
            },
            query: HistoryQuery {
                text: String::new(),
                after: None,
                limit: 100,
            },
        }
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("drift-worker-{name}-{}", std::process::id()));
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

    #[test]
    fn runs_queued_jobs_in_order_and_replies_to_queries() {
        let dir = TempDir::new("order");
        let notified = Arc::new(AtomicUsize::new(0));
        let count = notified.clone();
        let worker = ServiceWorker::start(dir.0.join("drift.db"), move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
        for i in 0..50 {
            worker.send(visit(&format!("https://{}.test/", i % 5)));
        }
        worker.send(query(1));
        let replies = loop {
            let replies = worker.take_replies();
            if !replies.is_empty() {
                break replies;
            }
            std::thread::yield_now();
        };
        // The reply is queued just before `notify` runs; stopping the worker settles both.
        drop(worker);
        assert_eq!(notified.load(Ordering::SeqCst), 1);
        let [reply] = replies.as_slice() else {
            panic!("one reply expected: {replies:?}");
        };
        assert_eq!(reply.to.request, 1);
        let HistoryReply::Page(page) = &reply.reply else {
            panic!("a page of history expected");
        };
        // Written in order, so the query sees all 50 visits; 100 per page.
        assert_eq!(page.visits.len(), 50);
        assert!(!page.more);
    }

    #[test]
    fn a_database_that_wont_open_answers_queries_with_failed() {
        // A folder can't be opened as a database file.
        let dir = TempDir::new("bad");
        let worker = ServiceWorker::start(dir.0.clone(), || {});
        worker.send(visit("https://a.test/"));
        worker.send(query(2));
        let reply = loop {
            if let Some(reply) = worker.take_replies().pop() {
                break reply;
            }
            std::thread::yield_now();
        };
        assert_eq!(reply.reply, HistoryReply::Failed);
        drop(worker);
        assert!(dir.0.is_dir());
    }
}
