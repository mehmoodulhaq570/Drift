//! Application wiring: owns the window, the engine and the tab, and turns input and engine
//! events into state changes and engine calls.

pub mod logging;
mod message_loop;

use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use tracing::{debug, error, info, warn};
use windows::Win32::{
    Foundation::HWND,
    UI::{
        Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN},
        WindowsAndMessaging::{MSG, WM_KEYDOWN, WM_SYSKEYDOWN},
    },
};

pub use message_loop::run;

use crate::{
    browser::{
        commands::Command,
        navigation::{self, SearchEngine},
        shortcuts,
    },
    engine::{
        Engine, EngineError, EngineEvent, EventSink,
        webview2::{self, WebView2Engine},
    },
    models::{LoadOutcome, Rect, TabId},
    performance::{
        memory_monitor::MemoryMonitor, policy::TabResourceInfo, resource_manager::ResourceManager,
    },
    platform::{self, paths::DriftPaths},
    storage::settings,
    ui::{
        address_bar::AddressBar,
        error_page::{self, ErrorPage},
        layout,
    },
};

pub const HOME_URL: &str = "https://www.google.com";

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error(
        "Drift needs the Microsoft Edge WebView2 Runtime, which isn't installed.\n\n\
         Install it from https://go.microsoft.com/fwlink/p/?LinkId=2124703 and start Drift again."
    )]
    RuntimeMissing,
    #[error("Drift couldn't start its web engine: {0}")]
    Engine(#[from] EngineError),
    #[error("Drift couldn't create its window: {0}")]
    Platform(#[from] windows::core::Error),
}

/// The single tab of MVP 0.1. Multiple tabs arrive with `tabs/` in MVP 0.2–0.3.
struct Tab {
    id: TabId,
    view_ready: bool,
    /// Last requested or committed URL; shown in the address bar and used to retry.
    url: String,
    /// URL to load once the view exists.
    pending: Option<String>,
    loading: bool,
    /// Set while a Drift error page is shown instead of `url`.
    showing_error: bool,
    /// The next navigation is our own error page, not a user navigation.
    expect_error_page: bool,
}

pub struct App {
    hwnd: HWND,
    paths: DriftPaths,
    sink: EventSink,
    engine: Box<dyn Engine>,
    address_bar: AddressBar,
    tab: Tab,
    search: SearchEngine,
    resources: ResourceManager,
    memory: MemoryMonitor,
    started: Instant,
    first_load_logged: bool,
}

fn start_engine(
    hwnd: HWND,
    paths: &DriftPaths,
    sink: &EventSink,
) -> Result<Box<dyn Engine>, EngineError> {
    let engine = WebView2Engine::start(
        hwnd,
        &paths.user_data,
        sink.clone(),
        Rc::new(shortcuts::disposition),
    )?;
    Ok(Box::new(engine))
}

impl App {
    pub fn new(
        hwnd: HWND,
        paths: DriftPaths,
        started: Instant,
        initial_url: String,
    ) -> Result<Self, AppError> {
        let version = webview2::runtime_version().ok_or(AppError::RuntimeMissing)?;
        info!(%version, "WebView2 Runtime found");
        let prefs = settings::load_or_create(&paths.settings).resource_preferences;
        info!(mode = ?prefs.mode, ?prefs, "resource preferences loaded");
        let sink = EventSink::new(move || {
            platform::window::post(hwnd, message_loop::WM_APP_ENGINE_EVENTS);
        });
        let engine = start_engine(hwnd, &paths, &sink)?;
        let address_bar = AddressBar::create(hwnd, platform::window::dpi(hwnd))?;
        address_bar.set_text(&initial_url);
        Ok(Self {
            hwnd,
            paths,
            sink,
            engine,
            address_bar,
            tab: Tab {
                id: TabId(1),
                view_ready: false,
                url: initial_url.clone(),
                pending: Some(initial_url),
                loading: false,
                showing_error: false,
                expect_error_page: false,
            },
            search: SearchEngine::GOOGLE,
            resources: ResourceManager::new(prefs),
            memory: MemoryMonitor::new(),
            started,
            first_load_logged: false,
        })
    }

    /// One resource-management tick: sample memory, update pressure, plan tab actions.
    pub fn on_resource_tick(&mut self) {
        let memory = match self.memory.read() {
            Ok(memory) => memory,
            Err(e) => {
                warn!(error = %e, "memory sample failed");
                return;
            }
        };
        let tabs = [self.tab_resource_info()];
        let tick = self.resources.tick(&memory, &tabs);
        if let Some(pressure) = tick.pressure_changed {
            info!(
                ?pressure,
                mode = ?self.resources.preferences().mode,
                load_percent = memory.load_percent,
                commit_percent = memory.commit_percent(),
                available_mb = memory.available_physical >> 20,
                low_memory_signal = memory.low_memory_signal,
                "memory pressure changed"
            );
        } else {
            debug!(
                pressure = ?self.resources.pressure(),
                load_percent = memory.load_percent,
                commit_percent = memory.commit_percent(),
                "memory sample"
            );
        }
        // Actions are only planned for now: executing them (hide → TrySuspend, close controller)
        // needs multiple tabs, which arrive with the tab manager (MVP 0.2–0.3).
        for (tab, action) in tick.actions {
            info!(?tab, ?action, "resource policy decision");
        }
    }

    /// Stage 4 input for the policy. With a single tab it is always the active one.
    fn tab_resource_info(&self) -> TabResourceInfo {
        TabResourceInfo {
            id: self.tab.id,
            is_active: true,
            is_pinned: false,
            is_audible: false,
            is_capturing: false,
            is_loading: self.tab.loading,
            has_unsaved_input: false,
            can_restore: !self.tab.url.is_empty(),
            inactive_for: Duration::ZERO,
        }
    }

    fn content_rect(&self) -> Rect {
        let (w, h) = platform::window::client_size(self.hwnd);
        layout::compute(w, h, platform::window::dpi(self.hwnd)).content
    }

    pub fn layout(&mut self) {
        let (w, h) = platform::window::client_size(self.hwnd);
        let l = layout::compute(w, h, platform::window::dpi(self.hwnd));
        self.address_bar.set_bounds(l.address_bar);
        if self.tab.view_ready {
            self.warn_on_err("resize view", |e, tab| e.set_bounds(tab, l.content));
        }
    }

    pub fn on_dpi_changed(&mut self) {
        self.address_bar.set_dpi(platform::window::dpi(self.hwnd));
        self.layout();
    }

    pub fn on_moved(&mut self) {
        self.engine.parent_window_moved();
    }

    /// Gives keyboard focus back to the page when the window is re-activated.
    pub fn restore_focus(&mut self) {
        if self.tab.view_ready && !self.address_bar.has_focus() {
            self.warn_on_err("focus view", |e, tab| e.focus(tab));
        }
    }

    pub fn shutdown(&mut self) {
        info!("shutting down");
        self.engine.close_all();
    }

    /// Handles keys before normal dispatch. Returns true if the message was consumed.
    pub fn pre_translate(&mut self, msg: &MSG) -> bool {
        if msg.message != WM_KEYDOWN && msg.message != WM_SYSKEYDOWN {
            return false;
        }
        let key = msg.wParam.0 as u32;
        let in_address_bar = msg.hwnd == self.address_bar.hwnd();
        if in_address_bar && key == u32::from(VK_RETURN.0) {
            let text = self.address_bar.text();
            self.execute(Command::Navigate(text));
            return true;
        }
        if in_address_bar && key == u32::from(VK_ESCAPE.0) {
            self.address_bar.set_text(&self.tab.url);
            self.warn_on_err("focus view", |e, tab| e.focus(tab));
            return true;
        }
        if !in_address_bar && msg.hwnd != self.hwnd {
            return false;
        }
        match shortcuts::command_for(platform::keyboard::chord(key)) {
            Some(command) => {
                self.execute(command);
                true
            }
            None => false,
        }
    }

    pub fn drain_engine_events(&mut self) {
        for event in self.sink.drain() {
            self.handle_engine_event(event);
        }
    }

    fn handle_engine_event(&mut self, event: EngineEvent) {
        debug!(?event, "engine event");
        let current = self.tab.id;
        match event {
            EngineEvent::Ready => {
                let bounds = self.content_rect();
                if let Err(e) = self.engine.create_view(current, bounds) {
                    self.fatal(&format!("Drift couldn't open a tab: {e}"));
                }
            }
            EngineEvent::StartFailed(message) => {
                self.fatal(&format!("Drift couldn't start its web engine: {message}"));
            }
            EngineEvent::ViewReady(tab) if tab == current => {
                self.tab.view_ready = true;
                info!(ms = self.started.elapsed().as_millis(), "first view ready");
                self.layout();
                if let Some(url) = self.tab.pending.take() {
                    self.load(url);
                }
            }
            EngineEvent::ViewFailed { tab, message } if tab == current => {
                self.fatal(&format!("Drift couldn't open a tab: {message}"));
            }
            EngineEvent::NavigationStarting { tab, url } if tab == current => {
                if std::mem::take(&mut self.tab.expect_error_page) {
                    return;
                }
                self.tab.showing_error = false;
                self.tab.loading = true;
                self.tab.url = url;
                self.sync_address_bar();
            }
            EngineEvent::NavigationCompleted { tab, outcome } if tab == current => {
                self.tab.loading = false;
                match outcome {
                    LoadOutcome::Success => self.log_first_load(),
                    LoadOutcome::Cancelled => {}
                    LoadOutcome::Failed(error) => {
                        if !self.tab.showing_error {
                            info!(url = %self.tab.url, ?error, "navigation failed");
                            self.show_error(ErrorPage::Network(error));
                        }
                    }
                }
            }
            EngineEvent::SourceChanged { tab, url } if tab == current => {
                // Our error page reports about:blank; keep showing the URL that failed.
                if !self.tab.showing_error {
                    self.tab.url = url;
                    self.sync_address_bar();
                }
            }
            EngineEvent::TitleChanged { tab, title } if tab == current => {
                let title = if title.trim().is_empty() {
                    "Drift".to_owned()
                } else {
                    format!("{title} — Drift")
                };
                platform::window::set_title(self.hwnd, &title);
            }
            EngineEvent::RendererFailed { tab, unresponsive } if tab == current => {
                warn!(unresponsive, url = %self.tab.url, "renderer failed");
                self.tab.loading = false;
                self.show_error(if unresponsive {
                    ErrorPage::Unresponsive
                } else {
                    ErrorPage::Crashed
                });
            }
            EngineEvent::BrowserProcessExited => self.restart_engine(),
            EngineEvent::KeyPressed { tab, chord } if tab == current => {
                if let Some(command) = shortcuts::command_for(chord) {
                    self.execute(command);
                }
            }
            stale => debug!(?stale, "ignoring event for another tab"),
        }
    }

    fn execute(&mut self, command: Command) {
        debug!(?command, "execute");
        match command {
            Command::Navigate(input) => match navigation::resolve(&input, &self.search) {
                Ok(resolved) => self.load(resolved.into_url()),
                Err(reason) => {
                    // Leave the text selected so the user can correct it.
                    debug!(?reason, "address bar input rejected");
                    self.address_bar.focus_and_select_all();
                }
            },
            Command::Back => self.warn_on_err("go back", |e, tab| e.go_back(tab)),
            Command::Forward => self.warn_on_err("go forward", |e, tab| e.go_forward(tab)),
            Command::Reload { bypass_cache } => {
                if self.tab.showing_error {
                    // Reloading would reload the error page itself; retry the real URL.
                    let url = self.tab.url.clone();
                    self.load(url);
                } else {
                    self.warn_on_err("reload", |e, tab| e.reload(tab, bypass_cache));
                }
            }
            Command::Stop => {
                if self.tab.loading {
                    self.warn_on_err("stop", |e, tab| e.stop(tab));
                }
            }
            Command::FocusAddressBar => self.address_bar.focus_and_select_all(),
        }
    }

    fn load(&mut self, url: String) {
        self.tab.url = url.clone();
        self.address_bar.set_text(&url);
        if !self.tab.view_ready {
            self.tab.pending = Some(url);
            return;
        }
        self.warn_on_err("navigate", |e, tab| e.navigate(tab, &url));
        self.warn_on_err("focus view", |e, tab| e.focus(tab));
    }

    fn show_error(&mut self, page: ErrorPage) {
        let html = error_page::render(page, &self.tab.url);
        self.tab.showing_error = true;
        self.tab.expect_error_page = true;
        self.warn_on_err("show error page", |e, tab| e.show_html(tab, &html));
    }

    fn sync_address_bar(&self) {
        // Never overwrite what the user is typing.
        if !self.address_bar.has_focus() {
            self.address_bar.set_text(&self.tab.url);
        }
    }

    fn restart_engine(&mut self) {
        warn!("WebView2 browser process exited; restarting the engine");
        self.engine.close_all();
        match start_engine(self.hwnd, &self.paths, &self.sink) {
            Ok(engine) => {
                self.engine = engine;
                self.tab.view_ready = false;
                self.tab.showing_error = false;
                self.tab.pending = Some(self.tab.url.clone());
            }
            Err(e) => self.fatal(&format!(
                "Drift's web engine stopped and couldn't restart: {e}"
            )),
        }
    }

    fn log_first_load(&mut self) {
        if !self.first_load_logged {
            self.first_load_logged = true;
            info!(
                ms = self.started.elapsed().as_millis(),
                url = %self.tab.url,
                "first page loaded"
            );
        }
    }

    fn fatal(&mut self, message: &str) {
        error!(message, "fatal error");
        platform::window::error_dialog(Some(self.hwnd), message);
        platform::window::destroy(self.hwnd);
    }

    /// Runs an engine call for the current tab, logging (not propagating) failures:
    /// a failed back/forward/reload must never take the browser down.
    fn warn_on_err(
        &mut self,
        what: &str,
        call: impl FnOnce(&mut dyn Engine, TabId) -> Result<(), EngineError>,
    ) {
        if let Err(e) = call(self.engine.as_mut(), self.tab.id) {
            warn!(error = %e, "{what} failed");
        }
    }
}
