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
        atomic::{AtomicU64, Ordering},
        mpsc::{self, RecvTimeoutError, Sender},
    },
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use rusqlite::Connection;
use tracing::{error, info, warn};

use crate::{
    models::{DownloadId, ImportBrowser, PermissionKind, PermissionState, TabId, url_host},
    platform,
    services::{
        bookmarks::{self, BookmarkWrite, Snapshot},
        downloads::{self, DownloadRow, DownloadWrite},
        history::{self, Candidate, HistoryPage, HistoryQuery, HistoryWrite},
        import,
        permissions::{self, SitePermission},
        zoom,
    },
    storage::{
        db,
        settings::{self, Settings},
    },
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
    HistoryQuery {
        to: ReplyTo,
        query: HistoryQuery,
    },
    HistoryDelete {
        to: ReplyTo,
        visits: Vec<i64>,
    },
    /// Address bar suggestions for `text`. Skipped if a newer one was sent meanwhile.
    Suggest {
        generation: u64,
        text: String,
    },
    /// Answered with the new [`Reply::Bookmarks`] snapshot.
    Bookmarks(BookmarkWrite),
    /// Remembers the page zoom for a site (100 % forgets it).
    SetZoom {
        host: String,
        percent: u16,
    },
    /// "Clear browsing data": history since this time (Unix ms; 0 for all).
    ClearHistory {
        since: i64,
    },
    /// "Clear browsing data": the finished downloads in the list started since this time.
    ClearDownloads {
        since: i64,
    },
    /// Remembers the answer to a site's permission request (`None` forgets it).
    SetPermission {
        origin: String,
        kind: PermissionKind,
        state: Option<PermissionState>,
    },
    /// The stored icons of these sites, for the bookmarks page in `to.tab`.
    SiteIcons {
        to: ReplyTo,
        hosts: Vec<String>,
    },
    /// Writes `settings.toml` (a setting changed in the UI). Runs even without a database.
    SaveSettings {
        path: PathBuf,
        settings: Box<Settings>,
    },
    /// Rewrites an internal page (the new-tab page after the search engine changed). Runs even
    /// without a database.
    WritePage {
        path: PathBuf,
        html: String,
    },
    Downloads(DownloadWrite),
    /// The downloads list, for the downloads page in `to.tab`.
    DownloadsQuery {
        to: ReplyTo,
    },
    /// Gives a dangerous download of this run, kept by the user, its real name (ADR 0016).
    KeepDownload {
        key: DownloadId,
    },
    /// The saved file of a download in the list, to open it or show it in its folder.
    DownloadFile {
        id: i64,
        show: bool,
    },
    /// Which browsers have bookmarks to import, for the page in `tab` (ADR 0021). Runs even
    /// without a database.
    ImportSources {
        tab: TabId,
        local_app_data: PathBuf,
    },
    /// Imports `browser`'s bookmarks into a new folder on the bar.
    ImportBookmarks {
        tab: TabId,
        browser: ImportBrowser,
        local_app_data: PathBuf,
    },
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
            Self::Suggest { .. } => "suggest",
            Self::Bookmarks(write) => write.name(),
            Self::SiteIcons { .. } => "site icons",
            Self::SetZoom { .. } => "save zoom",
            Self::SetPermission { .. } => "save permission",
            Self::ClearHistory { .. } => "clear history",
            Self::ClearDownloads { .. } => "clear the downloads list",
            Self::SaveSettings { .. } => "save settings",
            Self::WritePage { .. } => "write page",
            Self::Downloads(write) => write.name(),
            Self::DownloadsQuery { .. } => "downloads query",
            Self::DownloadFile { .. } => "download file",
            Self::KeepDownload { .. } => "keep download",
            Self::ImportSources { .. } => "find bookmarks to import",
            Self::ImportBookmarks { .. } => "import bookmarks",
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
pub enum Reply {
    /// For the history page in `to.tab`.
    History { to: ReplyTo, reply: HistoryReply },
    /// For the address bar: the best history and bookmark matches for `text`, each ranked, and
    /// their sites' icons.
    Suggestions {
        generation: u64,
        text: String,
        ranked: Vec<Candidate>,
        bookmarks: Vec<Candidate>,
        icons: Vec<(String, Vec<u8>)>,
    },
    /// All bookmarks: sent once the database is open, and after every change to them (or to the
    /// icon of a site on the bar).
    Bookmarks(Box<Snapshot>),
    /// Every site's zoom other than 100 %: sent once the database is open.
    ZoomLevels(Vec<(String, u16)>),
    /// Every stored site permission: sent once the database is open.
    Permissions(Vec<SitePermission>),
    /// For the bookmarks page in `to.tab`: the icons found (PNG, by host); empty if it failed.
    SiteIcons {
        to: ReplyTo,
        icons: Vec<(String, Vec<u8>)>,
    },
    /// For the downloads page in `to.tab`; `None` if the list couldn't be read.
    Downloads {
        to: ReplyTo,
        rows: Option<Vec<DownloadRow>>,
    },
    /// These downloads are gone from the list ("Clear browsing data").
    DownloadsCleared(Vec<DownloadId>),
    /// A kept dangerous download now has this path; `None` if it couldn't be renamed.
    DownloadKept {
        key: DownloadId,
        path: Option<String>,
    },
    /// The file of a download in the list, to open (or show, if `show`).
    DownloadFile { path: String, show: bool },
    /// For the page in `tab`: each browser's bookmark count (`None`: nothing to import), and
    /// whether Drift is the default browser.
    ImportSources {
        tab: TabId,
        sources: Vec<(ImportBrowser, Option<usize>)>,
        default_browser: bool,
    },
    /// For the page in `tab`: the pages imported (`None`: failed or nothing to import), and the
    /// new bookmarks if any were.
    Imported {
        tab: TabId,
        browser: ImportBrowser,
        added: Option<usize>,
        snapshot: Option<Box<Snapshot>>,
    },
}

type Replies = Arc<Mutex<Vec<Reply>>>;

pub struct ServiceWorker {
    tx: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
    replies: Replies,
    /// Generation of the newest suggestion job; older ones still queued are skipped.
    latest_suggest: Arc<AtomicU64>,
}

impl ServiceWorker {
    /// Starts the thread; the database is opened there, so this returns at once. `notify` is
    /// called on the worker thread after each reply is queued.
    /// `in_private`: an InPrivate window's worker, on an in-memory database (ADR 0018).
    pub fn start(db_path: PathBuf, in_private: bool, notify: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = mpsc::channel::<Job>();
        let replies = Replies::default();
        let out = replies.clone();
        let latest_suggest = Arc::new(AtomicU64::new(0));
        let latest = latest_suggest.clone();
        let thread = std::thread::Builder::new()
            .name("drift-services".into())
            .spawn(move || {
                let mut conn = open(db_path, in_private);
                if let Some(conn) = conn.as_ref()
                    && let Err(e) = downloads::tidy(conn, unix_ms())
                {
                    warn!(error = %e, "couldn't tidy the downloads list");
                }
                if let Some(snapshot) = conn.as_ref().and_then(bookmark_snapshot) {
                    lock(&out).push(snapshot);
                    notify();
                }
                if let Some(levels) = conn.as_ref().and_then(zoom_levels) {
                    lock(&out).push(levels);
                    notify();
                }
                if let Some(stored) = conn.as_ref().and_then(site_permissions) {
                    lock(&out).push(stored);
                    notify();
                }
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
                        Ok(Job::Suggest { generation, .. })
                            if generation < latest.load(Ordering::Acquire) => {}
                        Ok(Job::SaveSettings { path, settings }) => {
                            if let Err(e) = settings::save(&path, &settings) {
                                warn!(error = %e, "couldn't save settings");
                            }
                        }
                        Ok(Job::WritePage { path, html }) => {
                            if let Err(e) = std::fs::write(&path, html) {
                                warn!(error = %e, "couldn't write an internal page");
                            }
                        }
                        Ok(Job::ImportSources {
                            tab,
                            local_app_data,
                        }) => {
                            lock(&out).push(import_sources(tab, &local_app_data));
                            notify();
                        }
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
                latest_suggest,
            },
            Err(e) => {
                warn!(error = %e, "couldn't start the service thread; history won't be recorded");
                Self {
                    tx: None,
                    thread: None,
                    replies,
                    latest_suggest,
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

    /// Asks for suggestions; `generation` must grow with every call. Answers to older calls
    /// that haven't started yet are skipped.
    pub fn suggest(&self, generation: u64, text: String) {
        self.latest_suggest.store(generation, Ordering::Release);
        self.send(Job::Suggest { generation, text });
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

fn open(path: PathBuf, in_private: bool) -> Option<Connection> {
    let started = Instant::now();
    let opened = if in_private {
        db::open_private(&path)
    } else {
        db::open(&path)
    };
    match opened {
        Ok(conn) => {
            info!(
                ms = started.elapsed().as_millis(),
                in_private, "drift.db opened"
            );
            Some(conn)
        }
        Err(e) => {
            warn!(error = %e, "couldn't open drift.db; history won't be recorded this time");
            None
        }
    }
}

fn bookmark_snapshot(conn: &Connection) -> Option<Reply> {
    match bookmarks::snapshot(conn) {
        Ok(snapshot) => Some(Reply::Bookmarks(Box::new(snapshot))),
        Err(e) => {
            warn!(error = %e, "couldn't read bookmarks");
            None
        }
    }
}

fn zoom_levels(conn: &Connection) -> Option<Reply> {
    match zoom::load(conn) {
        Ok(levels) => Some(Reply::ZoomLevels(levels)),
        Err(e) => {
            warn!(error = %e, "couldn't read zoom levels");
            None
        }
    }
}

fn site_permissions(conn: &Connection) -> Option<Reply> {
    match permissions::load(conn) {
        Ok(stored) => Some(Reply::Permissions(stored)),
        Err(e) => {
            warn!(error = %e, "couldn't read site permissions");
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
    match result {
        Ok(reply) => reply,
        Err(e) => {
            if let Some(e) = e {
                warn!(error = %e, job = job.name(), "service job failed");
            }
            failed(job)
        }
    }
}

/// What a failed job answers: the history page shows an error, the address bar just shows no
/// history rows.
fn failed(job: &Job) -> Option<Reply> {
    match job {
        Job::History(_)
        | Job::Bookmarks(_)
        | Job::SaveSettings { .. }
        | Job::WritePage { .. }
        | Job::SetZoom { .. }
        | Job::SetPermission { .. }
        | Job::ClearHistory { .. }
        | Job::Downloads(_)
        | Job::DownloadFile { .. } => None,
        Job::DownloadsQuery { to } => Some(Reply::Downloads {
            to: *to,
            rows: None,
        }),
        Job::KeepDownload { key } => Some(Reply::DownloadKept {
            key: *key,
            path: None,
        }),
        Job::ClearDownloads { .. } => Some(Reply::DownloadsCleared(Vec::new())),
        // Run by the thread loop itself.
        Job::ImportSources { .. } => None,
        Job::ImportBookmarks { tab, browser, .. } => Some(Reply::Imported {
            tab: *tab,
            browser: *browser,
            added: None,
            snapshot: None,
        }),
        Job::HistoryQuery { to, .. } | Job::HistoryDelete { to, .. } => Some(Reply::History {
            to: *to,
            reply: HistoryReply::Failed,
        }),
        Job::Suggest { generation, text } => Some(Reply::Suggestions {
            generation: *generation,
            text: text.clone(),
            ranked: Vec::new(),
            bookmarks: Vec::new(),
            icons: Vec::new(),
        }),
        Job::SiteIcons { to, .. } => Some(Reply::SiteIcons {
            to: *to,
            icons: Vec::new(),
        }),
    }
}

/// The job's reply (`None` for writes). `Err(None)`: failed with nothing more to log (a panic,
/// already logged, or no database).
type Outcome = Result<Option<Reply>, Option<rusqlite::Error>>;

fn execute(conn: &mut Connection, job: &Job, now: i64) -> Outcome {
    let history = |to: &ReplyTo, reply| Some(Reply::History { to: *to, reply });
    Ok(match job {
        Job::History(write @ HistoryWrite::Icon { host, png }) => {
            // The bar shows these icons: a new one on a bar site needs a new snapshot.
            let new_bar_icon =
                !history::has_icon(conn, host, png)? && bookmarks::bar_has_host(conn, host)?;
            history::apply(conn, write, now)?;
            new_bar_icon
                .then(|| bookmarks::snapshot(conn))
                .transpose()?
                .map(|s| Reply::Bookmarks(Box::new(s)))
        }
        Job::History(write) => {
            history::apply(conn, write, now)?;
            None
        }
        // Run by the thread loop itself, database or not.
        Job::SaveSettings { .. } | Job::WritePage { .. } | Job::ImportSources { .. } => None,
        Job::ImportBookmarks {
            tab,
            browser,
            local_app_data,
        } => {
            let file = import::bookmarks_file(local_app_data, *browser);
            let added = match import::read(&file) {
                Some(found) if found.pages > 0 => {
                    let title = format!("Imported from {}", browser.name());
                    let added = bookmarks::import(conn, &title, &found, now)?;
                    info!(added, browser = browser.name(), "bookmarks imported");
                    Some(added)
                }
                _ => None,
            };
            let snapshot = match added {
                Some(_) => Some(Box::new(bookmarks::snapshot(conn)?)),
                None => None,
            };
            Some(Reply::Imported {
                tab: *tab,
                browser: *browser,
                added,
                snapshot,
            })
        }
        Job::Bookmarks(write) => {
            bookmarks::apply(conn, write, now)?;
            Some(Reply::Bookmarks(Box::new(bookmarks::snapshot(conn)?)))
        }
        Job::SetZoom { host, percent } => {
            zoom::set(conn, host, *percent)?;
            None
        }
        Job::ClearHistory { since } => {
            let removed = history::clear_since(conn, *since)?;
            info!(removed, "history cleared");
            None
        }
        Job::SetPermission {
            origin,
            kind,
            state,
        } => {
            permissions::set(conn, origin, *kind, *state, now)?;
            None
        }
        Job::Downloads(write) => {
            downloads::apply(conn, write, now)?;
            None
        }
        Job::DownloadsQuery { to } => Some(Reply::Downloads {
            to: *to,
            rows: Some(downloads::list(conn)?),
        }),
        Job::KeepDownload { key } => Some(Reply::DownloadKept {
            key: *key,
            path: downloads::keep(conn, *key)?,
        }),
        Job::ClearDownloads { since } => Some(Reply::DownloadsCleared(
            downloads::clear_since(conn, *since)?
                .into_iter()
                .map(DownloadId)
                .collect(),
        )),
        Job::DownloadFile { id, show } => {
            downloads::path(conn, *id)?.map(|path| Reply::DownloadFile { path, show: *show })
        }
        Job::SiteIcons { to, hosts } => Some(Reply::SiteIcons {
            to: *to,
            icons: history::icons_for(conn, hosts.iter().cloned())?,
        }),
        Job::HistoryQuery { to, query } => {
            history(to, HistoryReply::Page(history::query(conn, query)?))
        }
        Job::HistoryDelete { to, visits } => history(
            to,
            HistoryReply::Deleted(history::delete_visits(conn, visits)?),
        ),
        Job::Suggest { generation, text } => {
            let candidates = history::suggest_candidates(conn, text)?;
            let ranked = history::rank(candidates, text, now);
            let marked = history::rank(bookmarks::suggest_candidates(conn, text)?, text, now);
            let hosts = ranked.iter().chain(&marked).map(|c| url_host(&c.url));
            let icons = history::icons_for(conn, hosts)?;
            Some(Reply::Suggestions {
                generation: *generation,
                text: text.clone(),
                ranked,
                bookmarks: marked,
                icons,
            })
        }
    })
}

fn import_sources(tab: TabId, local_app_data: &std::path::Path) -> Reply {
    let sources = ImportBrowser::ALL
        .into_iter()
        .map(|browser| {
            let found = import::read(&import::bookmarks_file(local_app_data, browser));
            (browser, found.map(|f| f.pages).filter(|&n| n > 0))
        })
        .collect();
    Reply::ImportSources {
        tab,
        sources,
        default_browser: platform::shell::is_default_browser(),
    }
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
        let worker = ServiceWorker::start(dir.0.join("drift.db"), false, move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
        for i in 0..50 {
            worker.send(visit(&format!("https://{}.test/", i % 5)));
        }
        worker.send(query(1));
        let mut replies = Vec::new();
        while !replies.iter().any(|r| matches!(r, Reply::History { .. })) {
            replies.extend(worker.take_replies());
            std::thread::yield_now();
        }
        // Replies are queued just before `notify` runs; stopping the worker settles both.
        drop(worker);
        // The bookmarks snapshot, zoom levels and site permissions sent when the database
        // opened, then the query's answer.
        assert_eq!(notified.load(Ordering::SeqCst), 4);
        let [
            Reply::Bookmarks(_),
            Reply::ZoomLevels(levels),
            Reply::Permissions(stored),
            reply,
        ] = replies.as_slice()
        else {
            panic!("startup replies and one answer expected: {replies:?}");
        };
        assert!(levels.is_empty() && stored.is_empty());
        let Reply::History {
            to,
            reply: HistoryReply::Page(page),
        } = reply
        else {
            panic!("a page of history expected");
        };
        assert_eq!(to.request, 1);
        // Written in order, so the query sees all 50 visits; 100 per page.
        assert_eq!(page.visits.len(), 50);
        assert!(!page.more);
    }

    #[test]
    fn a_database_that_wont_open_answers_queries_with_failed() {
        // A folder can't be opened as a database file.
        let dir = TempDir::new("bad");
        let worker = ServiceWorker::start(dir.0.clone(), false, || {});
        worker.send(visit("https://a.test/"));
        worker.send(query(2));
        let reply = loop {
            if let Some(reply) = worker.take_replies().pop() {
                break reply;
            }
            std::thread::yield_now();
        };
        assert!(matches!(
            reply,
            Reply::History {
                reply: HistoryReply::Failed,
                ..
            }
        ));
        drop(worker);
        assert!(dir.0.is_dir());
    }

    #[test]
    fn suggestions_skip_outdated_requests() {
        let dir = TempDir::new("suggest");
        let worker = ServiceWorker::start(dir.0.join("drift.db"), false, || {});
        worker.send(Job::History(HistoryWrite::Visit {
            url: "https://github.com/".into(),
            title: "GitHub".into(),
            typed: true,
        }));
        // Typed fast: only the newest request still waiting has to be answered.
        for (generation, text) in [(1, "g"), (2, "gi"), (3, "git")] {
            worker.suggest(generation, text.into());
        }
        let mut replies = Vec::new();
        while !replies
            .iter()
            .any(|r| matches!(r, Reply::Suggestions { generation: 3, .. }))
        {
            replies.extend(worker.take_replies());
            std::thread::yield_now();
        }
        let Some(Reply::Suggestions { text, ranked, .. }) = replies.last() else {
            panic!("suggestions expected");
        };
        assert_eq!(text, "git");
        assert_eq!(ranked[0].url, "https://github.com/");
        // Besides the startup replies, only the newest request was answered.
        let answers = replies
            .iter()
            .filter(|r| matches!(r, Reply::Suggestions { .. }))
            .count();
        assert_eq!(answers, 1);
    }

    /// Waits for the first reply that `pick` accepts.
    fn wait_for<T>(worker: &ServiceWorker, mut pick: impl FnMut(Reply) -> Option<T>) -> T {
        let started = Instant::now();
        loop {
            if let Some(found) = worker.take_replies().into_iter().find_map(&mut pick) {
                return found;
            }
            assert!(started.elapsed() < Duration::from_secs(10), "no reply");
            std::thread::yield_now();
        }
    }

    #[test]
    fn suggestions_carry_ranked_bookmarks_and_their_icons() {
        let dir = TempDir::new("suggest-bookmarks");
        let worker = ServiceWorker::start(dir.0.join("drift.db"), false, || {});
        worker.send(Job::Bookmarks(BookmarkWrite::Add {
            parent: bookmarks::OTHER,
            title: "Rust book".into(),
            url: "https://doc.rust-lang.org/book/".into(),
        }));
        worker.send(Job::History(HistoryWrite::Icon {
            host: "doc.rust-lang.org".into(),
            png: vec![7],
        }));
        worker.suggest(1, "rust".into());
        let (ranked, marked, icons) = wait_for(&worker, |r| match r {
            Reply::Suggestions {
                ranked,
                bookmarks,
                icons,
                ..
            } => Some((ranked, bookmarks, icons)),
            _ => None,
        });
        assert!(ranked.is_empty(), "never visited");
        assert_eq!(marked.len(), 1);
        assert_eq!(marked[0].title, "Rust book");
        assert_eq!(icons, vec![("doc.rust-lang.org".to_owned(), vec![7])]);

        // The bookmarks page asks for icons by host; unknown hosts are left out.
        let to = ReplyTo {
            tab: TabId(3),
            request: 8,
        };
        worker.send(Job::SiteIcons {
            to,
            hosts: vec!["doc.rust-lang.org".into(), "none.test".into()],
        });
        let (got_to, icons) = wait_for(&worker, |r| match r {
            Reply::SiteIcons { to, icons } => Some((to, icons)),
            _ => None,
        });
        assert_eq!(got_to, to);
        assert_eq!(icons, vec![("doc.rust-lang.org".to_owned(), vec![7])]);
    }

    #[test]
    fn bookmark_changes_answer_with_a_new_snapshot() {
        let dir = TempDir::new("bookmarks");
        let worker = ServiceWorker::start(dir.0.join("drift.db"), false, || {});
        worker.send(Job::Bookmarks(BookmarkWrite::Add {
            parent: bookmarks::BAR,
            title: "A".into(),
            url: "https://a.test/".into(),
        }));
        // A new icon for a site on the bar sends the snapshot again, with the icon; the same
        // icon again doesn't.
        for _ in 0..2 {
            worker.send(Job::History(HistoryWrite::Icon {
                host: "a.test".into(),
                png: vec![7],
            }));
        }
        let mut snapshots = Vec::new();
        while snapshots.len() < 3 {
            snapshots.extend(worker.take_replies().into_iter().filter_map(|r| match r {
                Reply::Bookmarks(s) => Some(s),
                _ => None,
            }));
            std::thread::yield_now();
        }
        drop(worker);
        assert!(
            snapshots[0].urls.is_empty(),
            "sent when the database opened"
        );
        assert!(snapshots[1].urls.contains("https://a.test/"));
        assert_eq!(snapshots[2].icons, vec![("a.test".to_owned(), vec![7])]);
    }
}
