//! The rendering-engine boundary. The rest of Drift talks to [`Engine`] and receives
//! [`EngineEvent`]s; only `webview2` knows WebView2 exists.

#[cfg(test)]
pub mod fake;
pub mod webview2;

use std::{cell::RefCell, collections::VecDeque, path::Path, rc::Rc};

use crate::models::{
    ClearData, DownloadError, DownloadId, DownloadState, EngineProcess, KeyChord, LoadOutcome,
    PermissionKind, PermissionState, Rect, TabId, Theme, TrackingPrevention,
};

/// Operations Drift needs from a rendering engine. All calls happen on the UI thread;
/// results of asynchronous work arrive later as [`EngineEvent`]s.
pub trait Engine {
    /// Starts creating a hidden view for `tab`; completes with `ViewReady` or `ViewFailed`.
    fn create_view(&mut self, tab: TabId, bounds: Rect) -> Result<(), EngineError>;
    /// Creates the view for a popup a page asked for (`NewWindowRequested`); completes like
    /// `create_view`. The page navigates the new view itself.
    fn adopt_new_window(
        &mut self,
        request: NewWindowRequest,
        tab: TabId,
        bounds: Rect,
    ) -> Result<(), EngineError>;
    /// Closes the tab's view and releases its processes' share of memory. A no-op without a view.
    fn destroy_view(&mut self, tab: TabId);
    /// Shows or hides the tab's view. Only the active tab's view is visible.
    fn set_visible(&mut self, tab: TabId, visible: bool) -> Result<(), EngineError>;
    fn navigate(&mut self, tab: TabId, url: &str) -> Result<(), EngineError>;
    /// Shows Drift-generated HTML (error pages) without changing the tab's URL.
    fn show_html(&mut self, tab: TabId, html: &str) -> Result<(), EngineError>;
    fn go_back(&mut self, tab: TabId) -> Result<(), EngineError>;
    fn go_forward(&mut self, tab: TabId) -> Result<(), EngineError>;
    fn reload(&mut self, tab: TabId, bypass_cache: bool) -> Result<(), EngineError>;
    fn stop(&mut self, tab: TabId) -> Result<(), EngineError>;
    fn set_bounds(&mut self, tab: TabId, bounds: Rect) -> Result<(), EngineError>;
    fn focus(&mut self, tab: TabId) -> Result<(), EngineError>;
    /// Moves keyboard focus into the page as if tabbing in: to its first focusable element when
    /// `forward`, else to its last (Shift+Tab from the toolbar).
    fn focus_from(&mut self, tab: TabId, forward: bool) -> Result<(), EngineError>;
    /// Memory target for a hidden view: `true` = low (tier 1, ADR 0004), `false` = normal.
    fn set_low_memory(&mut self, tab: TabId, low: bool) -> Result<(), EngineError>;
    /// Starts suspending a hidden view (tier 2); completes with `SuspendCompleted`.
    fn try_suspend(&mut self, tab: TabId) -> Result<(), EngineError>;
    /// Wakes a suspended view; harmless if it isn't suspended.
    fn resume(&mut self, tab: TabId) -> Result<(), EngineError>;
    fn set_muted(&mut self, tab: TabId, muted: bool) -> Result<(), EngineError>;
    /// Page zoom in percent. Not reliably reported back with `ZoomChanged` (ADR 0012).
    fn set_zoom(&mut self, tab: TabId, percent: u16) -> Result<(), EngineError>;
    /// Opens the engine's find bar on the page (Ctrl+F); harmless if it is already open.
    fn find(&mut self, tab: TabId) -> Result<(), EngineError>;
    /// Opens the engine's print preview for the page (Ctrl+P).
    fn print(&mut self, tab: TabId) -> Result<(), EngineError>;
    /// Light or dark for pages (`prefers-color-scheme`) and the engine's own UI, in all views,
    /// also those created later.
    fn set_color_scheme(&mut self, theme: Theme) -> Result<(), EngineError>;
    /// How strictly trackers are blocked, in all views (ADR 0017).
    fn set_tracking_prevention(&mut self, level: TrackingPrevention) -> Result<(), EngineError>;
    /// Starts clearing the engine's data of these kinds, since `since` (Unix milliseconds) or all
    /// of it; completes with `BrowsingDataCleared`. Needs a live view (any: they share one profile).
    fn clear_browsing_data(
        &mut self,
        what: ClearData,
        since: Option<i64>,
    ) -> Result<(), EngineError>;
    /// Where downloads are saved from now on, in all views.
    fn set_download_folder(&mut self, folder: &Path) -> Result<(), EngineError>;
    /// When set, each download waits for a path from the app (`SaveAsRequested`).
    fn set_ask_where_to_save(&mut self, ask: bool);
    /// Answers a `SaveAsRequested`: the download starts, saved to `path`, or is cancelled for
    /// `None`. An unknown request is ignored.
    fn finish_save_as(&mut self, request: SaveRequest, path: Option<&Path>);
    /// Download controls; an unknown or finished download is an error.
    fn pause_download(&mut self, id: DownloadId) -> Result<(), EngineError>;
    fn resume_download(&mut self, id: DownloadId) -> Result<(), EngineError>;
    fn cancel_download(&mut self, id: DownloadId) -> Result<(), EngineError>;
    /// Answers a `PermissionRequested`; an unknown or answered request is ignored. Allow and
    /// Block are also saved in the engine's profile, so the site's later requests and checks
    /// (`navigator.permissions.query`) get the same answer.
    fn answer_permission(&mut self, request: PermissionRequest, answer: PermissionAnswer);
    /// Sets a site's permission in the engine's profile (`None`: the site asks again). Applied
    /// once there is a view if there is none yet.
    fn set_site_permission(
        &mut self,
        origin: &str,
        kind: PermissionKind,
        state: Option<PermissionState>,
    );
    /// Sends `json` to the page as a message event (Drift's internal pages), but only while the
    /// view is showing `expected_url`, so a page the user navigated to never receives it.
    /// Returns whether it was sent.
    fn post_json(
        &mut self,
        tab: TabId,
        expected_url: &str,
        json: &str,
    ) -> Result<bool, EngineError>;
    /// Must be called when the host window moves so popups and IME position correctly.
    fn parent_window_moved(&mut self);
    /// Closes every view and releases the engine; safe to call more than once.
    fn close_all(&mut self);
    /// The engine's processes (browser, renderers, GPU, utilities), not including Drift's own.
    /// Empty while the engine is starting or after it is gone.
    fn processes(&self) -> Vec<EngineProcess>;
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("the engine is still starting")]
    NotReady,
    #[error("no live view for {0:?}")]
    NoView(TabId),
    #[error("the popup request is no longer pending")]
    UnknownRequest,
    #[error("no running download {0:?}")]
    UnknownDownload(DownloadId),
    #[error(transparent)]
    Platform(#[from] windows::core::Error),
}

/// Identifies a popup request held open until the app adopts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NewWindowRequest(pub u64);

/// Identifies a download waiting for the user to choose where to save it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SaveRequest(pub u64);

/// Identifies a permission request held open until the user answers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PermissionRequest(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionAnswer {
    Allow,
    Block,
    /// Not answered (the prompt was closed or the page went away): denied this time, nothing
    /// saved.
    Dismiss,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineEvent {
    Ready,
    StartFailed(String),
    ViewReady(TabId),
    ViewFailed {
        tab: TabId,
        message: String,
    },
    /// `navigation` identifies the load; a later `NavigationCompleted` carries the same id.
    NavigationStarting {
        tab: TabId,
        navigation: u64,
        url: String,
    },
    NavigationCompleted {
        tab: TabId,
        navigation: u64,
        outcome: LoadOutcome,
    },
    SourceChanged {
        tab: TabId,
        url: String,
    },
    TitleChanged {
        tab: TabId,
        title: String,
    },
    HistoryChanged {
        tab: TabId,
        can_go_back: bool,
        can_go_forward: bool,
    },
    /// The page entered or left element full screen (e.g. a video).
    FullscreenChanged {
        tab: TabId,
        fullscreen: bool,
    },
    /// `window.open` or a `target=_blank` link; answer with `adopt_new_window`.
    NewWindowRequested {
        opener: TabId,
        url: String,
        request: NewWindowRequest,
    },
    RendererFailed {
        tab: TabId,
        unresponsive: bool,
    },
    /// Tab / Shift+Tab moved focus out of the page; the chrome should take it (`forward` = Tab).
    FocusLeavingPage {
        tab: TabId,
        forward: bool,
    },
    /// Result of `try_suspend`; `false` means the page refused (e.g. it became busy).
    SuspendCompleted {
        tab: TabId,
        suspended: bool,
    },
    /// The page's icon changed; PNG bytes, empty if it has none.
    FaviconChanged {
        tab: TabId,
        png: Vec<u8>,
    },
    /// The page started or stopped playing audio (also reported while muted).
    AudioChanged {
        tab: TabId,
        playing: bool,
    },
    /// The whole engine process group died; every view is gone.
    BrowserProcessExited,
    /// A message from the top-level document of one of Drift's internal pages
    /// (`window.chrome.webview.postMessage`). Messages from other documents and from frames are
    /// never passed on (ADR 0009). `source` is the document's URL, `json` the message.
    PageMessage {
        tab: TabId,
        source: String,
        json: String,
    },
    KeyPressed {
        tab: TabId,
        chord: KeyChord,
    },
    /// The page zoom changed: Ctrl+wheel or a pinch in the page (sometimes also `set_zoom`).
    ZoomChanged {
        tab: TabId,
        percent: u16,
    },
    /// A page (or one of its frames, from `origin`) asks for a permission; answer with
    /// `answer_permission`. Requests are held until then, and dismissed when the view closes.
    PermissionRequested {
        tab: TabId,
        request: PermissionRequest,
        origin: String,
        kind: PermissionKind,
    },
    /// A download started; the engine's own download UI is not shown (ADR 0014).
    DownloadStarted {
        tab: TabId,
        id: DownloadId,
        url: String,
        /// Where the file is being saved.
        path: String,
        /// For a file type that can run code: `path` is a temporary name, and this is where the
        /// file goes if the user keeps it (ADR 0016).
        keep_as: Option<String>,
        mime: String,
        total: Option<u64>,
    },
    /// Result of `clear_browsing_data`.
    BrowsingDataCleared {
        ok: bool,
    },
    /// A download waits for the user to choose where to save it (`set_ask_where_to_save`);
    /// answer with `finish_save_as`. `path` is where it would be saved.
    SaveAsRequested {
        tab: TabId,
        request: SaveRequest,
        path: String,
    },
    /// Bytes received so far; at most a few times a second.
    DownloadProgress {
        id: DownloadId,
        received: u64,
        total: Option<u64>,
    },
    DownloadChanged {
        id: DownloadId,
        state: DownloadState,
        error: Option<DownloadError>,
        can_resume: bool,
        received: u64,
    },
}

/// Queue the engine pushes events into. Engine callbacks never call back into the app
/// directly (that could re-enter app state mid-update); they enqueue and `notify`, and the
/// app drains the queue from its message loop.
#[derive(Clone)]
pub struct EventSink {
    queue: Rc<RefCell<VecDeque<EngineEvent>>>,
    notify: Rc<dyn Fn()>,
}

impl EventSink {
    pub fn new(notify: impl Fn() + 'static) -> Self {
        Self {
            queue: Rc::default(),
            notify: Rc::new(notify),
        }
    }

    pub fn push(&self, event: EngineEvent) {
        self.queue.borrow_mut().push_back(event);
        (self.notify)();
    }

    pub fn drain(&self) -> Vec<EngineEvent> {
        self.queue.borrow_mut().drain(..).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn sink_preserves_order_and_notifies_per_event() {
        let notified = Rc::new(Cell::new(0));
        let n = notified.clone();
        let sink = EventSink::new(move || n.set(n.get() + 1));
        sink.push(EngineEvent::Ready);
        sink.push(EngineEvent::ViewReady(TabId(1)));
        assert_eq!(notified.get(), 2);
        assert_eq!(
            sink.drain(),
            vec![EngineEvent::Ready, EngineEvent::ViewReady(TabId(1))]
        );
        assert!(sink.drain().is_empty());
    }
}
