//! The command/event dispatcher (ARCHITECTURE.md §6): owns the tabs and the engine, turns
//! [`Command`]s and [`EngineEvent`]s into tab state changes and engine calls, and reports what the
//! window must do as [`Effect`]s. No Windows calls here, so it is tested with a fake engine.

use std::time::{Duration, Instant};

use tracing::{debug, error, info, warn};

use super::{
    commands::Command,
    error_page::{self, ErrorPage},
    history_page::{self, PageRequest},
    navigation::{self, SearchEngine},
    shortcuts,
};
use crate::{
    engine::{Engine, EngineError, EngineEvent, NewWindowRequest},
    models::{EngineProcess, LoadOutcome, Rect, Session, SessionTab, TabId, VisitSource, url_host},
    performance::policy::{LOADING_PROTECTION, TabAction, TabResourceInfo},
    services::{
        bookmarks::{self, BookmarkWrite, Snapshot},
        history::{self, HistoryWrite},
        worker::{Job, ReplyTo},
    },
    tabs::{
        lifecycle::{self, EngineAction, Lifecycle, Trigger},
        manager::{HISTORY_URL, INTERNAL_HOST, NEW_TAB_URL, TabManager},
    },
};

/// Title changes written to history per visit: enough for "Loading…" → the real title, without
/// a write every second from pages that animate their title.
const TITLE_UPDATES_PER_VISIT: u8 = 5;
/// Bigger site icons (large touch icons) aren't stored; the history page draws a letter tile.
const MAX_STORED_ICON: usize = 16 * 1024;

/// What the window has to do after a command or event. Applied in order by the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Show the active tab's URL in the address field. Unless `force`, keep what the user types.
    SyncAddress {
        force: bool,
    },
    /// Put the caret in the address field with its text selected.
    EditAddress,
    /// Give the active page keyboard focus. Unless `force`, not while the user is typing an address.
    FocusPage {
        force: bool,
    },
    WindowTitle(String),
    /// Tabs, toolbar state or loading changed: repaint the chrome (and re-check animations).
    Repaint,
    ToggleFullscreen,
    ToggleBookmarkBar,
    /// The active page entered (`true`) or left element full screen.
    PageFullscreen(bool),
    OpenMenu,
    CloseWindow,
    /// Tab / Shift+Tab left the page: focus the toolbar from its start (`forward`) or end.
    FocusToolbar {
        forward: bool,
    },
    /// Unrecoverable: tell the user and close.
    Fatal(String),
    /// Work for the service worker: history writes, and queries from the history page.
    Service(Job),
}

/// Starts a fresh engine after the old one's browser process died.
pub type EngineFactory = Box<dyn FnMut() -> Result<Box<dyn Engine>, EngineError>>;

pub struct Dispatcher {
    engine: Box<dyn Engine>,
    restart_engine: EngineFactory,
    tabs: TabManager,
    search: SearchEngine,
    /// Bounds for web views, relative to their host window.
    view_bounds: Rect,
    effects: Vec<Effect>,
    started: Instant,
    first_view_logged: bool,
    first_load_logged: bool,
    /// The latest bookmarks from the service worker; `None` until the database is open (or if it
    /// never opens), and then there is no star.
    bookmarks: Option<Snapshot>,
}

impl Dispatcher {
    /// Restores `session` (tabs are records only; the active one loads once the engine has a
    /// view for it) and opens `open_url` in a new active tab. With neither, opens the new-tab page.
    pub fn new(
        engine: Box<dyn Engine>,
        restart_engine: EngineFactory,
        search: SearchEngine,
        session: Session,
        open_url: Option<String>,
        started: Instant,
    ) -> Self {
        let mut tabs = TabManager::new();
        let restored: Vec<TabId> = session
            .tabs
            .iter()
            .filter(|t| !t.url.is_empty())
            .map(|saved| {
                let id = tabs.open(saved.url.clone());
                if let Some(tab) = tabs.get_mut(id) {
                    tab.title = saved.title.clone();
                    tab.muted = saved.muted;
                }
                if saved.pinned {
                    tabs.set_pinned(id, true);
                }
                id
            })
            .collect();
        if !restored.is_empty() {
            info!(tabs = restored.len(), "session restored");
        }
        let first = match open_url {
            Some(url) => {
                let id = tabs.open(url);
                if let Some(tab) = tabs.get_mut(id) {
                    tab.next_visit = Some(VisitSource::Link);
                }
                id
            }
            None => restored
                .get(session.active)
                .or(restored.last())
                .copied()
                .unwrap_or_else(|| tabs.open(NEW_TAB_URL.to_owned())),
        };
        tabs.activate(first, Instant::now());
        let mut dispatcher = Self {
            engine,
            restart_engine,
            tabs,
            search,
            view_bounds: Rect::default(),
            effects: Vec::new(),
            started,
            first_view_logged: false,
            first_load_logged: false,
            bookmarks: None,
        };
        dispatcher.effects.push(Effect::SyncAddress { force: true });
        dispatcher.sync_window_title();
        dispatcher
    }

    pub fn tabs(&self) -> &TabManager {
        &self.tabs
    }

    pub fn search(&self) -> &SearchEngine {
        &self.search
    }

    /// What to save so the tabs come back after a restart or a crash.
    pub fn session(&self) -> Session {
        Session {
            active: self
                .tabs
                .active_id()
                .and_then(|id| self.tabs.index_of(id))
                .unwrap_or(0),
            tabs: self
                .tabs
                .iter()
                .map(|t| SessionTab {
                    url: t.url.clone(),
                    title: t.title.clone(),
                    pinned: t.pinned,
                    muted: t.muted,
                })
                .collect(),
        }
    }

    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// The page area changed size: future views get these bounds and the visible one is resized.
    pub fn set_view_bounds(&mut self, bounds: Rect) {
        self.view_bounds = bounds;
        if let Some(id) = self.ready_active() {
            self.warn_on_err(id, "resize view", |e, tab| e.set_bounds(tab, bounds));
        }
    }

    /// Gives the active page keyboard focus (applies `Effect::FocusPage`).
    pub fn focus_page(&mut self) {
        if let Some(id) = self.ready_active() {
            self.warn_on_err(id, "focus view", |e, tab| e.focus(tab));
        }
    }

    /// Tabs into the page from the toolbar: to its first element (`forward`) or its last.
    pub fn focus_page_from(&mut self, forward: bool) {
        if let Some(id) = self.ready_active() {
            self.warn_on_err(id, "focus view", |e, tab| e.focus_from(tab, forward));
        }
    }

    pub fn parent_window_moved(&mut self) {
        self.engine.parent_window_moved();
    }

    pub fn shutdown(&mut self) {
        info!(tabs = self.tabs.len(), "shutting down");
        self.engine.close_all();
    }

    /// Sends JSON to an internal page shown in `tab` (see `Engine::post_json`).
    pub fn post_json(
        &mut self,
        tab: TabId,
        expected_url: &str,
        json: &str,
    ) -> Result<bool, EngineError> {
        self.engine.post_json(tab, expected_url, json)
    }

    /// The engine's processes, for measuring the process group's memory.
    pub fn engine_processes(&self) -> Vec<EngineProcess> {
        let mut processes = self.engine.processes();
        processes.sort_unstable();
        processes
    }

    /// Stage-4 input for the resource policy (ADR 0005).
    pub fn resource_info(&self, now: Instant) -> Vec<TabResourceInfo> {
        let active = self.tabs.active_id();
        self.tabs
            .iter()
            .map(|tab| TabResourceInfo {
                id: tab.id,
                has_view: tab.lifecycle.has_view(),
                is_active: active == Some(tab.id),
                is_pinned: tab.pinned,
                is_audible: tab.audible,
                is_capturing: false,
                loading_for: tab.loading.then(|| {
                    tab.load_started
                        .map_or(Duration::ZERO, |t| now.saturating_duration_since(t))
                }),
                has_unsaved_input: false,
                can_restore: !tab.url.is_empty(),
                inactive_for: tab
                    .last_active
                    .map(|t| now.saturating_duration_since(t))
                    .unwrap_or(Duration::ZERO),
                host: url_host(&tab.url),
            })
            .collect()
    }

    fn ready_active(&self) -> Option<TabId> {
        self.tabs
            .active()
            .filter(|t| t.lifecycle == Lifecycle::Active)
            .map(|t| t.id)
    }

    // ---- Lifecycle -----------------------------------------------------------------------

    /// Moves a tab through the lifecycle state machine and performs the engine actions.
    /// Returns false for an invalid transition (logged, state unchanged).
    fn transition(&mut self, id: TabId, trigger: Trigger) -> bool {
        let Some(tab) = self.tabs.get_mut(id) else {
            return false;
        };
        let from = tab.lifecycle;
        let (next, actions) = match lifecycle::transition(from, trigger) {
            Ok(step) => step,
            Err(e) => {
                warn!(tab = ?id, "{e}");
                return false;
            }
        };
        tab.lifecycle = next;
        if next == Lifecycle::Discarded && from != Lifecycle::Discarded {
            // The page reloads from its URL when the tab is next shown.
            tab.pending = Some(tab.url.clone());
            tab.loading = false;
            tab.navigation = None;
        }
        if next != from {
            if next.is_resting() || from.is_resting() {
                info!(tab = ?id, ?from, to = ?next, ?trigger, "tab lifecycle");
                self.effects.push(Effect::Repaint);
            } else {
                debug!(tab = ?id, ?from, to = ?next, ?trigger, "tab lifecycle");
            }
        }
        for action in actions {
            self.perform(id, action);
        }
        true
    }

    fn perform(&mut self, id: TabId, action: EngineAction) {
        let bounds = self.view_bounds;
        match action {
            EngineAction::CreateView => {
                if let Err(e) = self.engine.create_view(id, bounds) {
                    // Retried on the next activation (or when the engine reports Ready).
                    if !matches!(e, EngineError::NotReady) {
                        warn!(error = %e, tab = ?id, "create view failed");
                    }
                    if let Some(tab) = self.tabs.get_mut(id) {
                        tab.lifecycle = Lifecycle::NotCreated;
                    }
                }
            }
            EngineAction::Show => {
                self.warn_on_err(id, "resize view", |e, tab| e.set_bounds(tab, bounds));
                self.warn_on_err(id, "show view", |e, tab| e.set_visible(tab, true));
                self.effects.push(Effect::FocusPage { force: false });
            }
            EngineAction::Hide => {
                self.warn_on_err(id, "hide view", |e, tab| e.set_visible(tab, false));
            }
            EngineAction::SetLowMemory(low) => {
                self.warn_on_err(id, "set memory target", |e, tab| e.set_low_memory(tab, low));
            }
            EngineAction::TrySuspend => {
                if let Err(e) = self.engine.try_suspend(id) {
                    warn!(error = %e, tab = ?id, "suspend failed");
                    self.transition(id, Trigger::SuspendFailed);
                }
            }
            EngineAction::Resume => self.warn_on_err(id, "resume", |e, tab| e.resume(tab)),
            EngineAction::CloseView => self.engine.destroy_view(id),
        }
    }

    /// Logs, once per load, each page still loading after the policy's loading protection ran
    /// out: from then on the tab can sleep while the page still reports loading. Returns how
    /// many loads were newly logged.
    pub fn note_overdue_loads(&mut self, now: Instant) -> usize {
        let mut noted = 0;
        for tab in self.tabs.iter_mut() {
            let running = tab
                .load_started
                .map_or(Duration::ZERO, |t| now.saturating_duration_since(t));
            if tab.loading && !tab.load_overdue && running >= LOADING_PROTECTION {
                tab.load_overdue = true;
                noted += 1;
                warn!(
                    tab = ?tab.id,
                    seconds = running.as_secs(),
                    url = %tab.url,
                    "page still loading after its protection ran out"
                );
            }
        }
        noted
    }

    /// Executes the resource policy's decisions (ADR 0004/0005). The policy only proposes;
    /// the lifecycle decides what is valid, so repeated or stale decisions are no-ops.
    pub fn apply_policy(&mut self, decisions: &[(TabId, TabAction)]) {
        for &(id, action) in decisions {
            if self.tabs.active_id() == Some(id) {
                continue;
            }
            let trigger = match action {
                TabAction::KeepAlive => continue,
                TabAction::ReduceMemory => Trigger::ReduceMemory,
                TabAction::Suspend => Trigger::Suspend,
                TabAction::Discard => Trigger::Discard,
            };
            self.transition(id, trigger);
        }
    }

    /// Applies one tier to every background tab at once — benchmarks and tests only (`DRIFT_DEV_COMMANDS`).
    pub fn apply_to_background(&mut self, action: TabAction) {
        let active = self.tabs.active_id();
        let decisions: Vec<(TabId, TabAction)> = self
            .tabs
            .iter()
            .filter(|t| Some(t.id) != active)
            .map(|t| (t.id, action))
            .collect();
        self.apply_policy(&decisions);
    }

    /// New bookmarks from the service worker.
    pub fn set_bookmarks(&mut self, snapshot: Snapshot) {
        self.bookmarks = Some(snapshot);
    }

    pub fn bookmarks(&self) -> Option<&Snapshot> {
        self.bookmarks.as_ref()
    }

    /// The star: whether the active page is bookmarked, or `None` when it can't be (Drift's own
    /// pages, `about:blank`…) or bookmarks are unavailable.
    pub fn active_bookmarked(&self) -> Option<bool> {
        let bookmarks = self.bookmarks.as_ref()?;
        let url = history_url(&self.tabs.active()?.url)?;
        Some(bookmarks.urls.contains(&url))
    }

    /// How many tabs are asleep or discarded (the "N sleeping" pill).
    pub fn resting_tabs(&self) -> usize {
        self.tabs
            .iter()
            .filter(|t| t.lifecycle.is_resting())
            .count()
    }

    // ---- Commands ------------------------------------------------------------------------

    pub fn execute(&mut self, command: Command) {
        debug!(?command, "execute");
        let active = self.tabs.active_id();
        match command {
            Command::Navigate(input) => match navigation::resolve(&input, &self.search) {
                Ok(resolved) => {
                    if let Some(tab) = active {
                        if let Some(t) = self.tabs.get_mut(tab) {
                            t.next_visit = Some(VisitSource::Typed);
                        }
                        self.load(tab, resolved.into_url());
                    }
                }
                Err(reason) => {
                    // Leave the text selected so the user can correct it.
                    debug!(?reason, "address bar input rejected");
                    self.effects.push(Effect::EditAddress);
                }
            },
            Command::Back => self.on_active("go back", |e, tab| e.go_back(tab)),
            Command::Forward => self.on_active("go forward", |e, tab| e.go_forward(tab)),
            Command::Reload { bypass_cache } => {
                let Some(tab) = self.tabs.active() else {
                    return;
                };
                let id = tab.id;
                if tab.showing_error {
                    // Reloading would reload the error page itself; retry the real URL. The
                    // page never loaded, so it counts as the visit that failed (e.g. typed).
                    let url = tab.url.clone();
                    self.set_next_visit(id, tab.visit);
                    self.load(id, url);
                } else {
                    self.set_next_visit(id, VisitSource::Reload);
                    self.on_active("reload", |e, tab| e.reload(tab, bypass_cache));
                }
            }
            Command::Stop => {
                if self.tabs.active().is_some_and(|t| t.loading) {
                    self.on_active("stop", |e, tab| e.stop(tab));
                }
            }
            Command::FocusAddressBar => self.effects.push(Effect::EditAddress),
            Command::NewTab => self.open_tab(NEW_TAB_URL.to_owned()),
            Command::OpenHistory => {
                let open = self
                    .tabs
                    .iter()
                    .find(|t| t.url == HISTORY_URL)
                    .map(|t| t.id);
                match open {
                    Some(id) => self.activate_tab(id),
                    None => self.open_tab(HISTORY_URL.to_owned()),
                }
            }
            Command::ToggleBookmark => self.toggle_bookmark(),
            Command::OpenBookmark { url, new_tab } => self.open_bookmark(url, new_tab),
            Command::DeleteBookmark(id) => {
                self.effects
                    .push(Effect::Service(Job::Bookmarks(BookmarkWrite::Delete {
                        ids: vec![id],
                    })))
            }
            Command::ToggleBookmarkBar => self.effects.push(Effect::ToggleBookmarkBar),
            Command::CloseTab(id) => self.close_tab(id),
            Command::CloseActiveTab => {
                if let Some(id) = active {
                    self.close_tab(id);
                }
            }
            Command::CloseOtherTabs(keep) => {
                // Pinned tabs stay, as in other browsers.
                let others: Vec<TabId> = self
                    .tabs
                    .iter()
                    .filter(|t| t.id != keep && !t.pinned)
                    .map(|t| t.id)
                    .collect();
                self.activate_tab(keep);
                for id in others {
                    self.close_tab(id);
                }
            }
            Command::CloseTabsToTheRight(id) => {
                let Some(index) = self.tabs.index_of(id) else {
                    return;
                };
                let right: Vec<TabId> = self.tabs.iter().skip(index + 1).map(|t| t.id).collect();
                for id in right {
                    self.close_tab(id);
                }
            }
            Command::ReopenClosedTab => {
                if let Some(id) = self.tabs.reopen_closed() {
                    info!(tab = ?id, "closed tab reopened");
                    self.activate_tab(id);
                }
            }
            Command::DuplicateTab(id) => {
                if let Some(url) = self.tabs.get(id).map(|t| t.url.clone()) {
                    let copy = self.tabs.open_after(id, url);
                    self.activate_tab(copy);
                }
            }
            Command::ReloadTab(id) => {
                if active == Some(id) {
                    self.execute(Command::Reload {
                        bypass_cache: false,
                    });
                } else if self.tabs.get(id).is_some_and(|t| t.lifecycle.has_view()) {
                    self.set_next_visit(id, VisitSource::Reload);
                    self.warn_on_err(id, "reload", |e, tab| e.reload(tab, false));
                }
            }
            Command::ActivateTab(id) => self.activate_tab(id),
            Command::CycleTab(offset) => {
                if let Some(id) = self.tabs.neighbor(offset) {
                    self.activate_tab(id);
                }
            }
            Command::SelectTab(index) => {
                if let Some(id) = self.tabs.nth(index) {
                    self.activate_tab(id);
                }
            }
            Command::SelectLastTab => {
                if let Some(id) = self.tabs.last() {
                    self.activate_tab(id);
                }
            }
            Command::SleepTab(id) => {
                if active != Some(id) {
                    self.transition(id, Trigger::Suspend);
                }
            }
            Command::ToggleMute(id) => {
                let Some(tab) = self.tabs.get_mut(id) else {
                    return;
                };
                tab.muted = !tab.muted;
                let muted = tab.muted;
                if tab.lifecycle.has_view() {
                    self.warn_on_err(id, "mute", |e, tab| e.set_muted(tab, muted));
                }
                self.effects.push(Effect::Repaint);
            }
            Command::TogglePin(id) => {
                let pinned = self.tabs.get(id).is_some_and(|t| t.pinned);
                self.tabs.set_pinned(id, !pinned);
                self.effects.push(Effect::Repaint);
            }
            Command::MoveTab { id, index } => {
                let before = self.tabs.index_of(id);
                self.tabs.move_tab(id, index);
                if self.tabs.index_of(id) != before {
                    self.effects.push(Effect::Repaint);
                }
            }
            Command::ToggleFullscreen => self.effects.push(Effect::ToggleFullscreen),
            Command::OpenMenu => self.effects.push(Effect::OpenMenu),
            Command::Quit => self.effects.push(Effect::CloseWindow),
        }
    }

    fn open_tab(&mut self, url: String) {
        let id = self.tabs.open(url);
        info!(tab = ?id, tabs = self.tabs.len(), "tab opened");
        self.activate_tab(id);
    }

    /// `window.open` / `target=_blank`: a new tab next to the opener, owning the page's popup.
    fn open_popup(&mut self, opener: TabId, url: String, request: NewWindowRequest) {
        let id = self.tabs.open_after(opener, url);
        // Whether the page navigates its popup or the tab loads the URL itself, it's a link.
        self.set_next_visit(id, VisitSource::Link);
        match self.engine.adopt_new_window(request, id, self.view_bounds) {
            Ok(()) => {
                if let Some(tab) = self.tabs.get_mut(id) {
                    tab.lifecycle = Lifecycle::Creating;
                    // The page navigates its popup itself.
                    tab.pending = None;
                }
            }
            // The tab loads the URL in a normal view instead.
            Err(e) => warn!(error = %e, tab = ?id, "couldn't adopt the popup"),
        }
        info!(tab = ?id, ?opener, tabs = self.tabs.len(), "popup opened as a tab");
        self.activate_tab(id);
    }

    fn activate_tab(&mut self, id: TabId) {
        if self.tabs.active_id() == Some(id) {
            return;
        }
        if let Some(previous) = self.tabs.activate(id, Instant::now()) {
            self.transition(previous, Trigger::Deactivate);
        }
        self.effects.push(Effect::SyncAddress { force: true });
        if self.tabs.active().is_some_and(|t| t.is_new_tab_page()) {
            self.effects.push(Effect::EditAddress);
            self.show_active();
        } else {
            // Switching tabs moves focus to the page, even from the address bar.
            self.show_active();
            self.effects.push(Effect::FocusPage { force: true });
        }
    }

    fn close_tab(&mut self, id: TabId) {
        let Some(closed) = self.tabs.close(id, Instant::now()) else {
            return;
        };
        // A view still being created is destroyed when its ViewReady arrives.
        self.engine.destroy_view(id);
        info!(tab = ?id, tabs = self.tabs.len(), views = self.live_views(), "tab closed");
        debug!(url = %closed.tab.url, "closed tab");
        if self.tabs.is_empty() {
            self.effects.push(Effect::CloseWindow);
            return;
        }
        if closed.next_active.is_some() {
            self.effects.push(Effect::SyncAddress { force: true });
            self.show_active();
            if !self.tabs.active().is_some_and(|t| t.is_new_tab_page()) {
                self.effects.push(Effect::FocusPage { force: true });
            }
        }
        self.effects.push(Effect::Repaint);
    }

    /// Makes the active tab's view visible, creating it first if needed.
    fn show_active(&mut self) {
        let Some(tab) = self.tabs.active() else {
            return;
        };
        let (id, lifecycle) = (tab.id, tab.lifecycle);
        if lifecycle == Lifecycle::Active {
            // Already visible (e.g. after closing a tab): make sure it fits and shows.
            self.perform(id, EngineAction::Show);
        } else {
            self.transition(id, Trigger::Activate);
        }
        self.sync_window_title();
        self.effects.push(Effect::Repaint);
    }

    fn load(&mut self, id: TabId, url: String) {
        let is_active = self.tabs.active_id() == Some(id);
        let Some(tab) = self.tabs.get_mut(id) else {
            return;
        };
        tab.url = url.clone();
        if !tab.lifecycle.has_view() {
            tab.pending = Some(url);
            return;
        }
        if is_active {
            self.effects.push(Effect::SyncAddress { force: true });
        }
        self.warn_on_err(id, "navigate", |e, tab| e.navigate(tab, &url));
        if is_active && url != NEW_TAB_URL {
            self.effects.push(Effect::FocusPage { force: true });
        }
    }

    fn show_error(&mut self, id: TabId, page: ErrorPage) {
        let Some(tab) = self.tabs.get_mut(id) else {
            return;
        };
        let html = error_page::render(page, &tab.url);
        tab.showing_error = true;
        tab.expect_error_page = true;
        self.warn_on_err(id, "show error page", |e, tab| e.show_html(tab, &html));
    }

    fn sync_window_title(&mut self) {
        let title = self.tabs.active().map_or_else(
            || "Drift".to_owned(),
            |t| format!("{} — Drift", t.display_title()),
        );
        self.effects.push(Effect::WindowTitle(title));
    }

    // ---- Engine events -------------------------------------------------------------------

    pub fn handle(&mut self, event: EngineEvent) {
        match &event {
            EngineEvent::FaviconChanged { tab, png } => {
                debug!(?tab, bytes = png.len(), "engine event: favicon");
            }
            event => debug!(?event, "engine event"),
        }
        match event {
            EngineEvent::Ready => self.show_active(),
            EngineEvent::StartFailed(message) => {
                self.fatal(format!("Drift couldn't start its web engine: {message}"))
            }
            EngineEvent::ViewReady(tab) => self.on_view_ready(tab),
            EngineEvent::ViewFailed { tab, message } => self.on_view_failed(tab, &message),
            EngineEvent::NavigationStarting {
                tab,
                navigation,
                url,
            } => {
                let Some(t) = self.tabs.get_mut(tab) else {
                    return;
                };
                if std::mem::take(&mut t.expect_error_page) {
                    return;
                }
                // Redirects keep their navigation's id, and its source.
                if t.navigation != Some(navigation) {
                    t.visit = t.next_visit.take().unwrap_or(VisitSource::Link);
                }
                t.navigation = Some(navigation);
                t.showing_error = false;
                t.loading = true;
                t.load_started = Some(Instant::now());
                t.load_finished = None;
                t.load_overdue = false;
                t.url = url;
                self.on_tab_changed(tab);
            }
            EngineEvent::NavigationCompleted {
                tab,
                navigation,
                outcome,
            } => {
                let Some(t) = self.tabs.get_mut(tab) else {
                    return;
                };
                // A superseded navigation (or our own error page) finishing late must not end
                // the current load or show an error over it.
                if t.navigation != Some(navigation) {
                    debug!(?tab, navigation, ?outcome, "ignoring a stale navigation");
                    return;
                }
                t.navigation = None;
                t.loading = false;
                t.load_finished = Some(Instant::now());
                if std::mem::take(&mut t.load_overdue) {
                    let seconds = t
                        .load_started
                        .map(|s| s.elapsed().as_secs_f32())
                        .unwrap_or_default();
                    info!(?tab, seconds, ?outcome, url = %t.url, "overdue load finished");
                }
                let showing_error = t.showing_error;
                self.on_tab_changed(tab);
                match outcome {
                    LoadOutcome::Success => {
                        self.log_first_load(tab);
                        if !showing_error {
                            self.page_loaded(tab);
                        }
                    }
                    LoadOutcome::Cancelled => {}
                    LoadOutcome::Failed(error) => {
                        if let Some(t) = self.tabs.get_mut(tab) {
                            t.history_url = None;
                        }
                        if !showing_error {
                            info!(?tab, ?error, "navigation failed");
                            self.show_error(tab, ErrorPage::Network(error));
                        }
                    }
                }
            }
            EngineEvent::SourceChanged { tab, url } => {
                // Our error page reports about:blank; keep showing the URL that failed.
                if let Some(t) = self.tabs.get_mut(tab).filter(|t| !t.showing_error) {
                    t.url = url;
                    self.on_tab_changed(tab);
                    self.address_changed_in_page(tab);
                }
            }
            EngineEvent::TitleChanged { tab, title } => {
                if let Some(t) = self.tabs.get_mut(tab) {
                    t.title = title;
                    self.on_tab_changed(tab);
                    self.title_changed(tab);
                }
            }
            EngineEvent::HistoryChanged {
                tab,
                can_go_back,
                can_go_forward,
            } => {
                if let Some(t) = self.tabs.get_mut(tab) {
                    (t.can_go_back, t.can_go_forward) = (can_go_back, can_go_forward);
                    self.on_tab_changed(tab);
                }
            }
            EngineEvent::FullscreenChanged { tab, fullscreen } => {
                if self.tabs.active_id() == Some(tab) {
                    self.effects.push(Effect::PageFullscreen(fullscreen));
                }
            }
            EngineEvent::NewWindowRequested {
                opener,
                url,
                request,
            } => self.open_popup(opener, url, request),
            EngineEvent::RendererFailed { tab, unresponsive } => {
                let Some(t) = self.tabs.get_mut(tab) else {
                    return;
                };
                warn!(?tab, unresponsive, "renderer failed");
                t.loading = false;
                t.navigation = None;
                self.on_tab_changed(tab);
                self.show_error(
                    tab,
                    if unresponsive {
                        ErrorPage::Unresponsive
                    } else {
                        ErrorPage::Crashed
                    },
                );
            }
            EngineEvent::SuspendCompleted { tab, suspended } => {
                let sleeping = self
                    .tabs
                    .get(tab)
                    .is_some_and(|t| t.lifecycle == Lifecycle::Sleeping);
                if !suspended && sleeping {
                    debug!(?tab, "the page declined to suspend");
                    self.transition(tab, Trigger::SuspendFailed);
                }
            }
            EngineEvent::FaviconChanged { tab, png } => {
                if let Some(t) = self.tabs.get_mut(tab) {
                    let site = history_url(&t.url)
                        .filter(|_| !t.showing_error)
                        .map(|url| url_host(&url))
                        .filter(|host| !host.is_empty());
                    if let Some(host) = site
                        && !png.is_empty()
                        && png.len() <= MAX_STORED_ICON
                        && t.favicon.as_deref() != Some(png.as_slice())
                    {
                        self.effects
                            .push(Effect::Service(Job::History(HistoryWrite::Icon {
                                host,
                                png: png.clone(),
                            })));
                    }
                    t.favicon = (!png.is_empty()).then(|| png.into());
                    self.effects.push(Effect::Repaint);
                }
            }
            EngineEvent::PageMessage { tab, source, json } => {
                self.on_page_message(tab, &source, &json);
            }
            EngineEvent::AudioChanged { tab, playing } => {
                if let Some(t) = self.tabs.get_mut(tab) {
                    t.audible = playing;
                    self.effects.push(Effect::Repaint);
                }
            }
            EngineEvent::FocusLeavingPage { tab, forward } => {
                if self.tabs.active_id() == Some(tab) {
                    self.effects.push(Effect::FocusToolbar { forward });
                }
            }
            EngineEvent::BrowserProcessExited => self.restart_engine(),
            // Only the active tab's view has focus, so its keys act on the active tab.
            EngineEvent::KeyPressed { chord, .. } => {
                if let Some(command) = shortcuts::command_for(chord) {
                    self.execute(command);
                }
            }
        }
    }

    fn on_view_ready(&mut self, id: TabId) {
        let active = self.tabs.active_id() == Some(id);
        let Some(tab) = self.tabs.get_mut(id) else {
            // The tab was closed while its view was being created.
            debug!(tab = ?id, "view ready for a closed tab; destroying it");
            self.engine.destroy_view(id);
            return;
        };
        let pending = tab.pending.take();
        if pending.is_some() && tab.next_visit.is_none() {
            // A restored, discarded or crashed tab loading its page again: not a new visit.
            tab.next_visit = Some(VisitSource::Reload);
        }
        let muted = tab.muted;
        if !self.first_view_logged {
            self.first_view_logged = true;
            info!(ms = self.started.elapsed().as_millis(), "first view ready");
        }
        self.transition(id, Trigger::ViewReady { active });
        info!(tab = ?id, views = self.live_views(), "view ready");
        if muted {
            self.warn_on_err(id, "mute", |e, tab| e.set_muted(tab, true));
        }
        if active {
            self.sync_window_title();
            self.effects.push(Effect::Repaint);
        }
        if let Some(url) = pending {
            self.load(id, url);
        }
    }

    // ---- History -------------------------------------------------------------------------

    fn toggle_bookmark(&mut self) {
        let (Some(bookmarked), Some(tab)) = (self.active_bookmarked(), self.tabs.active()) else {
            return;
        };
        let Some(url) = history_url(&tab.url) else {
            return;
        };
        let write = if bookmarked {
            BookmarkWrite::RemoveUrl { url }
        } else {
            BookmarkWrite::Add {
                parent: bookmarks::BAR,
                title: tab.title.clone(),
                url,
            }
        };
        self.effects.push(Effect::Service(Job::Bookmarks(write)));
    }

    fn open_bookmark(&mut self, url: String, new_tab: bool) {
        // Bookmarks only hold web and file addresses; anything else didn't come from them.
        if history::recordable_url(&url).is_none() {
            return;
        }
        let id = match self.tabs.active_id() {
            Some(active) if !new_tab => {
                self.set_next_visit(active, VisitSource::Link);
                self.load(active, url);
                return;
            }
            Some(active) => self.tabs.open_after(active, url),
            None => self.tabs.open(url),
        };
        self.set_next_visit(id, VisitSource::Link);
        info!(tab = ?id, tabs = self.tabs.len(), "tab opened from a bookmark");
        self.activate_tab(id);
    }

    fn set_next_visit(&mut self, id: TabId, source: VisitSource) {
        if let Some(tab) = self.tabs.get_mut(id) {
            tab.next_visit = Some(source);
        }
    }

    /// A page finished loading: record the visit unless it only came back (reload, restore).
    fn page_loaded(&mut self, id: TabId) {
        let Some(tab) = self.tabs.get_mut(id) else {
            return;
        };
        tab.history_url = history_url(&tab.url);
        tab.title_updates_left = TITLE_UPDATES_PER_VISIT;
        let Some(url) = tab.history_url.clone() else {
            return;
        };
        if tab.visit != VisitSource::Reload {
            self.effects
                .push(Effect::Service(Job::History(HistoryWrite::Visit {
                    url,
                    title: tab.title.clone(),
                    typed: tab.visit == VisitSource::Typed,
                })));
        }
    }

    /// The address changed without a new document (a single-page app, `history.pushState`):
    /// a new visit unless only the `#fragment` changed. Changes during a load belong to it.
    fn address_changed_in_page(&mut self, id: TabId) {
        let Some(tab) = self.tabs.get_mut(id).filter(|t| t.navigation.is_none()) else {
            return;
        };
        let Some(url) = history_url(&tab.url) else {
            return;
        };
        let same_page = tab
            .history_url
            .as_deref()
            .is_some_and(|seen| history::without_fragment(seen) == history::without_fragment(&url));
        if same_page {
            return;
        }
        tab.visit = VisitSource::Link;
        self.page_loaded(id);
    }

    /// The shown page set its title: update the stored one (a few times per visit at most).
    /// During a load the title belongs to the incoming page and is recorded with it.
    fn title_changed(&mut self, id: TabId) {
        let Some(tab) = self
            .tabs
            .get_mut(id)
            .filter(|t| t.navigation.is_none() && t.title_updates_left > 0)
        else {
            return;
        };
        let (Some(url), title) = (tab.history_url.clone(), tab.title.trim()) else {
            return;
        };
        if title.is_empty() {
            return;
        }
        tab.title_updates_left -= 1;
        let title = title.to_owned();
        self.effects
            .push(Effect::Service(Job::History(HistoryWrite::Title {
                url,
                title,
            })));
    }

    /// A message from an internal page (the engine passes on only those). Only the history
    /// page, still showing in that tab, may ask anything (ADR 0009).
    fn on_page_message(&mut self, tab: TabId, source: &str, json: &str) {
        let is_history = |url: &str| history::without_fragment(url) == HISTORY_URL;
        if !is_history(source) || !self.tabs.get(tab).is_some_and(|t| is_history(&t.url)) {
            debug!(?tab, "ignored a message from an internal page");
            return;
        }
        let Some(request) = history_page::parse(json) else {
            warn!(?tab, "ignored an unknown request from the history page");
            return;
        };
        match request {
            PageRequest::Query { id, query } => {
                let to = ReplyTo { tab, request: id };
                self.effects
                    .push(Effect::Service(Job::HistoryQuery { to, query }));
            }
            PageRequest::Delete { id, visits } => {
                let to = ReplyTo { tab, request: id };
                self.effects
                    .push(Effect::Service(Job::HistoryDelete { to, visits }));
            }
            PageRequest::Open { url, new_tab } => {
                // Only what history could contain; never a script or another internal page.
                let Some(url) = history_url(&url) else {
                    warn!(
                        ?tab,
                        "the history page asked to open an address it can't contain"
                    );
                    return;
                };
                if new_tab {
                    let id = self.tabs.open_after(tab, url);
                    self.set_next_visit(id, VisitSource::Link);
                    self.effects.push(Effect::Repaint);
                } else {
                    self.set_next_visit(tab, VisitSource::Link);
                    self.load(tab, url);
                }
            }
        }
    }

    fn on_view_failed(&mut self, id: TabId, message: &str) {
        let Some(tab) = self.tabs.get_mut(id) else {
            return;
        };
        // A popup that couldn't be adopted loads its URL in a normal view instead.
        if tab.pending.is_none() {
            tab.pending = Some(tab.url.clone());
        }
        self.transition(id, Trigger::ViewFailed);
        if self.live_views() == 0 {
            // Nothing works without views; the engine itself is broken.
            self.fatal(format!("Drift couldn't open a tab: {message}"));
        } else {
            warn!(tab = ?id, message, "view creation failed");
        }
    }

    fn live_views(&self) -> usize {
        self.tabs.iter().filter(|t| t.lifecycle.has_view()).count()
    }

    /// A tab's URL, title or loading state changed: refresh what shows it.
    fn on_tab_changed(&mut self, id: TabId) {
        if self.tabs.active_id() == Some(id) {
            self.effects.push(Effect::SyncAddress { force: false });
            self.sync_window_title();
        }
        self.effects.push(Effect::Repaint);
    }

    fn restart_engine(&mut self) {
        warn!("WebView2 browser process exited; restarting the engine");
        self.engine.close_all();
        match (self.restart_engine)() {
            Ok(engine) => {
                self.engine = engine;
                // Every view is gone. The active tab gets a new one when the engine is Ready;
                // the others when they are next shown.
                let ids: Vec<TabId> = self.tabs.iter().map(|t| t.id).collect();
                for id in ids {
                    self.transition(id, Trigger::EngineLost);
                }
                for tab in self.tabs.iter_mut() {
                    tab.loading = false;
                    tab.audible = false;
                    tab.navigation = None;
                    tab.showing_error = false;
                    tab.expect_error_page = false;
                    tab.pending = Some(tab.url.clone());
                }
                self.effects.push(Effect::Repaint);
            }
            Err(e) => self.fatal(format!(
                "Drift's web engine stopped and couldn't restart: {e}"
            )),
        }
    }

    fn log_first_load(&mut self, id: TabId) {
        if !self.first_load_logged {
            self.first_load_logged = true;
            info!(
                ms = self.started.elapsed().as_millis(),
                url = %self.tabs.get(id).map_or("", |t| &t.url),
                "first page loaded"
            );
        }
    }

    fn fatal(&mut self, message: String) {
        error!(message, "fatal error");
        self.effects.push(Effect::Fatal(message));
    }

    /// Runs an engine call for the active tab; see [`Self::warn_on_err`].
    fn on_active(
        &mut self,
        what: &str,
        call: impl FnOnce(&mut dyn Engine, TabId) -> Result<(), EngineError>,
    ) {
        if let Some(id) = self.tabs.active_id() {
            self.warn_on_err(id, what, call);
        }
    }

    /// Runs an engine call for a tab, logging (not propagating) failures:
    /// a failed back/forward/reload must never take the browser down.
    fn warn_on_err(
        &mut self,
        tab: TabId,
        what: &str,
        call: impl FnOnce(&mut dyn Engine, TabId) -> Result<(), EngineError>,
    ) {
        if let Err(e) = call(self.engine.as_mut(), tab) {
            warn!(error = %e, ?tab, "{what} failed");
        }
    }
}

/// `url` as stored in history, or `None` for pages it skips (Drift's own pages included).
fn history_url(url: &str) -> Option<String> {
    history::recordable_url(url).filter(|u| !url_host(u).eq_ignore_ascii_case(INTERNAL_HOST))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        engine::fake::{Call, FakeEngine},
        models::NavError,
        tabs::manager::PERFORMANCE_URL,
    };

    const BOUNDS: Rect = Rect {
        x: 0,
        y: 0,
        width: 800,
        height: 600,
    };

    /// A dispatcher whose first tab (TabId 1) has a live view, with calls and effects cleared.
    fn running() -> (Dispatcher, FakeEngine) {
        let (mut d, engine) = starting(FakeEngine::ready());
        d.handle(EngineEvent::Ready);
        d.handle(EngineEvent::ViewReady(TabId(1)));
        engine.take_calls();
        d.take_effects();
        (d, engine)
    }

    fn starting(engine: FakeEngine) -> (Dispatcher, FakeEngine) {
        let restart = engine.clone();
        let mut d = Dispatcher::new(
            Box::new(engine.clone()),
            Box::new(move || Ok(Box::new(restart.clone()) as Box<dyn Engine>)),
            SearchEngine::GOOGLE,
            Session::default(),
            Some("https://start.test/".to_owned()),
            Instant::now(),
        );
        d.set_view_bounds(BOUNDS);
        (d, engine)
    }

    fn active(d: &Dispatcher) -> TabId {
        d.tabs().active_id().expect("an active tab")
    }

    #[test]
    fn first_tab_waits_for_the_engine_then_loads() {
        let engine = FakeEngine::default();
        let (mut d, engine) = starting(engine);
        // Not ready: no view yet, nothing recorded.
        assert!(engine.take_calls().is_empty());

        engine.set_ready(true);
        d.handle(EngineEvent::Ready);
        assert_eq!(engine.take_calls(), vec![Call::CreateView(TabId(1))]);

        d.handle(EngineEvent::ViewReady(TabId(1)));
        assert_eq!(
            engine.take_calls(),
            vec![
                Call::SetBounds(TabId(1), BOUNDS),
                Call::SetVisible(TabId(1), true),
                Call::Navigate(TabId(1), "https://start.test/".into()),
            ]
        );
        assert!(
            d.take_effects()
                .contains(&Effect::FocusPage { force: true })
        );
    }

    #[test]
    fn new_tab_hides_the_old_view_and_edits_the_address() {
        let (mut d, engine) = running();
        d.execute(Command::NewTab);
        let tab = active(&d);
        assert_eq!(tab, TabId(2));
        assert_eq!(
            engine.take_calls(),
            vec![Call::SetVisible(TabId(1), false), Call::CreateView(tab)]
        );
        assert!(d.take_effects().contains(&Effect::EditAddress));

        d.handle(EngineEvent::ViewReady(tab));
        let calls = engine.take_calls();
        assert!(calls.contains(&Call::SetVisible(tab, true)));
        assert!(calls.contains(&Call::Navigate(tab, NEW_TAB_URL.into())));
    }

    #[test]
    fn activating_switches_visible_views() {
        let (mut d, engine) = running();
        d.execute(Command::NewTab);
        d.handle(EngineEvent::ViewReady(TabId(2)));
        engine.take_calls();

        d.execute(Command::ActivateTab(TabId(1)));
        assert_eq!(
            engine.take_calls(),
            vec![
                Call::SetVisible(TabId(2), false),
                Call::SetBounds(TabId(1), BOUNDS),
                Call::SetVisible(TabId(1), true),
            ]
        );
        assert!(
            d.take_effects()
                .contains(&Effect::FocusPage { force: true })
        );
        // Activating the active tab does nothing.
        d.execute(Command::ActivateTab(TabId(1)));
        assert!(engine.take_calls().is_empty());
    }

    #[test]
    fn closing_the_active_tab_shows_its_neighbor() {
        let (mut d, engine) = running();
        d.execute(Command::NewTab);
        d.handle(EngineEvent::ViewReady(TabId(2)));
        d.execute(Command::ActivateTab(TabId(1)));
        engine.take_calls();

        d.execute(Command::CloseActiveTab);
        assert_eq!(active(&d), TabId(2));
        let calls = engine.take_calls();
        assert_eq!(calls[0], Call::DestroyView(TabId(1)));
        assert!(calls.contains(&Call::SetVisible(TabId(2), true)));
    }

    #[test]
    fn closing_the_last_tab_closes_the_window() {
        let (mut d, engine) = running();
        d.execute(Command::CloseTab(TabId(1)));
        assert_eq!(engine.take_calls(), vec![Call::DestroyView(TabId(1))]);
        assert!(d.take_effects().contains(&Effect::CloseWindow));
        assert!(d.tabs().is_empty());
    }

    #[test]
    fn a_view_finishing_after_its_tab_closed_is_destroyed() {
        let (mut d, engine) = running();
        d.execute(Command::NewTab);
        d.execute(Command::CloseTab(TabId(2)));
        engine.take_calls();
        d.handle(EngineEvent::ViewReady(TabId(2)));
        assert_eq!(engine.take_calls(), vec![Call::DestroyView(TabId(2))]);
    }

    #[test]
    fn navigate_resolves_searches_and_rejects_scripts() {
        let (mut d, engine) = running();
        d.execute(Command::Navigate("rust ownership".into()));
        assert_eq!(
            engine.take_calls(),
            vec![Call::Navigate(
                TabId(1),
                "https://www.google.com/search?q=rust+ownership".into()
            )]
        );
        d.take_effects();
        d.execute(Command::Navigate("javascript:alert(1)".into()));
        assert!(engine.take_calls().is_empty());
        assert_eq!(d.take_effects(), vec![Effect::EditAddress]);
    }

    #[test]
    fn failed_navigation_shows_an_error_page_and_reload_retries_the_url() {
        let (mut d, engine) = running();
        let url = "https://nope.invalid/".to_owned();
        d.handle(EngineEvent::NavigationStarting {
            tab: TabId(1),
            navigation: 7,
            url: url.clone(),
        });
        d.handle(EngineEvent::NavigationCompleted {
            tab: TabId(1),
            navigation: 7,
            outcome: LoadOutcome::Failed(NavError::NameNotResolved),
        });
        assert_eq!(engine.take_calls(), vec![Call::ShowHtml(TabId(1))]);

        d.execute(Command::Reload {
            bypass_cache: false,
        });
        assert_eq!(engine.take_calls(), vec![Call::Navigate(TabId(1), url)]);
    }

    #[test]
    fn a_superseded_navigation_failing_late_is_ignored() {
        let (mut d, engine) = running();
        for (navigation, url) in [(1, "https://slow.test/"), (2, "https://example.com/")] {
            d.handle(EngineEvent::NavigationStarting {
                tab: TabId(1),
                navigation,
                url: url.into(),
            });
        }
        d.handle(EngineEvent::NavigationCompleted {
            tab: TabId(1),
            navigation: 1,
            outcome: LoadOutcome::Failed(NavError::Other),
        });
        assert!(engine.take_calls().is_empty(), "no error page");
        assert!(d.tabs().get(TabId(1)).is_some_and(|t| t.loading));

        d.handle(EngineEvent::NavigationCompleted {
            tab: TabId(1),
            navigation: 2,
            outcome: LoadOutcome::Success,
        });
        assert!(d.tabs().get(TabId(1)).is_some_and(|t| !t.loading));
    }

    #[test]
    fn an_overdue_load_is_noted_once_per_load() {
        let (mut d, _engine) = running();
        let start = |d: &mut Dispatcher, navigation| {
            d.handle(EngineEvent::NavigationStarting {
                tab: TabId(1),
                navigation,
                url: "https://stuck.test/".into(),
            });
        };
        start(&mut d, 1);
        let now = Instant::now();
        assert_eq!(d.note_overdue_loads(now), 0, "within the protection");
        let later = now + LOADING_PROTECTION + Duration::from_secs(1);
        assert_eq!(d.note_overdue_loads(later), 1);
        assert_eq!(d.note_overdue_loads(later), 0, "only once");

        d.handle(EngineEvent::NavigationCompleted {
            tab: TabId(1),
            navigation: 1,
            outcome: LoadOutcome::Success,
        });
        assert_eq!(
            d.note_overdue_loads(later),
            0,
            "finished loads are not noted"
        );

        start(&mut d, 2);
        let later = Instant::now() + LOADING_PROTECTION;
        assert_eq!(d.note_overdue_loads(later), 1, "a new load is noted again");
    }

    #[test]
    fn popups_are_adopted_next_to_their_opener() {
        let (mut d, engine) = running();
        d.execute(Command::NewTab);
        d.execute(Command::ActivateTab(TabId(1)));
        engine.take_calls();

        let request = NewWindowRequest(5);
        d.handle(EngineEvent::NewWindowRequested {
            opener: TabId(1),
            url: "https://popup.test/".into(),
            request,
        });
        let popup = active(&d);
        let order: Vec<TabId> = d.tabs().iter().map(|t| t.id).collect();
        assert_eq!(order, vec![TabId(1), popup, TabId(2)]);
        let calls = engine.take_calls();
        assert_eq!(calls[0], Call::AdoptNewWindow(request, popup));
        // The page navigates its own popup.
        d.handle(EngineEvent::ViewReady(popup));
        assert!(
            !engine
                .take_calls()
                .iter()
                .any(|c| matches!(c, Call::Navigate(..)))
        );
    }

    #[test]
    fn a_popup_that_cannot_be_adopted_loads_normally() {
        let (mut d, engine) = running();
        engine.fail_adopt();
        d.handle(EngineEvent::NewWindowRequested {
            opener: TabId(1),
            url: "https://popup.test/".into(),
            request: NewWindowRequest(1),
        });
        let popup = active(&d);
        assert!(engine.take_calls().contains(&Call::CreateView(popup)));
        d.handle(EngineEvent::ViewReady(popup));
        assert!(
            engine
                .take_calls()
                .contains(&Call::Navigate(popup, "https://popup.test/".into()))
        );
    }

    #[test]
    fn engine_restart_recreates_the_active_view_and_reloads() {
        let (mut d, engine) = running();
        d.handle(EngineEvent::NavigationStarting {
            tab: TabId(1),
            navigation: 1,
            url: "https://kept.test/".into(),
        });
        engine.take_calls();
        d.handle(EngineEvent::BrowserProcessExited);
        assert_eq!(engine.take_calls(), vec![Call::CloseAll]);
        d.handle(EngineEvent::Ready);
        assert_eq!(engine.take_calls(), vec![Call::CreateView(TabId(1))]);
        d.handle(EngineEvent::ViewReady(TabId(1)));
        assert!(
            engine
                .take_calls()
                .contains(&Call::Navigate(TabId(1), "https://kept.test/".into()))
        );
    }

    #[test]
    fn cycling_and_numbered_selection() {
        let (mut d, _engine) = running();
        d.execute(Command::NewTab);
        d.execute(Command::NewTab);
        d.execute(Command::CycleTab(1));
        assert_eq!(active(&d), TabId(1));
        d.execute(Command::CycleTab(-1));
        assert_eq!(active(&d), TabId(3));
        d.execute(Command::SelectTab(1));
        assert_eq!(active(&d), TabId(2));
        d.execute(Command::SelectLastTab);
        assert_eq!(active(&d), TabId(3));
        // Out of range does nothing.
        d.execute(Command::SelectTab(7));
        assert_eq!(active(&d), TabId(3));
    }

    #[test]
    fn page_events_only_count_for_the_active_tab() {
        let (mut d, _engine) = running();
        d.execute(Command::NewTab);
        d.take_effects();
        d.handle(EngineEvent::FullscreenChanged {
            tab: TabId(1),
            fullscreen: true,
        });
        d.handle(EngineEvent::FocusLeavingPage {
            tab: TabId(1),
            forward: true,
        });
        assert!(d.take_effects().is_empty());
        d.handle(EngineEvent::FocusLeavingPage {
            tab: TabId(2),
            forward: false,
        });
        assert_eq!(
            d.take_effects(),
            vec![Effect::FocusToolbar { forward: false }]
        );
    }

    #[test]
    fn resource_info_marks_only_the_active_tab() {
        let (mut d, _engine) = running();
        d.execute(Command::NewTab);
        let info = d.resource_info(Instant::now());
        assert_eq!(info.len(), 2);
        assert!(!info[0].is_active && info[1].is_active);
    }

    #[test]
    fn resource_info_reports_the_current_host() {
        let (mut d, _engine) = running();
        assert_eq!(d.resource_info(Instant::now())[0].host, "start.test");
        d.handle(EngineEvent::SourceChanged {
            tab: TabId(1),
            url: "https://www.YouTube.com/watch?v=1".into(),
        });
        assert_eq!(d.resource_info(Instant::now())[0].host, "www.youtube.com");
    }

    /// Tab 1 is a background tab with a live view; tab 2 (new-tab page) is active.
    fn with_background_tab() -> (Dispatcher, FakeEngine) {
        let (mut d, engine) = running();
        d.execute(Command::NewTab);
        d.handle(EngineEvent::ViewReady(TabId(2)));
        engine.take_calls();
        d.take_effects();
        (d, engine)
    }

    fn lifecycle_of(d: &Dispatcher, id: TabId) -> Lifecycle {
        d.tabs().get(id).expect("tab").lifecycle
    }

    #[test]
    fn policy_tiers_are_executed_once_each() {
        let (mut d, engine) = with_background_tab();
        d.apply_policy(&[(TabId(1), TabAction::ReduceMemory)]);
        assert_eq!(
            engine.take_calls(),
            vec![Call::SetLowMemory(TabId(1), true)]
        );
        d.apply_policy(&[(TabId(1), TabAction::ReduceMemory)]);
        assert!(
            engine.take_calls().is_empty(),
            "repeated decision is a no-op"
        );

        d.apply_policy(&[(TabId(1), TabAction::Suspend)]);
        assert_eq!(engine.take_calls(), vec![Call::TrySuspend(TabId(1))]);
        assert_eq!(lifecycle_of(&d, TabId(1)), Lifecycle::Sleeping);
        assert_eq!(d.resting_tabs(), 1);
        d.apply_policy(&[(TabId(1), TabAction::Suspend)]);
        assert!(engine.take_calls().is_empty());
    }

    #[test]
    fn a_sleeping_tab_resumes_with_its_page_intact() {
        let (mut d, engine) = with_background_tab();
        d.execute(Command::SleepTab(TabId(1)));
        engine.take_calls();
        d.execute(Command::ActivateTab(TabId(1)));
        assert_eq!(
            engine.take_calls(),
            vec![
                Call::SetVisible(TabId(2), false),
                Call::Resume(TabId(1)),
                Call::SetLowMemory(TabId(1), false),
                Call::SetBounds(TabId(1), BOUNDS),
                Call::SetVisible(TabId(1), true),
            ]
        );
        // No reload: the page state survives sleep.
        assert_eq!(lifecycle_of(&d, TabId(1)), Lifecycle::Active);
        assert_eq!(d.resting_tabs(), 0);
    }

    #[test]
    fn a_discarded_tab_reloads_its_url() {
        let (mut d, engine) = with_background_tab();
        d.apply_policy(&[(TabId(1), TabAction::Discard)]);
        assert_eq!(engine.take_calls(), vec![Call::DestroyView(TabId(1))]);
        assert_eq!(lifecycle_of(&d, TabId(1)), Lifecycle::Discarded);

        d.execute(Command::ActivateTab(TabId(1)));
        assert!(engine.take_calls().contains(&Call::CreateView(TabId(1))));
        d.handle(EngineEvent::ViewReady(TabId(1)));
        assert!(
            engine
                .take_calls()
                .contains(&Call::Navigate(TabId(1), "https://start.test/".into()))
        );
    }

    #[test]
    fn the_policy_never_touches_the_active_tab() {
        let (mut d, engine) = with_background_tab();
        for action in [
            TabAction::ReduceMemory,
            TabAction::Suspend,
            TabAction::Discard,
        ] {
            d.apply_policy(&[(TabId(2), action)]);
        }
        d.execute(Command::SleepTab(TabId(2)));
        assert!(engine.take_calls().is_empty());
        assert_eq!(lifecycle_of(&d, TabId(2)), Lifecycle::Active);
    }

    #[test]
    fn a_refused_suspend_leaves_the_tab_in_the_background() {
        let (mut d, _engine) = with_background_tab();
        d.execute(Command::SleepTab(TabId(1)));
        d.handle(EngineEvent::SuspendCompleted {
            tab: TabId(1),
            suspended: false,
        });
        assert_eq!(
            lifecycle_of(&d, TabId(1)),
            Lifecycle::Background { reduced: false }
        );
        // A late success report changes nothing.
        d.handle(EngineEvent::SuspendCompleted {
            tab: TabId(1),
            suspended: true,
        });
        assert_eq!(
            lifecycle_of(&d, TabId(1)),
            Lifecycle::Background { reduced: false }
        );
    }

    #[test]
    fn an_audible_tab_is_never_put_to_sleep_by_the_policy() {
        use crate::{
            models::ResourcePreferences,
            performance::{
                policy::{self, ModeTimings},
                pressure::MemoryPressure,
            },
        };
        let (mut d, engine) = with_background_tab();
        d.handle(EngineEvent::AudioChanged {
            tab: TabId(1),
            playing: true,
        });
        let prefs = ResourcePreferences::default();
        let timings = ModeTimings::for_mode(prefs.mode, false);
        // An hour later, under every pressure level.
        let later = Instant::now() + Duration::from_secs(3600);
        for pressure in [
            MemoryPressure::Normal,
            MemoryPressure::Elevated,
            MemoryPressure::High,
        ] {
            let plan = policy::plan(&prefs, &timings, pressure, &d.resource_info(later));
            d.apply_policy(&plan);
        }
        assert!(engine.take_calls().is_empty());
        assert_eq!(
            lifecycle_of(&d, TabId(1)),
            Lifecycle::Background { reduced: false }
        );

        // Once the audio stops, the same idle time puts it to sleep.
        d.handle(EngineEvent::AudioChanged {
            tab: TabId(1),
            playing: false,
        });
        let plan = policy::plan(
            &prefs,
            &timings,
            MemoryPressure::Normal,
            &d.resource_info(later),
        );
        d.apply_policy(&plan);
        assert_eq!(lifecycle_of(&d, TabId(1)), Lifecycle::Sleeping);
    }

    #[test]
    fn mute_applies_now_and_to_a_view_created_later() {
        let (mut d, engine) = with_background_tab();
        d.execute(Command::ToggleMute(TabId(1)));
        assert_eq!(engine.take_calls(), vec![Call::SetMuted(TabId(1), true)]);
        d.execute(Command::ToggleMute(TabId(1)));
        assert_eq!(engine.take_calls(), vec![Call::SetMuted(TabId(1), false)]);

        // Muted while discarded: the new view starts muted.
        d.apply_policy(&[(TabId(1), TabAction::Discard)]);
        d.execute(Command::ToggleMute(TabId(1)));
        d.execute(Command::ActivateTab(TabId(1)));
        engine.take_calls();
        d.handle(EngineEvent::ViewReady(TabId(1)));
        assert!(
            engine
                .take_calls()
                .contains(&Call::SetMuted(TabId(1), true))
        );
    }

    #[test]
    fn engine_loss_keeps_discarded_tabs_discarded() {
        let (mut d, _engine) = with_background_tab();
        d.execute(Command::NewTab);
        d.apply_policy(&[(TabId(1), TabAction::Discard)]);
        d.handle(EngineEvent::BrowserProcessExited);
        assert_eq!(lifecycle_of(&d, TabId(1)), Lifecycle::Discarded);
        assert_eq!(lifecycle_of(&d, TabId(2)), Lifecycle::NotCreated);
    }

    fn restoring(session: Session, open_url: Option<&str>) -> (Dispatcher, FakeEngine) {
        let engine = FakeEngine::ready();
        let restart = engine.clone();
        let mut d = Dispatcher::new(
            Box::new(engine.clone()),
            Box::new(move || Ok(Box::new(restart.clone()) as Box<dyn Engine>)),
            SearchEngine::GOOGLE,
            session,
            open_url.map(str::to_owned),
            Instant::now(),
        );
        d.set_view_bounds(BOUNDS);
        d.handle(EngineEvent::Ready);
        (d, engine)
    }

    fn saved(n: usize, active: usize) -> Session {
        Session {
            active,
            tabs: (0..n)
                .map(|i| SessionTab {
                    url: format!("https://{i}.test/"),
                    title: format!("Tab {i}"),
                    pinned: false,
                    muted: i == 1,
                })
                .collect(),
        }
    }

    #[test]
    fn restoring_30_tabs_loads_only_the_active_one() {
        let (d, engine) = restoring(saved(30, 12), None);
        assert_eq!(d.tabs().len(), 30);
        let active = active(&d);
        assert_eq!(d.tabs().index_of(active), Some(12));
        // One view, for the active tab; the other 29 are records until activated.
        assert_eq!(engine.take_calls(), vec![Call::CreateView(active)]);
        let tab = d.tabs().get(TabId(5)).unwrap();
        assert_eq!(tab.lifecycle, Lifecycle::NotCreated);
        assert_eq!(tab.display_title(), "Tab 4");
    }

    #[test]
    fn restored_tabs_load_their_url_on_first_activation() {
        let (mut d, engine) = restoring(saved(3, 0), None);
        d.handle(EngineEvent::ViewReady(TabId(1)));
        engine.take_calls();
        d.execute(Command::ActivateTab(TabId(3)));
        assert!(engine.take_calls().contains(&Call::CreateView(TabId(3))));
        d.handle(EngineEvent::ViewReady(TabId(3)));
        assert!(
            engine
                .take_calls()
                .contains(&Call::Navigate(TabId(3), "https://2.test/".into()))
        );
    }

    #[test]
    fn a_command_line_url_opens_after_the_restored_tabs() {
        let (d, _engine) = restoring(saved(2, 0), Some("https://cli.test/"));
        assert_eq!(d.tabs().len(), 3);
        let tab = d.tabs().active().unwrap();
        assert_eq!(tab.url, "https://cli.test/");
        assert_eq!(d.tabs().index_of(tab.id), Some(2));
    }

    #[test]
    fn no_session_opens_the_new_tab_page() {
        let (d, _engine) = restoring(Session::default(), None);
        assert_eq!(d.tabs().len(), 1);
        assert!(d.tabs().active().unwrap().is_new_tab_page());
        // An out-of-range active index falls back to the last tab.
        let (d, _engine) = restoring(saved(2, 9), None);
        assert_eq!(d.tabs().index_of(active(&d)), Some(1));
    }

    #[test]
    fn the_session_snapshot_round_trips() {
        let original = saved(4, 2);
        let (d, _engine) = restoring(original.clone(), None);
        assert_eq!(d.session(), original);
    }

    #[test]
    fn pinned_tabs_are_saved_restored_and_kept_by_close_others() {
        let mut session = saved(3, 0);
        session.tabs[2].pinned = true;
        let (mut d, _engine) = restoring(session, None);
        // The pinned tab moved to the front.
        assert_eq!(
            d.tabs().iter().next().map(|t| t.url.as_str()),
            Some("https://2.test/")
        );
        assert!(d.session().tabs[0].pinned);
        d.execute(Command::CloseOtherTabs(TabId(1)));
        assert_eq!(d.tabs().len(), 2);
        assert!(d.resource_info(Instant::now()).iter().any(|t| t.is_pinned));
    }

    #[test]
    fn reopen_duplicate_and_bulk_close() {
        let (mut d, _engine) = running();
        d.execute(Command::NewTab);
        d.execute(Command::NewTab);
        d.execute(Command::CloseTab(TabId(2)));
        d.execute(Command::ReopenClosedTab);
        let reopened = active(&d);
        assert_eq!(d.tabs().index_of(reopened), Some(1));
        assert_eq!(d.tabs().get(reopened).unwrap().url, NEW_TAB_URL);

        d.execute(Command::DuplicateTab(TabId(1)));
        let copy = active(&d);
        assert_eq!(d.tabs().index_of(copy), Some(1));
        assert_eq!(d.tabs().get(copy).unwrap().url, "https://start.test/");

        // [1, copy, reopened, 3]: close to the right of the copy, then all others.
        d.execute(Command::CloseTabsToTheRight(copy));
        assert_eq!(d.tabs().len(), 2);
        d.execute(Command::CloseOtherTabs(TabId(1)));
        assert_eq!(d.tabs().len(), 1);
        assert_eq!(active(&d), TabId(1));
    }

    // ---- History ---------------------------------------------------------------------------

    fn history_writes(d: &mut Dispatcher) -> Vec<HistoryWrite> {
        d.take_effects()
            .into_iter()
            .filter_map(|e| match e {
                Effect::Service(Job::History(write)) => Some(write),
                _ => None,
            })
            .collect()
    }

    fn visit(url: &str, title: &str, typed: bool) -> HistoryWrite {
        HistoryWrite::Visit {
            url: url.into(),
            title: title.into(),
            typed,
        }
    }

    fn start(d: &mut Dispatcher, tab: u64, navigation: u64, url: &str) {
        d.handle(EngineEvent::NavigationStarting {
            tab: TabId(tab),
            navigation,
            url: url.into(),
        });
    }

    fn finish(d: &mut Dispatcher, tab: u64, navigation: u64, outcome: LoadOutcome) {
        d.handle(EngineEvent::NavigationCompleted {
            tab: TabId(tab),
            navigation,
            outcome,
        });
    }

    fn load_page(d: &mut Dispatcher, tab: u64, navigation: u64, url: &str) {
        start(d, tab, navigation, url);
        finish(d, tab, navigation, LoadOutcome::Success);
    }

    fn title(d: &mut Dispatcher, tab: u64, title: &str) {
        d.handle(EngineEvent::TitleChanged {
            tab: TabId(tab),
            title: title.into(),
        });
    }

    fn source(d: &mut Dispatcher, tab: u64, url: &str) {
        d.handle(EngineEvent::SourceChanged {
            tab: TabId(tab),
            url: url.into(),
        });
    }

    #[test]
    fn typed_and_link_visits_are_recorded_but_not_drift_pages() {
        let (mut d, _engine) = running();
        load_page(&mut d, 1, 1, NEW_TAB_URL);
        assert_eq!(history_writes(&mut d), vec![]);

        d.execute(Command::Navigate("https://example.com/".into()));
        start(&mut d, 1, 2, "https://example.com/");
        title(&mut d, 1, "Example");
        finish(&mut d, 1, 2, LoadOutcome::Success);
        assert_eq!(
            history_writes(&mut d),
            vec![visit("https://example.com/", "Example", true)]
        );

        // A link (the page starts the navigation), through a redirect with the same id.
        start(&mut d, 1, 3, "https://example.com/go");
        start(&mut d, 1, 3, "https://example.org/landed");
        finish(&mut d, 1, 3, LoadOutcome::Success);
        assert_eq!(
            history_writes(&mut d),
            vec![visit("https://example.org/landed", "Example", false)]
        );
    }

    #[test]
    fn reloads_are_not_visits_but_retrying_a_failed_typed_load_is() {
        let (mut d, _engine) = running();
        d.execute(Command::Navigate("https://example.com/".into()));
        load_page(&mut d, 1, 1, "https://example.com/");
        history_writes(&mut d);

        d.execute(Command::Reload {
            bypass_cache: false,
        });
        load_page(&mut d, 1, 2, "https://example.com/");
        assert_eq!(history_writes(&mut d), vec![]);

        d.execute(Command::Navigate("https://offline.test/".into()));
        start(&mut d, 1, 3, "https://offline.test/");
        finish(&mut d, 1, 3, LoadOutcome::Failed(NavError::Offline));
        start(&mut d, 1, 4, "about:blank"); // Drift's error page
        assert_eq!(history_writes(&mut d), vec![]);
        d.execute(Command::Reload {
            bypass_cache: false,
        });
        load_page(&mut d, 1, 5, "https://offline.test/");
        assert_eq!(
            history_writes(&mut d),
            vec![visit("https://offline.test/", "", true)]
        );
    }

    #[test]
    fn restored_tabs_reloading_are_not_visits_but_a_url_to_open_is() {
        let (mut d, _engine) = restoring(saved(2, 0), Some("https://cli.test/"));
        let opened = active(&d);
        d.handle(EngineEvent::ViewReady(opened));
        load_page(&mut d, opened.0, 1, "https://cli.test/");
        assert_eq!(
            history_writes(&mut d),
            vec![visit("https://cli.test/", "", false)]
        );

        d.execute(Command::ActivateTab(TabId(1)));
        d.handle(EngineEvent::ViewReady(TabId(1)));
        load_page(&mut d, 1, 2, "https://0.test/");
        assert_eq!(history_writes(&mut d), vec![]);
        // Following a link from the restored page is a visit again.
        load_page(&mut d, 1, 3, "https://0.test/next");
        assert_eq!(
            history_writes(&mut d),
            vec![visit("https://0.test/next", "Tab 0", false)]
        );
    }

    #[test]
    fn in_page_address_changes_are_visits_unless_only_the_fragment_changed() {
        let (mut d, _engine) = running();
        load_page(&mut d, 1, 1, "https://video.test/");
        history_writes(&mut d);

        source(&mut d, 1, "https://video.test/watch?v=1");
        assert_eq!(
            history_writes(&mut d),
            vec![visit("https://video.test/watch?v=1", "", false)]
        );
        source(&mut d, 1, "https://video.test/watch?v=1#t=30");
        assert_eq!(history_writes(&mut d), vec![]);
    }

    #[test]
    fn titles_update_the_visit_a_few_times_and_not_during_a_load() {
        let (mut d, _engine) = running();
        load_page(&mut d, 1, 1, "https://chat.test/");
        history_writes(&mut d);

        for n in 0..8 {
            title(&mut d, 1, &format!("({n}) Chat"));
        }
        let titles = history_writes(&mut d);
        assert_eq!(titles.len(), usize::from(TITLE_UPDATES_PER_VISIT));
        assert_eq!(
            titles[0],
            HistoryWrite::Title {
                url: "https://chat.test/".into(),
                title: "(0) Chat".into()
            }
        );

        // While the next page loads, its title must not be written to the previous URL.
        start(&mut d, 1, 2, "https://other.test/");
        title(&mut d, 1, "Other");
        assert_eq!(history_writes(&mut d), vec![]);
    }

    // ---- Bookmarks -------------------------------------------------------------------------

    fn snapshot(urls: &[&str]) -> Snapshot {
        Snapshot {
            urls: urls.iter().map(|u| (*u).to_owned()).collect(),
            ..Snapshot::default()
        }
    }

    #[test]
    fn no_star_until_bookmarks_arrive_or_on_drift_pages() {
        let (mut d, _engine) = running();
        load_page(&mut d, 1, 1, "https://a.test/");
        d.take_effects();
        assert_eq!(d.active_bookmarked(), None);
        d.execute(Command::ToggleBookmark);
        assert_eq!(jobs(&mut d), vec![]);

        d.set_bookmarks(snapshot(&[]));
        assert_eq!(d.active_bookmarked(), Some(false));
        d.execute(Command::OpenHistory);
        assert_eq!(d.active_bookmarked(), None, "Drift's own page");
    }

    #[test]
    fn star_adds_to_the_bar_and_removes_when_bookmarked() {
        let (mut d, _engine) = running();
        load_page(&mut d, 1, 1, "https://me:pw@a.test/x");
        title(&mut d, 1, "A");
        d.set_bookmarks(snapshot(&[]));
        d.take_effects();
        d.execute(Command::ToggleBookmark);
        assert_eq!(
            jobs(&mut d),
            vec![Job::Bookmarks(BookmarkWrite::Add {
                parent: bookmarks::BAR,
                title: "A".into(),
                url: "https://a.test/x".into(),
            })]
        );
        d.set_bookmarks(snapshot(&["https://a.test/x"]));
        assert_eq!(d.active_bookmarked(), Some(true));
        d.execute(Command::ToggleBookmark);
        assert_eq!(
            jobs(&mut d),
            vec![Job::Bookmarks(BookmarkWrite::RemoveUrl {
                url: "https://a.test/x".into(),
            })]
        );
    }

    // ---- History page ----------------------------------------------------------------------

    fn jobs(d: &mut Dispatcher) -> Vec<Job> {
        d.take_effects()
            .into_iter()
            .filter_map(|e| match e {
                Effect::Service(job) => Some(job),
                _ => None,
            })
            .collect()
    }

    fn message(d: &mut Dispatcher, tab: u64, source: &str, json: &str) {
        d.handle(EngineEvent::PageMessage {
            tab: TabId(tab),
            source: source.into(),
            json: json.into(),
        });
    }

    const QUERY: &str = r#"{"type":"query","id":1,"text":"","after":null}"#;

    #[test]
    fn ctrl_h_opens_history_once_and_then_switches_to_it() {
        let (mut d, _engine) = running();
        d.execute(Command::OpenHistory);
        let history = active(&d);
        assert_ne!(history, TabId(1));
        assert_eq!(
            d.tabs().get(history).unwrap().display_url(),
            "drift://history"
        );
        d.execute(Command::ActivateTab(TabId(1)));
        d.execute(Command::OpenHistory);
        assert_eq!(active(&d), history);
        assert_eq!(d.tabs().len(), 2);
    }

    #[test]
    fn only_the_history_page_still_shown_in_its_tab_may_send_requests() {
        let (mut d, _engine) = running();
        load_page(&mut d, 1, 1, HISTORY_URL);
        d.take_effects();
        message(&mut d, 1, HISTORY_URL, QUERY);
        assert!(matches!(
            jobs(&mut d).as_slice(),
            [Job::HistoryQuery {
                to: ReplyTo {
                    tab: TabId(1),
                    request: 1
                },
                ..
            }]
        ));
        message(
            &mut d,
            1,
            HISTORY_URL,
            r#"{"type":"delete","id":2,"visits":[5,6]}"#,
        );
        assert!(matches!(
            jobs(&mut d).as_slice(),
            [Job::HistoryDelete { visits, .. }] if visits == &[5, 6]
        ));

        // Another internal page, or a tab that has moved on, gets nothing.
        message(&mut d, 1, PERFORMANCE_URL, QUERY);
        assert_eq!(jobs(&mut d), vec![]);
        load_page(&mut d, 1, 2, "https://example.com/");
        d.take_effects();
        message(&mut d, 1, HISTORY_URL, QUERY);
        assert_eq!(jobs(&mut d), vec![]);
    }

    #[test]
    fn the_history_page_can_open_files_but_nothing_else() {
        let (mut d, engine) = running();
        load_page(&mut d, 1, 1, HISTORY_URL);
        engine.take_calls();
        for url in [
            "javascript:alert(1)",
            "drift://performance",
            PERFORMANCE_URL,
        ] {
            let json = format!(r#"{{"type":"open","url":"{url}","newTab":false}}"#);
            message(&mut d, 1, HISTORY_URL, &json);
        }
        assert_eq!(engine.take_calls(), vec![]);

        message(
            &mut d,
            1,
            HISTORY_URL,
            r#"{"type":"open","url":"file:///C:/notes.html","newTab":true}"#,
        );
        assert_eq!(d.tabs().len(), 2, "a background tab");
        assert_eq!(active(&d), TabId(1));
        message(
            &mut d,
            1,
            HISTORY_URL,
            r#"{"type":"open","url":"file:///C:/notes.html","newTab":false}"#,
        );
        assert_eq!(
            engine.take_calls(),
            vec![Call::Navigate(TabId(1), "file:///C:/notes.html".into())]
        );
    }

    #[test]
    fn small_site_icons_are_stored_once() {
        let (mut d, _engine) = running();
        load_page(&mut d, 1, 1, "https://www.example.com/a");
        d.take_effects();
        let icon = |d: &mut Dispatcher, png: Vec<u8>| {
            d.handle(EngineEvent::FaviconChanged { tab: TabId(1), png })
        };
        icon(&mut d, vec![1, 2, 3]);
        assert_eq!(
            jobs(&mut d),
            vec![Job::History(HistoryWrite::Icon {
                host: "www.example.com".into(),
                png: vec![1, 2, 3],
            })]
        );
        icon(&mut d, vec![1, 2, 3]);
        icon(&mut d, vec![0; MAX_STORED_ICON + 1]);
        assert_eq!(jobs(&mut d), vec![], "unchanged or too big");

        load_page(&mut d, 1, 2, NEW_TAB_URL);
        d.take_effects();
        icon(&mut d, vec![4]);
        assert_eq!(jobs(&mut d), vec![], "Drift's own pages");
    }
}
