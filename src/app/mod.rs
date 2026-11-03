//! Application wiring: owns the window, the engine and the tabs, and turns input and engine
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
    Graphics::Gdi::{HBRUSH, HDC},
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
        Engine, EngineError, EngineEvent, EventSink, NewWindowRequest,
        webview2::{self, VirtualHost, WebView2Engine},
    },
    models::{LoadOutcome, Rect, TabId},
    performance::{
        memory_monitor::MemoryMonitor, policy::TabResourceInfo, resource_manager::ResourceManager,
    },
    platform::{
        self,
        paths::DriftPaths,
        window::{CaptionButton, FrameHit, MenuItem, Restore},
    },
    storage::settings,
    tabs::manager::{INTERNAL_HOST, NEW_TAB_URL, TabManager, ViewState},
    ui::{
        address_bar::AddressBar,
        chrome::{self, ChromeHit, ChromeInput, ChromeLayout},
        error_page::{self, ErrorPage},
        layout, new_tab_page,
        renderer::{ChromeRenderer, ChromeState, Progress, TabView, ToolbarState},
        theme,
    },
};

/// What Drift opens at startup without a command-line URL.
pub const HOME_URL: &str = NEW_TAB_URL;

/// Animation frame interval (tab spinner, progress bar); the timer only runs while animating.
const ANIMATION_FRAME_MS: u32 = 33;
const PROGRESS_SWEEP: Duration = Duration::from_millis(theme::motion::PROGRESS_SWEEP as u64);
const PROGRESS_FADE: Duration = Duration::from_millis(theme::motion::SLOW as u64);

/// The app menu (⋯). Ids map to commands in `App::on_menu_command`.
const MENU_NEW_TAB: u32 = 1;
const MENU_CLOSE_TAB: u32 = 2;
const MENU_FULLSCREEN: u32 = 3;
const MENU_EXIT: u32 = 4;
pub const APP_MENU: &[MenuItem] = &[
    Some((MENU_NEW_TAB, "New tab\tCtrl+T")),
    Some((MENU_CLOSE_TAB, "Close tab\tCtrl+W")),
    None,
    Some((MENU_FULLSCREEN, "Full screen\tF11")),
    None,
    Some((MENU_EXIT, "Exit")),
];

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

/// Window operations that send messages synchronously or run a modal loop. The app queues them
/// and the window procedure runs them once the app is no longer borrowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowAction {
    Caption(CaptionButton),
    /// Show the app menu with its top-right corner at this client point (physical pixels).
    Menu((i32, i32)),
    ToggleFullscreen,
}

pub struct App {
    hwnd: HWND,
    /// Child window hosting the web views: the floating page card.
    page_host: HWND,
    paths: DriftPaths,
    sink: EventSink,
    engine: Box<dyn Engine>,
    address_bar: AddressBar,
    /// The address field is showing and focused.
    editing: bool,
    tabs: TabManager,
    search: SearchEngine,
    resources: ResourceManager,
    memory: MemoryMonitor,
    chrome: ChromeRenderer,
    hover: Option<ChromeHit>,
    pressed: Option<ChromeHit>,
    /// First shown tab when the strip overflows (see `tab_strip::layout`).
    strip_scroll: usize,
    window_active: bool,
    dark: bool,
    mica: bool,
    animating: bool,
    /// Set while in full screen; restores the window on exit.
    fullscreen: Option<Restore>,
    /// Full screen was entered by the page (a video), not by F11.
    page_fullscreen: bool,
    window_actions: Vec<WindowAction>,
    started: Instant,
    first_view_logged: bool,
    first_load_logged: bool,
}

fn start_engine(
    page_host: HWND,
    paths: &DriftPaths,
    sink: &EventSink,
) -> Result<Box<dyn Engine>, EngineError> {
    let engine = WebView2Engine::start(
        page_host,
        &paths.user_data,
        sink.clone(),
        Rc::new(shortcuts::disposition),
        vec![VirtualHost {
            host: INTERNAL_HOST.to_owned(),
            folder: paths.pages.clone(),
        }],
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
        let search = SearchEngine::GOOGLE;
        if let Err(e) =
            new_tab_page::install(&paths.pages, &new_tab_page::render(search.template()))
        {
            warn!(error = %e, "couldn't write the new-tab page");
        }
        let dark = platform::window::system_uses_dark_mode();
        let mica = platform::window::apply_backdrop(hwnd, dark);
        info!(dark, mica, "window backdrop");
        let chrome = ChromeRenderer::new(hwnd)?;
        let page_host = platform::window::create_page_host(hwnd)?;
        let sink = EventSink::new(move || {
            platform::window::post(hwnd, message_loop::WM_APP_ENGINE_EVENTS);
        });
        let engine = start_engine(page_host, &paths, &sink)?;
        let address_bar =
            AddressBar::create(hwnd, platform::window::dpi(hwnd), theme::palette(dark))?;
        let mut tabs = TabManager::new();
        let first = tabs.open(initial_url);
        tabs.activate(first, Instant::now());
        let app = Self {
            hwnd,
            page_host,
            paths,
            sink,
            engine,
            address_bar,
            editing: false,
            tabs,
            search,
            resources: ResourceManager::new(prefs),
            memory: MemoryMonitor::new(),
            chrome,
            hover: None,
            pressed: None,
            strip_scroll: 0,
            window_active: true,
            dark,
            mica,
            animating: false,
            fullscreen: None,
            page_fullscreen: false,
            window_actions: Vec::new(),
            started,
            first_view_logged: false,
            first_load_logged: false,
        };
        app.sync_address_bar(true);
        app.sync_window_title();
        Ok(app)
    }

    /// The window is visible: a new-tab page starts with the address bar focused.
    pub fn on_shown(&mut self) {
        if self.tabs.active().is_some_and(|t| t.is_new_tab_page()) {
            self.start_editing();
        }
    }

    // ---- Window events -------------------------------------------------------------------

    /// One resource-management tick: sample memory, update pressure, plan tab actions.
    pub fn on_resource_tick(&mut self) {
        let memory = match self.memory.read() {
            Ok(memory) => memory,
            Err(e) => {
                warn!(error = %e, "memory sample failed");
                return;
            }
        };
        let tabs = self.tab_resource_info();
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
        // arrives with the tab lifecycle in MVP 0.3.
        for (tab, action) in tick.actions {
            info!(?tab, ?action, "resource policy decision");
        }
    }

    fn tab_resource_info(&self) -> Vec<TabResourceInfo> {
        let now = Instant::now();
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
                    .unwrap_or_default(),
            })
            .collect()
    }

    /// DIPs per physical pixel.
    fn dip_scale(&self) -> f32 {
        96.0 / self.dpi() as f32
    }

    fn dpi(&self) -> u32 {
        platform::window::dpi(self.hwnd)
    }

    fn chrome_layout(&self) -> ChromeLayout {
        let (w, h) = platform::window::client_size(self.hwnd);
        let s = self.dip_scale();
        let ids: Vec<TabId> = self.tabs.iter().map(|t| t.id).collect();
        chrome::layout(&ChromeInput {
            width: w as f32 * s,
            height: h as f32 * s,
            tabs: &ids,
            active: self.tabs.active_id(),
            scroll: self.strip_scroll,
            fullscreen: self.fullscreen.is_some(),
        })
    }

    /// The page card in physical pixels.
    fn page_rect(&self) -> Rect {
        layout::to_physical(self.chrome_layout().page, self.dpi())
    }

    /// Bounds for a web view inside the page host.
    fn view_bounds(&self) -> Rect {
        let page = self.page_rect();
        Rect { x: 0, y: 0, ..page }
    }

    /// `WM_SIZE`: resize the render target, the page card, the address field and the view.
    pub fn layout(&mut self) {
        self.chrome.resize();
        let chrome = self.chrome_layout();
        self.strip_scroll = chrome.strip.first;
        let dpi = self.dpi();
        let page = layout::to_physical(chrome.page, dpi);
        let radius = if chrome.fullscreen {
            0
        } else {
            layout::scale(theme::radius::PAGE as i32, dpi)
        };
        platform::window::place_rounded(self.page_host, page, radius);
        self.address_bar
            .set_bounds(layout::to_physical(chrome.toolbar.edit, dpi));
        if chrome.fullscreen {
            self.address_bar.set_visible(false);
        }
        if let Some(tab) = self.tabs.active().filter(|t| t.view == ViewState::Ready) {
            let (id, bounds) = (tab.id, self.view_bounds());
            self.warn_on_err(id, "resize view", |e, tab| e.set_bounds(tab, bounds));
        }
    }

    pub fn on_dpi_changed(&mut self) {
        let dpi = self.dpi();
        self.chrome.set_dpi(dpi);
        self.address_bar.set_dpi(dpi);
        self.layout();
        platform::window::invalidate(self.hwnd, None);
    }

    pub fn on_moved(&mut self) {
        self.engine.parent_window_moved();
    }

    pub fn on_activate(&mut self, active: bool) {
        if self.window_active != active {
            self.window_active = active;
            self.invalidate_chrome();
        }
    }

    /// `WM_SETTINGCHANGE`: follow the Windows light/dark setting.
    pub fn on_settings_changed(&mut self) {
        let dark = platform::window::system_uses_dark_mode();
        if dark != self.dark {
            self.dark = dark;
            self.mica = platform::window::apply_backdrop(self.hwnd, dark);
            self.address_bar.set_palette(theme::palette(dark));
            info!(dark, mica = self.mica, "theme changed");
            platform::window::invalidate(self.hwnd, None);
        }
    }

    /// `WM_CTLCOLOREDIT`: colors for the address field, or `None` for another control.
    pub fn edit_colors(&self, edit: HWND, hdc: HDC) -> Option<HBRUSH> {
        (edit == self.address_bar.hwnd()).then(|| self.address_bar.ctl_color(hdc))
    }

    pub fn on_animation_tick(&mut self) {
        self.invalidate_chrome();
        self.sync_animation();
    }

    /// Gives keyboard focus back to the page when the window is re-activated.
    pub fn restore_focus(&mut self) {
        if !self.address_bar.has_focus() {
            self.focus_active_view();
        }
    }

    pub fn shutdown(&mut self) {
        info!(tabs = self.tabs.len(), "shutting down");
        self.engine.close_all();
    }

    pub fn paint(&mut self) {
        let layout = self.chrome_layout();
        let views: Vec<TabView> = self
            .tabs
            .iter()
            .map(|t| TabView {
                id: t.id,
                title: t.display_title(),
                loading: t.loading,
            })
            .collect();
        let active = self.tabs.active();
        let state = ChromeState {
            tabs: &views,
            active: self.tabs.active_id(),
            hover: self.hover,
            pressed: self.pressed,
            window_active: self.window_active,
            maximized: platform::window::is_maximized(self.hwnd),
            dark: self.dark,
            mica: self.mica,
            spinner_deg: (self.started.elapsed().as_millis() % 1000) as f32 * 0.36,
            toolbar: ToolbarState {
                can_go_back: active.is_some_and(|t| t.can_go_back),
                can_go_forward: active.is_some_and(|t| t.can_go_forward),
                loading: active.is_some_and(|t| t.loading),
                editing: self.editing,
                url: active.map_or("", |t| t.display_url()),
            },
            progress: self.progress(Instant::now()),
        };
        if let Err(e) = self.chrome.paint(&layout, &state) {
            warn!(error = %e, "chrome paint failed");
        }
    }

    /// The active tab's loading bar, if one shows right now.
    fn progress(&self, now: Instant) -> Option<Progress> {
        let tab = self.tabs.active()?;
        if tab.loading {
            let since = now.saturating_duration_since(tab.load_started.unwrap_or(now));
            let phase = (since.as_millis() % PROGRESS_SWEEP.as_millis()) as f32
                / PROGRESS_SWEEP.as_millis() as f32;
            return Some(Progress::Sweep { phase });
        }
        let since = now.saturating_duration_since(tab.load_finished?);
        (since < PROGRESS_FADE).then(|| Progress::Done {
            opacity: 1.0 - since.as_secs_f32() / PROGRESS_FADE.as_secs_f32(),
        })
    }

    // ---- Chrome input --------------------------------------------------------------------

    /// What a client-area point (physical pixels) is in the chrome, if anything.
    fn chrome_hit(&self, x: i32, y: i32) -> Option<ChromeHit> {
        let s = self.dip_scale();
        self.chrome_layout().hit(x as f32 * s, y as f32 * s)
    }

    /// `WM_NCHITTEST` for a point in our client area (physical pixels).
    pub fn frame_hit(&self, x: i32, y: i32) -> FrameHit {
        if self.fullscreen.is_some() {
            return FrameHit::Client;
        }
        if !platform::window::is_maximized(self.hwnd)
            && y < platform::window::resize_border(self.hwnd)
        {
            return FrameHit::TopBorder;
        }
        if y as f32 * self.dip_scale() >= theme::size::TITLEBAR {
            return FrameHit::Client;
        }
        match self.chrome_hit(x, y) {
            Some(ChromeHit::Caption(button)) => FrameHit::Button(button),
            Some(_) => FrameHit::Client,
            None => FrameHit::Caption,
        }
    }

    /// `WM_SETCURSOR`: whether the cursor is over the address pill (show the text cursor).
    pub fn cursor_over_address(&self) -> bool {
        let (x, y) = platform::window::cursor_pos(self.hwnd);
        !self.editing && self.chrome_hit(x, y) == Some(ChromeHit::Address)
    }

    fn set_hover(&mut self, hover: Option<ChromeHit>) {
        if self.hover != hover {
            self.hover = hover;
            self.invalidate_chrome();
        }
    }

    fn set_pressed(&mut self, pressed: Option<ChromeHit>) {
        if self.pressed != pressed {
            self.pressed = pressed;
            self.invalidate_chrome();
        }
    }

    pub fn on_mouse_move(&mut self, x: i32, y: i32) {
        // Caption buttons are non-client; their hover comes from `on_nc_mouse_move`.
        let hit = self
            .chrome_hit(x, y)
            .filter(|h| !matches!(h, ChromeHit::Caption(_)));
        self.set_hover(hit);
    }

    pub fn on_mouse_leave(&mut self) {
        if !matches!(self.hover, Some(ChromeHit::Caption(_))) {
            self.set_hover(None);
        }
        if !matches!(self.pressed, Some(ChromeHit::Caption(_))) {
            self.set_pressed(None);
        }
    }

    pub fn on_left_down(&mut self, x: i32, y: i32) {
        let active = self.tabs.active();
        let (back, forward) = (
            active.is_some_and(|t| t.can_go_back),
            active.is_some_and(|t| t.can_go_forward),
        );
        match self.chrome_hit(x, y) {
            // Tabs activate on press, like every other browser.
            Some(ChromeHit::Tab(id)) => self.execute(Command::ActivateTab(id)),
            Some(ChromeHit::Address) => self.start_editing(),
            Some(ChromeHit::Back) if !back => {}
            Some(ChromeHit::Forward) if !forward => {}
            hit @ Some(
                ChromeHit::TabClose(_)
                | ChromeHit::NewTab
                | ChromeHit::Back
                | ChromeHit::Forward
                | ChromeHit::Reload
                | ChromeHit::Menu,
            ) => self.set_pressed(hit),
            _ => {}
        }
    }

    pub fn on_left_up(&mut self, x: i32, y: i32) {
        let pressed = self.pressed;
        self.set_pressed(None);
        let hit = self.chrome_hit(x, y);
        if hit != pressed {
            return;
        }
        let loading = self.tabs.active().is_some_and(|t| t.loading);
        let command = match hit {
            Some(ChromeHit::NewTab) => Command::NewTab,
            Some(ChromeHit::TabClose(id)) => Command::CloseTab(id),
            Some(ChromeHit::Back) => Command::Back,
            Some(ChromeHit::Forward) => Command::Forward,
            Some(ChromeHit::Reload) if loading => Command::Stop,
            Some(ChromeHit::Reload) => Command::Reload {
                bypass_cache: false,
            },
            Some(ChromeHit::Menu) => Command::OpenMenu,
            _ => return,
        };
        self.execute(command);
    }

    pub fn on_middle_up(&mut self, x: i32, y: i32) {
        if let Some(ChromeHit::Tab(id) | ChromeHit::TabClose(id)) = self.chrome_hit(x, y) {
            self.execute(Command::CloseTab(id));
        }
    }

    pub fn on_nc_mouse_move(&mut self, button: Option<CaptionButton>) {
        match button {
            Some(b) => self.set_hover(Some(ChromeHit::Caption(b))),
            None if matches!(self.hover, Some(ChromeHit::Caption(_))) => self.set_hover(None),
            None => {}
        }
    }

    pub fn on_nc_mouse_leave(&mut self) {
        if matches!(self.hover, Some(ChromeHit::Caption(_))) {
            self.set_hover(None);
        }
        if matches!(self.pressed, Some(ChromeHit::Caption(_))) {
            self.set_pressed(None);
        }
    }

    pub fn on_nc_left_down(&mut self, button: CaptionButton) {
        self.set_pressed(Some(ChromeHit::Caption(button)));
    }

    pub fn on_nc_left_up(&mut self, button: CaptionButton) {
        let clicked = self.pressed == Some(ChromeHit::Caption(button));
        self.set_pressed(None);
        if clicked {
            self.queue(WindowAction::Caption(button));
        }
    }

    /// Repaints the chrome band after a change, settling the strip's overflow scroll first.
    fn invalidate_chrome(&mut self) {
        let chrome = self.chrome_layout();
        self.strip_scroll = chrome.strip.first;
        let (w, _) = platform::window::client_size(self.hwnd);
        let height = layout::scale(chrome.chrome_height() as i32, self.dpi());
        platform::window::invalidate(
            self.hwnd,
            Some(Rect {
                x: 0,
                y: 0,
                width: w,
                height,
            }),
        );
    }

    // ---- Address field -------------------------------------------------------------------

    fn start_editing(&mut self) {
        self.address_bar.focus_and_select_all();
        self.editing = true;
        self.invalidate_chrome();
    }

    /// The address field gained or lost focus: show it while focused, the pill otherwise.
    pub fn sync_editing(&mut self) {
        let focused = self.address_bar.has_focus();
        if focused == self.editing {
            return;
        }
        self.editing = focused;
        if !focused {
            self.address_bar.set_visible(false);
            self.sync_address_bar(true);
        }
        self.invalidate_chrome();
    }

    // ---- Window actions ------------------------------------------------------------------

    fn queue(&mut self, action: WindowAction) {
        self.window_actions.push(action);
        platform::window::post(self.hwnd, message_loop::WM_APP_WINDOW_ACTIONS);
    }

    pub fn take_window_actions(&mut self) -> Vec<WindowAction> {
        std::mem::take(&mut self.window_actions)
    }

    pub fn on_menu_command(&mut self, id: u32) {
        let command = match id {
            MENU_NEW_TAB => Command::NewTab,
            MENU_CLOSE_TAB => Command::CloseActiveTab,
            MENU_FULLSCREEN => Command::ToggleFullscreen,
            MENU_EXIT => Command::Quit,
            _ => return,
        };
        self.execute(command);
    }

    pub fn take_fullscreen(&mut self) -> Option<Restore> {
        self.page_fullscreen = false;
        self.fullscreen.take()
    }

    pub fn set_fullscreen(&mut self, restore: Restore) {
        self.fullscreen = Some(restore);
        if self.editing {
            self.focus_active_view();
        }
    }

    // ---- Keyboard ------------------------------------------------------------------------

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
            self.sync_address_bar(true);
            self.focus_active_view();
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

    // ---- Engine events -------------------------------------------------------------------

    pub fn drain_engine_events(&mut self) {
        for event in self.sink.drain() {
            self.handle_engine_event(event);
        }
    }

    fn handle_engine_event(&mut self, event: EngineEvent) {
        debug!(?event, "engine event");
        match event {
            EngineEvent::Ready => self.show_active(),
            EngineEvent::StartFailed(message) => {
                self.fatal(&format!("Drift couldn't start its web engine: {message}"));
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
                self.on_page_fullscreen(tab, fullscreen);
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
            self.fatal(&format!("Drift couldn't open a tab: {message}"));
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
            self.sync_address_bar(false);
            self.sync_window_title();
        }
        self.sync_animation();
        self.invalidate_chrome();
    }

    fn on_page_fullscreen(&mut self, tab: TabId, fullscreen: bool) {
        if self.tabs.active_id() != Some(tab) {
            return;
        }
        if fullscreen && self.fullscreen.is_none() {
            self.queue(WindowAction::ToggleFullscreen);
            self.page_fullscreen = true;
        } else if !fullscreen && self.page_fullscreen && self.fullscreen.is_some() {
            self.queue(WindowAction::ToggleFullscreen);
        }
    }

    // ---- Commands ------------------------------------------------------------------------

    fn execute(&mut self, command: Command) {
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
                    self.start_editing();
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
            Command::FocusAddressBar => {
                if self.fullscreen.is_none() {
                    self.start_editing();
                }
            }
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
            Command::ToggleFullscreen => self.queue(WindowAction::ToggleFullscreen),
            Command::OpenMenu => {
                if self.fullscreen.is_none() {
                    let menu = self.chrome_layout().toolbar.menu;
                    let r = layout::to_physical(menu, self.dpi());
                    self.queue(WindowAction::Menu((r.right(), r.bottom())));
                }
            }
            Command::Quit => platform::window::request_close(self.hwnd),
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
        let bounds = self.view_bounds();
        match self.engine.adopt_new_window(request, id, bounds) {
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
        self.sync_address_bar(true);
        if self.tabs.active().is_some_and(|t| t.is_new_tab_page()) {
            self.start_editing();
            self.show_active();
        } else {
            // Switching tabs moves focus to the page, even from the address bar.
            self.show_active();
            self.focus_active_view();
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
        if self.hover.is_some() {
            self.set_hover(None);
        }
        if self.tabs.is_empty() {
            platform::window::request_close(self.hwnd);
            return;
        }
        if closed.next_active.is_some() {
            self.sync_address_bar(true);
            self.show_active();
            if !self.tabs.active().is_some_and(|t| t.is_new_tab_page()) {
                self.focus_active_view();
            }
        }
        self.sync_animation();
        self.invalidate_chrome();
    }

    /// Makes the active tab's view visible, creating it first if needed.
    fn show_active(&mut self) {
        let Some(tab) = self.tabs.active() else {
            return;
        };
        let (id, view) = (tab.id, tab.view);
        let bounds = self.view_bounds();
        match view {
            ViewState::Ready => {
                self.warn_on_err(id, "resize view", |e, tab| e.set_bounds(tab, bounds));
                self.warn_on_err(id, "show view", |e, tab| e.set_visible(tab, true));
                if !self.address_bar.has_focus() {
                    self.focus_active_view();
                }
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
        self.sync_animation();
        self.invalidate_chrome();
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
            self.sync_address_bar(true);
        }
        self.warn_on_err(id, "navigate", |e, tab| e.navigate(tab, &url));
        if is_active && url != NEW_TAB_URL {
            self.focus_active_view();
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

    fn focus_active_view(&mut self) {
        if let Some(tab) = self.tabs.active().filter(|t| t.view == ViewState::Ready) {
            let id = tab.id;
            self.warn_on_err(id, "focus view", |e, tab| e.focus(tab));
        }
    }

    /// Shows the active tab's URL in the field. Unless `force`, never overwrites typing.
    fn sync_address_bar(&self, force: bool) {
        if !force && self.address_bar.has_focus() {
            return;
        }
        let text = self.tabs.active().map_or("", |t| t.display_url());
        self.address_bar.set_text(text);
    }

    fn sync_window_title(&self) {
        let title = self.tabs.active().map_or_else(
            || "Drift".to_owned(),
            |t| format!("{} — Drift", t.display_title()),
        );
        platform::window::set_title(self.hwnd, &title);
    }

    /// Runs the animation timer only while a tab is loading or the progress bar is fading, so
    /// an idle chrome costs no CPU.
    fn sync_animation(&mut self) {
        let needed = self.tabs.iter().any(|t| t.loading) || self.progress(Instant::now()).is_some();
        if needed == self.animating {
            return;
        }
        self.animating = needed;
        if needed {
            platform::window::start_timer(
                self.hwnd,
                message_loop::ANIMATION_TIMER_ID,
                ANIMATION_FRAME_MS,
            );
        } else {
            platform::window::stop_timer(self.hwnd, message_loop::ANIMATION_TIMER_ID);
        }
    }

    fn restart_engine(&mut self) {
        warn!("WebView2 browser process exited; restarting the engine");
        self.engine.close_all();
        match start_engine(self.page_host, &self.paths, &self.sink) {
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
                self.sync_animation();
                self.invalidate_chrome();
            }
            Err(e) => self.fatal(&format!(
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

    fn fatal(&mut self, message: &str) {
        error!(message, "fatal error");
        platform::window::error_dialog(Some(self.hwnd), message);
        platform::window::destroy(self.hwnd);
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
