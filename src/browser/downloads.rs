//! This run's downloads, as the engine reports them (ADR 0014). Pure: the dispatcher feeds it
//! engine events and reads it for the toolbar button, the flyout and `drift://downloads`.

use serde::Serialize;

use crate::models::{DownloadError, DownloadId, DownloadState, TabId, file_name};

/// Downloads kept in the list (the flyout shows the newest; older ones stay in the database).
const MAX_KEPT: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Download {
    /// The engine's number for it; `key` in the database.
    pub id: DownloadId,
    /// The tab that started it (it may be closed since).
    #[serde(skip)]
    pub tab: TabId,
    pub url: String,
    pub path: String,
    pub total: Option<u64>,
    pub received: u64,
    pub state: DownloadState,
    pub error: Option<DownloadError>,
    pub can_resume: bool,
    /// A file type that can run code, saved under a temporary name (`path`): where it goes if
    /// the user keeps it (ADR 0016).
    pub keep_as: Option<String>,
}

impl Download {
    /// The name it is shown with: its real name also while it waits to be kept.
    pub fn file_name(&self) -> &str {
        file_name(self.keep_as.as_deref().unwrap_or(&self.path))
    }

    /// Finished, but dangerous and not kept yet: the user chooses Keep or Discard.
    pub fn needs_decision(&self) -> bool {
        self.keep_as.is_some() && self.state == DownloadState::Completed
    }

    /// 0.0–1.0 while the size is known.
    pub fn fraction(&self) -> Option<f32> {
        self.total
            .filter(|&t| t > 0)
            .map(|t| (self.received.min(t) as f64 / t as f64) as f32)
    }
}

/// What the toolbar button shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Summary {
    /// Running or paused downloads.
    pub active: usize,
    /// Progress of all running downloads together, when all their sizes are known.
    pub fraction: Option<f32>,
    /// A download ended since the flyout was last opened (the button gets a dot).
    pub unseen: bool,
}

#[derive(Debug, Default)]
pub struct Downloads {
    /// Newest first.
    list: Vec<Download>,
    unseen: bool,
}

impl Downloads {
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Newest first.
    pub fn iter(&self) -> impl Iterator<Item = &Download> {
        self.list.iter()
    }

    pub fn get(&self, id: DownloadId) -> Option<&Download> {
        self.list.iter().find(|d| d.id == id)
    }

    pub fn started(&mut self, download: Download) {
        self.list.retain(|d| d.id != download.id);
        self.list.insert(0, download);
        // Old finished downloads go first; running ones are never dropped.
        while self.list.len() > MAX_KEPT {
            match self.list.iter().rposition(|d| !d.state.is_active()) {
                Some(i) => {
                    self.list.remove(i);
                }
                None => break,
            }
        }
    }

    /// Returns whether the download is known (an unknown one was dropped from the list).
    pub fn progress(&mut self, id: DownloadId, received: u64, total: Option<u64>) -> bool {
        let Some(d) = self.list.iter_mut().find(|d| d.id == id) else {
            return false;
        };
        d.received = received;
        if total.is_some() {
            d.total = total;
        }
        true
    }

    pub fn changed(
        &mut self,
        id: DownloadId,
        state: DownloadState,
        error: Option<DownloadError>,
        can_resume: bool,
        received: u64,
    ) -> bool {
        let Some(d) = self.list.iter_mut().find(|d| d.id == id) else {
            return false;
        };
        let ended = d.state.is_active() && !state.is_active();
        d.state = state;
        d.error = error;
        d.can_resume = can_resume;
        d.received = received;
        if state == DownloadState::Completed {
            d.total = Some(received);
        }
        if ended {
            self.unseen = true;
        }
        true
    }

    /// The tab started a download that is still running or paused: it must not sleep.
    /// A dangerous download was kept and now has `path`.
    pub fn kept(&mut self, id: DownloadId, path: String) -> bool {
        let Some(d) = self.list.iter_mut().find(|d| d.id == id) else {
            return false;
        };
        d.path = path;
        d.keep_as = None;
        true
    }

    /// A dangerous download was discarded: its file is gone.
    pub fn discarded(&mut self, id: DownloadId) -> bool {
        let Some(d) = self
            .list
            .iter_mut()
            .find(|d| d.needs_decision() && d.id == id)
        else {
            return false;
        };
        if let Some(real) = d.keep_as.take() {
            d.path = real;
        }
        d.state = DownloadState::Cancelled;
        true
    }

    pub fn tab_is_downloading(&self, tab: TabId) -> bool {
        self.list
            .iter()
            .any(|d| d.tab == tab && d.state.is_active())
    }

    /// Removes a finished download from the list (it stays in the database).
    /// Running downloads, and dangerous ones waiting to be kept, stay.
    pub fn remove(&mut self, id: DownloadId) {
        self.list
            .retain(|d| d.id != id || d.state.is_active() || d.keep_as.is_some());
    }

    /// The flyout was opened: the button's dot goes.
    pub fn mark_seen(&mut self) {
        self.unseen = false;
    }

    pub fn summary(&self) -> Summary {
        let running: Vec<&Download> = self
            .list
            .iter()
            .filter(|d| d.state == DownloadState::InProgress)
            .collect();
        let fraction = if running.is_empty() || running.iter().any(|d| d.fraction().is_none()) {
            None
        } else {
            let (got, total) = running.iter().fold((0u64, 0u64), |(g, t), d| {
                (g + d.received, t + d.total.unwrap_or(0))
            });
            (total > 0).then(|| (got.min(total) as f64 / total as f64) as f32)
        };
        Summary {
            active: self.list.iter().filter(|d| d.state.is_active()).count(),
            fraction,
            unseen: self.unseen,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn download(id: u64, tab: u64, total: Option<u64>) -> Download {
        Download {
            id: DownloadId(id),
            tab: TabId(tab),
            url: format!("https://a.test/{id}.zip"),
            path: format!(r"C:\Downloads\{id}.zip"),
            total,
            received: 0,
            state: DownloadState::InProgress,
            error: None,
            can_resume: false,
            keep_as: None,
        }
    }

    #[test]
    fn tracks_progress_and_protects_the_tab_while_active() {
        let mut list = Downloads::default();
        list.started(download(1, 7, Some(1000)));
        assert!(list.tab_is_downloading(TabId(7)));
        assert!(list.progress(DownloadId(1), 250, Some(1000)));
        assert_eq!(list.get(DownloadId(1)).unwrap().fraction(), Some(0.25));
        assert_eq!(list.summary().fraction, Some(0.25));
        list.changed(DownloadId(1), DownloadState::Paused, None, true, 250);
        assert!(list.tab_is_downloading(TabId(7)), "paused can still go on");
        assert_eq!(list.summary().fraction, None, "nothing running");
        assert!(!list.summary().unseen);
        list.changed(DownloadId(1), DownloadState::Completed, None, false, 1000);
        assert!(!list.tab_is_downloading(TabId(7)));
        let summary = list.summary();
        assert_eq!((summary.active, summary.unseen), (0, true));
        list.mark_seen();
        assert!(!list.summary().unseen);
        assert!(!list.progress(DownloadId(9), 1, None), "unknown download");
    }

    #[test]
    fn overall_progress_needs_every_size() {
        let mut list = Downloads::default();
        list.started(download(1, 1, Some(100)));
        list.started(download(2, 1, Some(300)));
        list.progress(DownloadId(1), 100, None);
        list.progress(DownloadId(2), 100, None);
        assert_eq!(list.summary().fraction, Some(0.5));
        list.started(download(3, 1, None));
        assert_eq!(list.summary().fraction, None);
        assert_eq!(list.summary().active, 3);
        assert_eq!(
            list.iter().next().unwrap().id,
            DownloadId(3),
            "newest first"
        );
    }

    #[test]
    fn keeps_running_downloads_and_drops_the_oldest_finished() {
        let mut list = Downloads::default();
        list.started(download(1, 1, None));
        for id in 2..=MAX_KEPT as u64 + 1 {
            list.started(download(id, 1, None));
            list.changed(DownloadId(id), DownloadState::Completed, None, false, 1);
        }
        assert_eq!(list.iter().count(), MAX_KEPT);
        assert!(list.get(DownloadId(1)).is_some(), "still running");
        assert!(list.get(DownloadId(2)).is_none(), "oldest finished");
        // Removing works for finished downloads only.
        list.remove(DownloadId(1));
        assert!(list.get(DownloadId(1)).is_some());
        list.remove(DownloadId(3));
        assert!(list.get(DownloadId(3)).is_none());
    }
}
