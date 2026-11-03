//! Saves the session off the UI thread. The UI hands over snapshots; the writer coalesces bursts
//! (a short quiet period) and writes only the latest, atomically. Dropping it writes what is
//! pending and waits, so a clean exit never loses the last change.

use std::{
    path::PathBuf,
    sync::mpsc::{self, RecvTimeoutError, Sender},
    thread::JoinHandle,
    time::Duration,
};

use tracing::warn;

use crate::{models::Session, storage::session};

/// How long a burst of changes (e.g. closing several tabs) is coalesced before writing.
const QUIET: Duration = Duration::from_millis(250);

pub struct SessionWriter {
    tx: Option<Sender<Session>>,
    thread: Option<JoinHandle<()>>,
}

impl SessionWriter {
    pub fn start(path: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel::<Session>();
        let thread = std::thread::Builder::new()
            .name("session-writer".into())
            .spawn(move || {
                while let Ok(mut latest) = rx.recv() {
                    let closing = loop {
                        match rx.recv_timeout(QUIET) {
                            Ok(newer) => latest = newer,
                            Err(RecvTimeoutError::Timeout) => break false,
                            Err(RecvTimeoutError::Disconnected) => break true,
                        }
                    };
                    if let Err(e) = session::save(&path, &latest) {
                        warn!(error = %e, "couldn't save the session");
                    }
                    if closing {
                        return;
                    }
                }
            });
        match thread {
            Ok(thread) => Self {
                tx: Some(tx),
                thread: Some(thread),
            },
            Err(e) => {
                warn!(error = %e, "couldn't start the session writer; the session won't be saved");
                Self {
                    tx: None,
                    thread: None,
                }
            }
        }
    }

    /// Queues a snapshot; the newest one wins.
    pub fn save(&self, session: Session) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(session);
        }
    }
}

impl Drop for SessionWriter {
    fn drop(&mut self) {
        // Closing the channel makes the thread write what is pending and exit.
        drop(self.tx.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::SessionTab;

    fn session(n: usize) -> Session {
        Session {
            active: 0,
            tabs: (0..n)
                .map(|i| SessionTab {
                    url: format!("https://{i}.test/"),
                    ..SessionTab::default()
                })
                .collect(),
        }
    }

    #[test]
    fn writes_the_latest_snapshot_and_flushes_on_drop() {
        let dir = std::env::temp_dir().join(format!("drift-writer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("session.toml");
        {
            let writer = SessionWriter::start(path.clone());
            for n in 1..=5 {
                writer.save(session(n));
            }
        }
        assert_eq!(session::load(&path), Some(session(5)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
