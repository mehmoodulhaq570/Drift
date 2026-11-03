//! The command/event dispatcher (ARCHITECTURE.md §6): owns the tabs and the engine, turns
//! [`Command`]s and [`EngineEvent`]s into tab state changes and engine calls, and reports what the
//! window must do as [`Effect`]s. No Windows calls here, so it is tested with a fake engine.

use std::time::{Duration, Instant};

use tracing::{debug, error, info, warn};

use super::{
    commands::Command,
    error_page::{self, ErrorPage},
    navigation::{self, SearchEngine},
    shortcuts,
};
use crate::{
    engine::{Engine, EngineError, EngineEvent, NewWindowRequest},
    models::{LoadOutcome, Rect, TabId},
    performance::policy::TabResourceInfo,
    tabs::manager::{NEW_TAB_URL, TabManager, ViewState},
};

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
}

impl Dispatcher {
    /// Starts with one active tab loading `initial_url` once the engine has a view for it.
    pub fn new(
        engine: Box<dyn Engine>,
        restart_engine: EngineFactory,
        search: SearchEngine,
        initial_url: String,
        started: Instant,
    ) -> Self {
        let mut tabs = TabManager::new();
        let first = tabs.open(initial_url);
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

    /// Stage-4 input for the resource policy (ADR 0005).
    pub fn resource_info(&self, now: Instant) -> Vec<TabResourceInfo> {
        let active = self.tabs.active_id();
        self.tabs
            .iter()
            .map(|tab| TabResourceInfo {
                id: tab.id,
                is_active: active == Some(tab.id),
                is_pinned: false,
                is_audible: false,
                is_capturing: false,
                is_loading: tab.loading,
                has_unsaved_input: false,
                can_restore: !tab.url.is_empty(),
                inactive_for: tab
                    .last_active
                    .map(|t| now.saturating_duration_since(t))
                    .unwrap_or(Duration::ZERO),
            })
            .collect()
    }

    fn ready_active(&self) -> Option<TabId> {
        self.tabs
            .active()
            .filter(|t| t.view == ViewState::Ready)
            .map(|t| t.id)
    }

    // ---- Commands ------------------------------------------------------------------------

    pub fn execute(&mut self, command: Command) {
        debug!(?command, "execute");
        let active = self.tabs.active_id();
        match command {
            Command::Navigate(input) => match navigation::resolve(&input, &self.search) {
                Ok(resolved) => {
                    if let Some(tab) = active {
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
                if tab.showing_error {
                    // Reloading would reload the error page itself; retry the real URL.
                    let (id, url) = (tab.id, tab.url.clone());
                    self.load(id, url);
                } else {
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
            Command::CloseTab(id) => self.close_tab(id),
            Command::CloseActiveTab => {
                if let Some(id) = active {
                    self.close_tab(id);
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
        match self.engine.adopt_new_window(request, id, self.view_bounds) {
            Ok(()) => {
                if let Some(tab) = self.tabs.get_mut(id) {
                    tab.view = ViewState::Creating;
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
        if let Some(previous) = self.tabs.activate(id, Instant::now())
            && self
                .tabs
                .get(previous)
                .is_some_and(|t| t.view == ViewState::Ready)
        {
            self.warn_on_err(previous, "hide view", |e, tab| e.set_visible(tab, false));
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
        let (id, view, bounds) = (tab.id, tab.view, self.view_bounds);
        match view {
            ViewState::Ready => {
                self.warn_on_err(id, "resize view", |e, tab| e.set_bounds(tab, bounds));
                self.warn_on_err(id, "show view", |e, tab| e.set_visible(tab, true));
                self.effects.push(Effect::FocusPage { force: false });
            }
            ViewState::NotCreated => match self.engine.create_view(id, bounds) {
                Ok(()) => {
                    if let Some(tab) = self.tabs.get_mut(id) {
                        tab.view = ViewState::Creating;
                    }
                }
                // Retried when the engine reports Ready.
                Err(EngineError::NotReady) => {}
                Err(e) => warn!(error = %e, tab = ?id, "create view failed"),
            },
            ViewState::Creating => {}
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
        if tab.view != ViewState::Ready {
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
        debug!(?event, "engine event");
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
                t.navigation = Some(navigation);
                t.showing_error = false;
                t.loading = true;
                t.load_started = Some(Instant::now());
                t.load_finished = None;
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
                let showing_error = t.showing_error;
                self.on_tab_changed(tab);
                match outcome {
                    LoadOutcome::Success => self.log_first_load(tab),
                    LoadOutcome::Cancelled => {}
                    LoadOutcome::Failed(error) => {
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
                }
            }
            EngineEvent::TitleChanged { tab, title } => {
                if let Some(t) = self.tabs.get_mut(tab) {
                    t.title = title;
                    self.on_tab_changed(tab);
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
        let Some(tab) = self.tabs.get_mut(id) else {
            // The tab was closed while its view was being created.
            debug!(tab = ?id, "view ready for a closed tab; destroying it");
            self.engine.destroy_view(id);
            return;
        };
        tab.view = ViewState::Ready;
        let pending = tab.pending.take();
        if !self.first_view_logged {
            self.first_view_logged = true;
            info!(ms = self.started.elapsed().as_millis(), "first view ready");
        }
        info!(tab = ?id, views = self.live_views(), "view ready");
        if self.tabs.active_id() == Some(id) {
            self.show_active();
        }
        if let Some(url) = pending {
            self.load(id, url);
        }
    }

    fn on_view_failed(&mut self, id: TabId, message: &str) {
        let Some(tab) = self.tabs.get_mut(id) else {
            return;
        };
        tab.view = ViewState::NotCreated;
        // A popup that couldn't be adopted loads its URL in a normal view instead.
        if tab.pending.is_none() {
            tab.pending = Some(tab.url.clone());
        }
        if self.live_views() == 0 {
            // Nothing works without views; the engine itself is broken.
            self.fatal(format!("Drift couldn't open a tab: {message}"));
        } else {
            warn!(tab = ?id, message, "view creation failed");
        }
    }

    fn live_views(&self) -> usize {
        self.tabs
            .iter()
            .filter(|t| t.view == ViewState::Ready)
            .count()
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
                for tab in self.tabs.iter_mut() {
                    tab.view = ViewState::NotCreated;
                    tab.loading = false;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        engine::fake::{Call, FakeEngine},
        models::NavError,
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
            "https://start.test/".to_owned(),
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
}
