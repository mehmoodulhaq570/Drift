//! Application wiring: owns the window, the chrome and the native address field, feeds input and
//! engine events to the [`Dispatcher`] and applies the [`Effect`]s it reports.

mod bookmarks;
pub mod crash;
mod downloads;
pub mod logging;
mod message_loop;
mod omnibox;
mod permissions;
mod user_settings;

use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use tracing::{debug, error, info, warn};
use windows::Win32::{
    Foundation::HWND,
    Graphics::Gdi::{HBRUSH, HDC},
    UI::{
        Input::KeyboardAndMouse::{VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB},
        WindowsAndMessaging::{MSG, WM_KEYDOWN, WM_SYSKEYDOWN},
    },
};

pub use message_loop::run;

use crate::{
    browser::{
        commands::Command,
        crash::{self as crash_plan, CrashNotice},
        dispatcher::{Dispatcher, Effect},
        navigation::SearchEngine,
        shortcuts,
    },
    engine::{
        Engine, EngineError, EventSink, SaveRequest,
        webview2::{self, VirtualHost, WebView2Engine},
    },
    models::{
        EngineProcess, KeyChord, ProcessKind, Rect, Session, TabId,
        zoom::{DEFAULT_PERCENT, MAX_PERCENT, MIN_PERCENT},
    },
    performance::{
        group_memory::sample_interval,
        policy::TabAction,
        pressure::MemoryPressure,
        pressure::Thresholds,
        resource_manager::ResourceManager,
        sampler::{MemorySnapshot, Sampler},
    },
    platform::{
        self,
        paths::DriftPaths,
        window::{CaptionButton, FrameHit, MenuItem, Restore},
    },
    services::{
        session_writer::SessionWriter,
        worker::{Reply, ServiceWorker},
    },
    storage::session,
    storage::settings::{self, Settings},
    tabs::{
        lifecycle::Lifecycle,
        manager::{HISTORY_URL, INTERNAL_HOST, PERFORMANCE_URL},
    },
    ui::{
        address_bar::AddressBar,
        bookmarks_page,
        chrome::{self, ChromeHit, ChromeInput, ChromeLayout},
        downloads_flyout::DownloadsFlyout,
        downloads_page, history_page, layout, new_tab_page,
        performance_page::{self, PageLoad, ReportInput},
        renderer::{BarView, ChromeRenderer, ChromeState, Progress, TabView, ToolbarState},
        settings_page,
        site_popup::SitePopup,
        suggestion_popup::SuggestionPopup,
        theme,
    },
};

/// Animation frame interval (tab spinner, progress bar); the timer only runs while animating.
const ANIMATION_FRAME_MS: u32 = 33;
const PROGRESS_SWEEP: Duration = Duration::from_millis(theme::motion::PROGRESS_SWEEP as u64);
const PROGRESS_FADE: Duration = Duration::from_millis(theme::motion::SLOW as u64);
/// How far (DIPs) a pressed tab must move before it is dragged rather than clicked.
const DRAG_THRESHOLD: f32 = 6.0;

/// A tab being dragged to a new position.
struct TabDrag {
    id: TabId,
    start_x: f32,
    moved: bool,
}

/// A popup menu and the command behind each entry (entry id = index + 1).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Menu {
    pub items: Vec<MenuItem>,
    commands: Vec<Command>,
}

impl Menu {
    fn item(mut self, label: &str, command: Command, enabled: bool) -> Self {
        self.commands.push(command);
        self.items.push(MenuItem::Item {
            id: self.commands.len() as u32,
            label: label.to_owned(),
            enabled,
        });
        self
    }

    fn separator(mut self) -> Self {
        self.items.push(MenuItem::Separator);
        self
    }

    /// Registers a command for an entry built by hand (submenus); returns the entry's id.
    fn add_command(&mut self, command: Command) -> u32 {
        self.commands.push(command);
        self.commands.len() as u32
    }

    fn command(&self, id: u32) -> Option<Command> {
        self.commands.get((id as usize).checked_sub(1)?).cloned()
    }
}

/// Microsoft's page for the WebView2 Runtime bootstrapper.
pub const RUNTIME_DOWNLOAD_URL: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error(
        "Drift needs the Microsoft Edge WebView2 Runtime, which isn't installed.\n\n\
         Open the download page now? Install the runtime, then start Drift again.\n\n{}",
        RUNTIME_DOWNLOAD_URL
    )]
    RuntimeMissing,
    #[error("Drift couldn't start its web engine: {0}")]
    Engine(#[from] EngineError),
    #[error("Drift couldn't create its window: {0}")]
    Platform(#[from] windows::core::Error),
    #[error("Drift couldn't start its memory monitor: {0}")]
    Monitor(#[from] std::io::Error),
}

/// Window operations that send messages synchronously or run a modal loop. The app queues them
/// and the window procedure runs them once the app is no longer borrowed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowAction {
    Caption(CaptionButton),
    /// Show a menu at a client point (physical pixels): the app menu right-aligned under its
    /// button, a tab menu at the cursor.
    Menu {
        menu: Menu,
        anchor: (i32, i32),
        right_align: bool,
    },
    ToggleFullscreen,
    /// The folder picker for downloads, starting in this folder.
    PickDownloadFolder(Option<std::path::PathBuf>),
    /// The Save dialog for a download waiting for its path (ADR 0016).
    SaveAs {
        request: SaveRequest,
        suggested: std::path::PathBuf,
    },
}

pub struct App {
    hwnd: HWND,
    /// Child window hosting the web views: the floating page card.
    page_host: HWND,
    paths: DriftPaths,
    sink: EventSink,
    browser: Dispatcher,
    address_bar: AddressBar,
    /// The address field is showing and focused.
    editing: bool,
    resources: ResourceManager,
    /// The monitor thread: system and process-group memory readings.
    sampler: Sampler,
    /// The engine processes last handed to the sampler (sorted).
    engine_processes: Vec<EngineProcess>,
    /// The latest memory reading and the policy's decisions on it, for `drift://performance`.
    last_reading: Option<(MemorySnapshot, Vec<(TabId, TabAction)>)>,
    /// The performance page document that has its first report (see `feed_performance_page`).
    performance_fed: Option<PageLoad>,
    chrome: ChromeRenderer,
    hover: Option<ChromeHit>,
    pressed: Option<ChromeHit>,
    /// Toolbar button with keyboard focus (Tab / Shift+Tab); the main window has Win32 focus.
    key_focus: Option<ChromeHit>,
    drag: Option<TabDrag>,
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
    /// The automatic resource policy is paused (developer mode, until dev command 5).
    policy_paused: bool,
    /// Saves the tabs on every change (crash recovery); flushes when dropped.
    session_writer: SessionWriter,
    /// Owns `drift.db`; history is written there, never on the UI thread.
    services: ServiceWorker,
    /// The address bar dropdown and what's being typed (ADR 0010).
    popup: SuggestionPopup,
    /// Under the toolbar's downloads button (ADR 0014).
    flyout: DownloadsFlyout,
    /// Under the address pill: permission prompts and the site's info (ADR 0015).
    site_popup: SitePopup,
    /// The tab whose site info is open (the lock was clicked).
    site_info: Option<TabId>,
    omnibox: omnibox::Omnibox,
    last_session: Session,
    /// The note after an unclean exit, until dismissed (ADR 0019).
    crash_notice: Option<CrashNotice>,
    /// The tabs of the run that crashed, for the note's Restore button.
    crashed_session: Option<Session>,
    started: Instant,
    /// Kept whole so a change (the bookmarks bar) can be saved.
    settings: Settings,
    /// Widths of the bookmarks bar's chips, measured when bookmarks arrive.
    bar_chips: Vec<f32>,
    other_chip: Option<f32>,
}

/// What exists before the window is shown: the engine, whose environment comes up
/// asynchronously (hundreds of milliseconds) so it starts first, and the window backdrop.
/// Everything else is built after the window appears (`App::new`).
pub struct Startup {
    page_host: HWND,
    sink: EventSink,
    engine: Box<dyn Engine>,
    /// Read before the window is shown: the theme decides the backdrop.
    settings: Settings,
    /// There was no settings file: the first start, drift://welcome opens (ADR 0021).
    first_run: bool,
    dark: bool,
    mica: bool,
}

/// The app menu (⋯). `zoom` is the active page's zoom in percent.
fn app_menu(bookmark_bar: bool, zoom: u16) -> Menu {
    Menu::default()
        .item("New tab\tCtrl+T", Command::NewTab, true)
        .item(
            "New InPrivate window\tCtrl+Shift+N",
            Command::NewInPrivateWindow,
            true,
        )
        .item("Close tab\tCtrl+W", Command::CloseActiveTab, true)
        .item(
            "Reopen closed tab\tCtrl+Shift+T",
            Command::ReopenClosedTab,
            true,
        )
        .separator()
        .item("History\tCtrl+H", Command::OpenHistory, true)
        .item("Downloads\tCtrl+J", Command::OpenDownloads, true)
        .item(
            "Bookmark manager\tCtrl+Shift+O",
            Command::OpenBookmarks,
            true,
        )
        .item(
            if bookmark_bar {
                "Hide bookmarks bar\tCtrl+Shift+B"
            } else {
                "Show bookmarks bar\tCtrl+Shift+B"
            },
            Command::ToggleBookmarkBar,
            true,
        )
        .separator()
        .item("Zoom in\tCtrl+Plus", Command::ZoomIn, zoom < MAX_PERCENT)
        .item("Zoom out\tCtrl+Minus", Command::ZoomOut, zoom > MIN_PERCENT)
        .item(
            &format!("Reset zoom ({zoom}%)\tCtrl+0"),
            Command::ZoomReset,
            zoom != DEFAULT_PERCENT,
        )
        .separator()
        .item("Find on page\tCtrl+F", Command::Find, true)
        .item("Print…\tCtrl+P", Command::Print, true)
        .separator()
        .item("Full screen\tF11", Command::ToggleFullscreen, true)
        .separator()
        .item("Settings", Command::OpenSettings, true)
        .item("Exit", Command::Quit, true)
}

/// Where downloads go: the setting, else the Windows Downloads folder (`None` if Windows can't
/// say; the engine then uses its own default).
fn download_folder(settings: &Settings) -> Option<std::path::PathBuf> {
    settings
        .download_folder
        .clone()
        .or_else(platform::shell::downloads_folder)
}

/// Whether the chrome is dark: the theme setting, or always for an InPrivate window.
fn is_dark(settings: &Settings, in_private: bool) -> bool {
    in_private
        || settings
            .theme
            .is_dark(platform::window::system_uses_dark_mode())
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
        paths.in_private,
    )?;
    Ok(Box::new(engine))
}

impl App {
    /// Before the window is shown: check the runtime, start the engine, set the backdrop.
    pub fn start(hwnd: HWND, paths: &DriftPaths, started: Instant) -> Result<Startup, AppError> {
        let version = webview2::runtime_version().ok_or(AppError::RuntimeMissing)?;
        info!(%version, "WebView2 Runtime found");
        let page_host = platform::window::create_page_host(hwnd)?;
        let sink = EventSink::new(move || {
            platform::window::post(hwnd, message_loop::WM_APP_ENGINE_EVENTS);
        });
        let engine = start_engine(page_host, paths, &sink)?;
        debug!(
            ms = started.elapsed().as_millis(),
            "startup: engine started"
        );
        // An InPrivate window never writes settings.toml, so it is never a first start.
        let first_run = !paths.in_private && !paths.settings.exists();
        let settings = settings::load_or_create(&paths.settings);
        let dark = is_dark(&settings, paths.in_private);
        let mica = platform::window::apply_backdrop(hwnd, dark);
        info!(dark, mica, "window backdrop");
        Ok(Startup {
            page_host,
            sink,
            engine,
            settings,
            first_run,
            dark,
            mica,
        })
    }

    /// After the window is shown: settings, the dispatcher, the renderer and the address field.
    /// Nothing is painted before the message loop runs, so the first frame is complete.
    pub fn new(
        hwnd: HWND,
        paths: DriftPaths,
        started: Instant,
        open_url: Option<String>,
        crashed: bool,
        startup: Startup,
    ) -> Result<Self, AppError> {
        let step = |what: &str| debug!(ms = started.elapsed().as_millis(), "startup: {what}");
        let Startup {
            page_host,
            sink,
            engine,
            settings: user_settings,
            first_run,
            dark,
            mica,
        } = startup;
        if first_run {
            info!("first start: opening the welcome page");
        }
        let prefs = user_settings.resource_preferences.clone();
        info!(mode = ?prefs.mode, ?prefs, "resource preferences loaded");
        let restart = {
            let (paths, sink) = (paths.clone(), sink.clone());
            Box::new(move || start_engine(page_host, &paths, &sink))
        };
        // The saved tabs are read either way: with "new tab" they are replaced on the first save.
        // An InPrivate window starts empty and never saves its tabs (ADR 0018).
        let saved = if paths.in_private {
            Session::default()
        } else {
            session::load(&paths.session).unwrap_or_default()
        };
        // After a crash the window says so, and offers the tabs if they weren't restored.
        let plan = crash_plan::startup_plan(user_settings.startup, crashed, !saved.tabs.is_empty());
        let (restore, crashed_session) = if plan.restore {
            (saved, None)
        } else {
            (Session::default(), plan.notice.map(|_| saved))
        };
        let last_session = restore.clone();
        let mut browser = Dispatcher::new(
            engine,
            restart,
            SearchEngine::for_provider(user_settings.search_engine),
            restore,
            open_url,
            first_run,
            started,
        );
        browser.set_color_scheme(user_settings.theme);
        browser.set_ask_where_to_save(user_settings.ask_where_to_save);
        browser.set_tracking_prevention(user_settings.tracking_prevention);
        if let Some(folder) = download_folder(&user_settings) {
            browser.set_download_folder(&folder);
        }
        let session_writer = SessionWriter::start(paths.session.clone());
        let services = ServiceWorker::start(
            paths.db.clone(),
            paths.in_private,
            platform::window::poster(hwnd, message_loop::WM_APP_SERVICE_REPLY),
        );
        let resources = ResourceManager::new(prefs);
        let sampler = Sampler::start(
            sample_interval(resources.pressure()),
            platform::window::poster(hwnd, message_loop::WM_APP_MEMORY_SAMPLE),
        )?;
        let chrome = ChromeRenderer::new(hwnd)?;
        step("renderer");
        let address_bar =
            AddressBar::create(hwnd, platform::window::dpi(hwnd), theme::palette(dark))?;
        let popup = SuggestionPopup::new(platform::window::create_popup(
            hwnd,
            windows::core::w!("DriftSuggestions"),
            Some(message_loop::popup_proc),
        )?)?;
        let flyout = DownloadsFlyout::new(platform::window::create_popup(
            hwnd,
            windows::core::w!("DriftDownloads"),
            Some(message_loop::flyout_proc),
        )?)?;
        let site_popup = SitePopup::new(platform::window::create_popup(
            hwnd,
            windows::core::w!("DriftSitePopup"),
            Some(message_loop::site_popup_proc),
        )?)?;
        step("address bar");
        let mut app = Self {
            hwnd,
            page_host,
            paths,
            sink,
            browser,
            address_bar,
            editing: false,
            resources,
            sampler,
            engine_processes: Vec::new(),
            last_reading: None,
            performance_fed: None,
            chrome,
            hover: None,
            pressed: None,
            key_focus: None,
            drag: None,
            strip_scroll: 0,
            window_active: true,
            dark,
            mica,
            animating: false,
            fullscreen: None,
            page_fullscreen: false,
            window_actions: Vec::new(),
            policy_paused: message_loop::dev_commands(),
            session_writer,
            services,
            popup,
            flyout,
            site_popup,
            site_info: None,
            omnibox: omnibox::Omnibox::default(),
            last_session,
            crash_notice: plan.notice,
            crashed_session,
            started,
            settings: user_settings,
            bar_chips: Vec::new(),
            other_chip: None,
        };
        app.apply_effects();
        Ok(app)
    }

    /// The window is visible: write the new-tab page (the engine needs it only once it is
    /// ready, well after this), and start a new-tab page with the address bar focused.
    pub fn on_shown(&mut self) {
        let html = new_tab_page::render(self.browser.search().template(), self.paths.in_private);
        if let Err(e) = new_tab_page::install(&self.paths.pages, &html) {
            warn!(error = %e, "couldn't write the new-tab page");
        }
        if let Err(e) = performance_page::install(&self.paths.pages) {
            warn!(error = %e, "couldn't write the performance page");
        }
        if let Err(e) = history_page::install(&self.paths.pages) {
            warn!(error = %e, "couldn't write the history page");
        }
        if let Err(e) = bookmarks_page::install(&self.paths.pages) {
            warn!(error = %e, "couldn't write the bookmarks page");
        }
        if let Err(e) = settings_page::install(&self.paths.pages) {
            warn!(error = %e, "couldn't write the settings page");
        }
        if let Err(e) = downloads_page::install(&self.paths.pages) {
            warn!(error = %e, "couldn't write the downloads page");
        }
        debug!(
            ms = self.started.elapsed().as_millis(),
            "startup: new-tab page written"
        );
        if self
            .browser
            .tabs()
            .active()
            .is_some_and(|t| t.is_new_tab_page())
        {
            self.start_editing();
        }
    }

    // ---- Effects -------------------------------------------------------------------------

    /// Applies what the dispatcher asked for, including effects that applying them produces.
    fn apply_effects(&mut self) {
        loop {
            let effects = self.browser.take_effects();
            if effects.is_empty() {
                break;
            }
            for effect in effects {
                self.apply(effect);
            }
        }
        self.save_session();
        self.sync_site_popup();
        // A performance page that just became active or finished loading gets the latest
        // reading right away instead of at the next one.
        self.feed_performance_page(false);
    }

    /// Sends the latest reading to the performance page if it is the active tab. `fresh`: a new
    /// reading; otherwise only a page document that hasn't had one yet is fed.
    fn feed_performance_page(&mut self, fresh: bool) {
        let Some(target) = performance_page::feed_target(self.browser.tabs().active()) else {
            self.performance_fed = None;
            return;
        };
        if !fresh && self.performance_fed == Some(target) {
            return;
        }
        let Some(json) = self.performance_report() else {
            return;
        };
        match self.browser.post_json(target.0, PERFORMANCE_URL, &json) {
            Ok(true) => {
                debug!(
                    tab = target.0.0,
                    bytes = json.len(),
                    "performance page updated"
                );
                self.performance_fed = Some(target);
            }
            Ok(false) => {}
            Err(e) => debug!(error = %e, "couldn't update the performance page"),
        }
    }

    fn performance_report(&self) -> Option<String> {
        let (snapshot, actions) = self.last_reading.as_ref()?;
        let pressure = self.resources.pressure();
        let input = ReportInput {
            preferences: self.resources.preferences(),
            pressure,
            // The resource manager's classifier runs on the default thresholds.
            thresholds: Thresholds::default(),
            system: &snapshot.system,
            sample: snapshot.system.sample(snapshot.group.total.ram),
            group: &snapshot.group,
            sample_cost: snapshot.took,
            interval: sample_interval(pressure),
            tabs: self.browser.tabs().iter().collect(),
            actions,
            now: Instant::now(),
        };
        serde_json::to_string(&performance_page::report(&input))
            .inspect_err(|e| warn!(error = %e, "couldn't build the performance report"))
            .ok()
    }

    /// Hands a snapshot to the session writer when the tabs changed (URL, title, order, ...).
    fn save_session(&mut self) {
        if self.paths.in_private {
            return;
        }
        let session = self.browser.session();
        if session != self.last_session {
            self.session_writer.save(session.clone());
            self.last_session = session;
        }
    }

    fn apply(&mut self, effect: Effect) {
        match effect {
            Effect::SyncAddress { force } => self.sync_address_bar(force),
            Effect::EditAddress => {
                if self.fullscreen.is_none() {
                    self.start_editing();
                }
            }
            Effect::FocusPage { force } => {
                // Only the foreground window has keyboard focus to give: WebView2 rejects
                // MoveFocus (E_INVALIDARG) while Drift is minimized or behind another app.
                // When Drift is activated again, WM_SETFOCUS -> restore_focus focuses the page.
                if !platform::window::can_take_focus(self.hwnd) {
                    debug!("page focus deferred: window not in the foreground");
                } else if force || !self.address_bar.has_focus() {
                    self.set_key_focus(None);
                    self.browser.focus_page();
                }
            }
            Effect::WindowTitle(title) => {
                let title = if self.paths.in_private {
                    format!("InPrivate - {title}")
                } else {
                    title
                };
                platform::window::set_title(self.hwnd, &title);
            }
            Effect::OpenInPrivateWindow => {
                if let Err(e) = platform::shell::start_in_private_window() {
                    warn!(error = %e, "couldn't open an InPrivate window");
                }
            }
            Effect::Repaint => {
                self.sync_animation();
                self.invalidate_chrome();
            }
            Effect::ToggleFullscreen => self.queue(WindowAction::ToggleFullscreen),
            Effect::PageFullscreen(on) => self.on_page_fullscreen(on),
            Effect::ToggleBookmarkBar => self.toggle_bookmark_bar(),
            Effect::BookmarksPage { tab, post } => self.post_to_bookmarks_page(tab, post),
            Effect::SettingsPage { tab, post } => self.post_to_settings_page(tab, post),
            Effect::ChangeSettings(changes) => self.change_settings(changes),
            Effect::ChooseDownloadFolder => self.queue(WindowAction::PickDownloadFolder(
                download_folder(&self.settings),
            )),
            Effect::ImportSources { tab } => self.find_import_sources(tab),
            Effect::ImportBookmarks { tab, browser } => self.import_bookmarks(tab, browser),
            Effect::OpenDefaultApps => platform::shell::open_default_apps(),
            Effect::DownloadChanged(id) => self.on_download_changed(id),
            Effect::ShowDownloads { toggle } => self.show_downloads(toggle),
            Effect::OpenFile { path, show } => self.open_file(&path, show),
            Effect::ChooseSavePath { request, path } => self.queue(WindowAction::SaveAs {
                request,
                suggested: path.into(),
            }),
            Effect::SitePermissionsChanged => self.on_site_permissions_changed(),
            Effect::OpenMenu => {
                if self.fullscreen.is_none() {
                    let menu = self.chrome_layout().toolbar.menu;
                    let r = layout::to_physical(menu, self.dpi());
                    self.queue(WindowAction::Menu {
                        menu: app_menu(
                            self.settings.show_bookmark_bar,
                            self.browser.active_zoom().unwrap_or(DEFAULT_PERCENT),
                        ),
                        anchor: (r.right(), r.bottom()),
                        right_align: true,
                    });
                }
            }
            Effect::CloseWindow => platform::window::request_close(self.hwnd),
            Effect::FocusToolbar { forward } => {
                if self.fullscreen.is_none() {
                    let order = self.focus_order();
                    let target = if forward { order.first() } else { order.last() };
                    if let Some(&hit) = target {
                        self.focus_chrome(hit);
                    }
                }
            }
            Effect::Service(job) => self.services.send(job),
            Effect::Fatal(message) => {
                error!(message, "closing after a fatal error");
                platform::window::error_dialog(Some(self.hwnd), &message);
                platform::window::destroy(self.hwnd);
            }
        }
    }

    fn execute(&mut self, command: Command) {
        self.browser.execute(command);
        self.apply_effects();
    }

    /// Answers from the service worker: post each to the history page that asked, if that tab
    /// still shows it (the engine checks the page's URL; a sleeping tab gets nothing).
    pub fn drain_service_replies(&mut self) {
        for reply in self.services.take_replies() {
            match reply {
                Reply::History { to, reply } => {
                    let json = history_page::reply_json(to.request, &reply);
                    match self.browser.post_json(to.tab, HISTORY_URL, &json) {
                        Ok(true) => {}
                        Ok(false) => debug!(tab = ?to.tab, "history reply dropped: page left"),
                        Err(e) => debug!(tab = ?to.tab, error = %e, "history reply dropped"),
                    }
                }
                Reply::Suggestions {
                    generation,
                    text,
                    ranked,
                    bookmarks,
                    icons,
                } => self.on_suggestions(generation, &text, &ranked, &bookmarks, &icons),
                Reply::Bookmarks(snapshot) => self.on_bookmarks(*snapshot),
                Reply::ZoomLevels(levels) => {
                    self.browser.set_zoom_levels(levels);
                    self.apply_effects();
                }
                Reply::Permissions(stored) => {
                    self.browser.set_site_permissions(stored);
                    self.apply_effects();
                }
                Reply::SiteIcons { to, icons } => {
                    let json = bookmarks_page::icons_json(to.request, &icons);
                    self.post_bookmarks_json(to.tab, &json);
                }
                Reply::Downloads { to, rows } => self.on_downloads_list(to.tab, rows),
                Reply::DownloadFile { path, show } => self.open_file(&path, show),
                Reply::ImportSources {
                    tab,
                    sources,
                    default_browser,
                } => self.on_import_sources(tab, &sources, default_browser),
                Reply::Imported {
                    tab,
                    browser,
                    added,
                    snapshot,
                } => {
                    if let Some(snapshot) = snapshot {
                        self.on_bookmarks(*snapshot);
                    }
                    self.on_imported(tab, browser, added);
                }
                Reply::DownloadKept { key, path } => {
                    self.browser.on_download_kept(key, path);
                    self.apply_effects();
                }
                Reply::DownloadsCleared(ids) => {
                    self.browser.on_downloads_cleared(&ids);
                    self.apply_effects();
                }
            }
        }
    }

    pub fn drain_engine_events(&mut self) {
        for event in self.sink.drain() {
            self.browser.handle(event);
        }
        self.apply_effects();
    }

    fn on_page_fullscreen(&mut self, fullscreen: bool) {
        if fullscreen && self.fullscreen.is_none() {
            self.queue(WindowAction::ToggleFullscreen);
            self.page_fullscreen = true;
        } else if !fullscreen && self.page_fullscreen && self.fullscreen.is_some() {
            self.queue(WindowAction::ToggleFullscreen);
        }
    }

    // ---- Window events -------------------------------------------------------------------

    /// A new memory reading from the monitor thread: update pressure, plan tab actions.
    pub fn on_memory_sample(&mut self) {
        // Keep the sampler's process list current; renderers come and go with tabs and sites.
        // A change shows up in the next reading.
        let processes = self.browser.engine_processes();
        if processes != self.engine_processes {
            self.sampler.set_processes(processes.clone());
            self.engine_processes = processes;
        }
        let Some(snapshot) = self.sampler.take() else {
            return;
        };
        let memory = snapshot.system;
        let now = Instant::now();
        self.browser.note_overdue_loads(now);
        let tabs = self.browser.resource_info(now);
        let tick = self
            .resources
            .tick(&memory, snapshot.group.total.ram, &tabs);
        if let Some(pressure) = tick.pressure_changed {
            self.sampler.set_interval(sample_interval(pressure));
            info!(
                ?pressure,
                mode = ?self.resources.preferences().mode,
                load_percent = memory.load_percent,
                commit_percent = memory.commit_percent(),
                available_mb = memory.available_physical >> 20,
                low_memory_signal = memory.low_memory_signal,
                group_ram_mb = snapshot.group.total.ram >> 20,
                group_budget_mb = memory.group_budget() >> 20,
                group_commit_mb = snapshot.group.total.commit >> 20,
                "memory pressure changed"
            );
        } else {
            log_sample(self.resources.pressure(), &snapshot);
        }
        debug!(decisions = ?tick.actions, "resource policy");
        if !self.policy_paused {
            // The lifecycle filters repeated decisions; actual state changes are logged there.
            self.browser.apply_policy(&tick.actions);
        }
        self.last_reading = Some((snapshot, tick.actions));
        self.apply_effects();
        self.feed_performance_page(true);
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
        let tabs = self.browser.tabs();
        let ids: Vec<TabId> = tabs.iter().map(|t| t.id).collect();
        chrome::layout(&ChromeInput {
            width: w as f32 * s,
            height: h as f32 * s,
            tabs: &ids,
            pinned: tabs.pinned_count(),
            active: tabs.active_id(),
            scroll: self.strip_scroll,
            fullscreen: self.fullscreen.is_some(),
            resting: self.browser.resting_tabs(),
            star: self.browser.active_bookmarked().is_some(),
            zoom: self.browser.active_zoom().is_some(),
            site: !self.editing && self.active_origin().is_some(),
            downloads: !self.browser.downloads().is_empty(),
            bar: self.bar_input(),
            in_private: self.paths.in_private,
        })
    }

    /// `WM_SIZE`: resize the render target, the page card, the address field and the view.
    pub fn layout(&mut self) {
        self.close_suggestions();
        self.chrome.resize();
        self.sync_site_popup();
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
        self.browser.set_view_bounds(Rect { x: 0, y: 0, ..page });
        self.apply_effects();
    }

    pub fn on_dpi_changed(&mut self) {
        let dpi = self.dpi();
        self.chrome.set_dpi(dpi);
        self.address_bar.set_dpi(dpi);
        self.layout();
        platform::window::invalidate(self.hwnd, None);
    }

    pub fn on_moved(&mut self) {
        self.browser.parent_window_moved();
        self.close_suggestions();
        self.sync_site_popup();
    }

    pub fn on_activate(&mut self, active: bool) {
        if !active {
            self.close_suggestions();
            self.hide_downloads();
        }
        if self.window_active != active {
            self.window_active = active;
            self.invalidate_chrome();
        }
        self.sync_site_popup();
    }

    /// `WM_SETTINGCHANGE`: follow the Windows light/dark setting (if the theme is "system").
    pub fn on_settings_changed(&mut self) {
        self.apply_theme();
    }

    /// Light or dark chrome for the theme setting and the Windows setting.
    fn apply_theme(&mut self) {
        let dark = is_dark(&self.settings, self.paths.in_private);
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

    /// The window got focus (activation): give it to the page, unless the address field or a
    /// toolbar button has it.
    pub fn restore_focus(&mut self) {
        if self.key_focus.is_none() && !self.address_bar.has_focus() {
            self.browser.focus_page();
        }
    }

    pub fn shutdown(&mut self) {
        self.browser.shutdown();
    }

    pub fn paint(&mut self) {
        let layout = self.chrome_layout();
        let tabs = self.browser.tabs();
        let views: Vec<TabView> = tabs
            .iter()
            .map(|t| TabView {
                id: t.id,
                title: t.display_title(),
                loading: t.loading,
                resting: t.lifecycle.is_resting(),
                audible: t.audible,
                muted: t.muted,
                favicon: t.favicon.clone(),
            })
            .collect();
        let active = tabs.active();
        let state = ChromeState {
            tabs: &views,
            active: tabs.active_id(),
            hover: self.hover,
            pressed: self.pressed,
            key_focus: self.key_focus,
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
                bookmarked: self.browser.active_bookmarked(),
                zoom: self.browser.active_zoom(),
                downloads: (!self.browser.downloads().is_empty())
                    .then(|| self.browser.downloads().summary()),
            },
            progress: self.progress(Instant::now()),
            resting: self.browser.resting_tabs(),
            bar: self.browser.bookmarks().map(|s| BarView {
                bar: &s.bar,
                other: &s.other,
            }),
        };
        if let Err(e) = self.chrome.paint(&layout, &state) {
            warn!(error = %e, "chrome paint failed");
        }
    }

    /// The active tab's loading bar, if one shows right now.
    fn progress(&self, now: Instant) -> Option<Progress> {
        let tab = self.browser.tabs().active()?;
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

    /// Runs the animation timer only while a tab is loading or the progress bar is fading, so
    /// an idle chrome costs no CPU.
    fn sync_animation(&mut self) {
        let needed = self.browser.tabs().iter().any(|t| t.loading)
            || self.progress(Instant::now()).is_some();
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

    // ---- Mouse ---------------------------------------------------------------------------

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
        if self.drag.is_some() {
            self.drag_to(x);
            return;
        }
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
        self.set_key_focus(None);
        let hit = self.chrome_hit(x, y);
        // The button itself toggles the flyout on release.
        if hit != Some(ChromeHit::Downloads) {
            self.hide_downloads();
        }
        // The lock itself toggles the site's info on release.
        if hit != Some(ChromeHit::Site) {
            self.close_site_info();
        }
        match hit {
            // Tabs activate on press, like every other browser, and may then be dragged.
            Some(ChromeHit::Tab(id)) => {
                self.execute(Command::ActivateTab(id));
                self.drag = Some(TabDrag {
                    id,
                    start_x: x as f32 * self.dip_scale(),
                    moved: false,
                });
                platform::window::capture_mouse(self.hwnd);
            }
            Some(ChromeHit::Address) => self.start_editing(),
            Some(h) if self.is_enabled(h) => self.set_pressed(hit),
            _ => {}
        }
    }

    pub fn on_left_up(&mut self, x: i32, y: i32) {
        if self.drag.take().is_some() {
            platform::window::release_mouse();
        }
        let pressed = self.pressed;
        self.set_pressed(None);
        if let Some(hit) = self.chrome_hit(x, y).filter(|&h| Some(h) == pressed) {
            self.activate(hit);
        }
    }

    /// Moves the dragged tab into the slot under the pointer (within its pinned/unpinned group).
    fn drag_to(&mut self, x: i32) {
        let x = x as f32 * self.dip_scale();
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        if !drag.moved {
            if (x - drag.start_x).abs() < DRAG_THRESHOLD {
                return;
            }
            drag.moved = true;
        }
        let id = drag.id;
        let strip = self.chrome_layout().strip;
        let target = strip
            .tabs
            .iter()
            .find(|slot| x < slot.rect.right())
            .or(strip.tabs.last())
            .map(|slot| slot.id);
        if let Some(index) = target
            .filter(|&t| t != id)
            .and_then(|t| self.browser.tabs().index_of(t))
        {
            self.execute(Command::MoveTab { id, index });
        }
    }

    /// `WM_CAPTURECHANGED`: another window took the mouse; stop dragging.
    pub fn on_capture_lost(&mut self) {
        self.drag = None;
    }

    pub fn on_middle_up(&mut self, x: i32, y: i32) {
        match self.chrome_hit(x, y) {
            Some(ChromeHit::Tab(id) | ChromeHit::TabClose(id)) => {
                self.execute(Command::CloseTab(id));
            }
            Some(hit) => self.bar_middle_click(hit),
            None => {}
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

    /// Back and forward are disabled without history.
    fn is_enabled(&self, hit: ChromeHit) -> bool {
        let active = self.browser.tabs().active();
        match hit {
            ChromeHit::Back => active.is_some_and(|t| t.can_go_back),
            ChromeHit::Forward => active.is_some_and(|t| t.can_go_forward),
            ChromeHit::Star => self.browser.active_bookmarked().is_some(),
            ChromeHit::Zoom => self.browser.active_zoom().is_some(),
            ChromeHit::Site => !self.editing && self.active_origin().is_some(),
            ChromeHit::Downloads => !self.browser.downloads().is_empty(),
            _ => true,
        }
    }

    /// Clicks a chrome control (mouse release, or Enter/Space with keyboard focus).
    fn activate(&mut self, hit: ChromeHit) {
        let loading = self.browser.tabs().active().is_some_and(|t| t.loading);
        let command = match hit {
            ChromeHit::NewTab => Command::NewTab,
            ChromeHit::TabClose(id) => Command::CloseTab(id),
            ChromeHit::Back => Command::Back,
            ChromeHit::Forward => Command::Forward,
            ChromeHit::Reload if loading => Command::Stop,
            ChromeHit::Reload => Command::Reload {
                bypass_cache: false,
            },
            ChromeHit::Menu => Command::OpenMenu,
            ChromeHit::Star => Command::ToggleBookmark,
            ChromeHit::Zoom => Command::ZoomReset,
            ChromeHit::Site => {
                self.toggle_site_info();
                return;
            }
            ChromeHit::Downloads => Command::ToggleDownloads,
            ChromeHit::Address => {
                self.start_editing();
                return;
            }
            ChromeHit::BarItem(_) | ChromeHit::BarOverflow | ChromeHit::BarOther => {
                self.activate_bar(hit);
                return;
            }
            ChromeHit::Tab(_) | ChromeHit::Caption(_) => return,
        };
        self.execute(command);
    }

    // ---- Keyboard focus in the toolbar ---------------------------------------------------

    /// Tab order of the toolbar, skipping disabled buttons.
    fn focus_order(&self) -> Vec<ChromeHit> {
        [
            ChromeHit::Back,
            ChromeHit::Forward,
            ChromeHit::Reload,
            ChromeHit::Site,
            ChromeHit::Address,
            ChromeHit::Zoom,
            ChromeHit::Star,
            ChromeHit::Downloads,
            ChromeHit::Menu,
        ]
        .into_iter()
        .filter(|&h| self.is_enabled(h))
        .collect()
    }

    /// Gives a toolbar control keyboard focus: the address field itself, or a button (drawn with
    /// a focus ring while the main window holds Win32 focus).
    fn focus_chrome(&mut self, hit: ChromeHit) {
        if hit == ChromeHit::Address {
            self.set_key_focus(None);
            self.start_editing();
        } else {
            self.set_key_focus(Some(hit));
            platform::window::focus(self.hwnd);
        }
    }

    fn set_key_focus(&mut self, focus: Option<ChromeHit>) {
        if self.key_focus != focus {
            self.key_focus = focus;
            self.invalidate_chrome();
        }
    }

    /// Tab (`forward`) or Shift+Tab from `from`: the next toolbar control, or into the page past
    /// either end.
    fn move_focus(&mut self, from: ChromeHit, forward: bool) {
        let order = self.focus_order();
        let index = order.iter().position(|&h| h == from);
        let next = match (index, forward) {
            (Some(i), true) => order.get(i + 1),
            (Some(i), false) => i.checked_sub(1).and_then(|i| order.get(i)),
            (None, _) => None,
        };
        match next {
            Some(&hit) => self.focus_chrome(hit),
            None => {
                self.set_key_focus(None);
                self.browser.focus_page_from(forward);
            }
        }
    }

    /// Focus changed (address field, main window), handled once the app is free: show the field
    /// only while it has focus; drop the focus ring when focus moved away.
    pub fn sync_focus(&mut self) {
        let focused = self.address_bar.has_focus();
        if focused != self.editing {
            self.editing = focused;
            if !focused {
                self.close_suggestions();
                self.address_bar.set_visible(false);
                self.sync_address_bar(true);
            }
            self.invalidate_chrome();
        }
        if self.key_focus.is_some() && !platform::window::has_focus(self.hwnd) {
            self.set_key_focus(None);
        }
    }

    // ---- Address field -------------------------------------------------------------------

    fn start_editing(&mut self) {
        self.address_bar.focus_and_select_all();
        self.editing = true;
        self.invalidate_chrome();
    }

    /// Shows the active tab's URL in the field. Unless `force`, never overwrites typing.
    fn sync_address_bar(&self, force: bool) {
        if !force && self.address_bar.has_focus() {
            return;
        }
        let text = self.browser.tabs().active().map_or("", |t| t.display_url());
        self.address_bar.set_text(text);
    }

    // ---- Window actions ------------------------------------------------------------------

    fn queue(&mut self, action: WindowAction) {
        self.window_actions.push(action);
        platform::window::post(self.hwnd, message_loop::WM_APP_WINDOW_ACTIONS);
    }

    /// Developer commands for benchmarks and tests, posted as `WM_APP_DEV` when Drift runs with
    /// `DRIFT_DEV_COMMANDS=1` (which also pauses the automatic policy): 1 = sleep every background tab, 2 = discard them, 3 = activate the
    /// tab at index `arg`, 4 = reduce memory of every background tab, 5 = resume the automatic
    /// policy (to compare default behaviour after a controlled setup).
    pub fn on_dev_command(&mut self, op: usize, arg: isize) {
        info!(op, arg, "developer command");
        match op {
            1 => self.browser.apply_to_background(TabAction::Suspend),
            2 => self.browser.apply_to_background(TabAction::Discard),
            3 => self
                .browser
                .execute(Command::SelectTab(arg.max(0) as usize)),
            4 => self.browser.apply_to_background(TabAction::ReduceMemory),
            5 => self.policy_paused = false,
            // Crash handling checks (ADR 0019).
            6 => panic!("developer command: forced panic"),
            7 => platform::crash::dev_raise_exception(),
            _ => return,
        }
        self.apply_effects();
    }

    pub fn take_window_actions(&mut self) -> Vec<WindowAction> {
        std::mem::take(&mut self.window_actions)
    }

    /// An entry of `menu` was chosen.
    pub fn on_menu_command(&mut self, menu: &Menu, id: u32) {
        if let Some(command) = menu.command(id) {
            self.execute(command);
        }
    }

    /// Right-click on a tab: its context menu at the cursor.
    pub fn on_right_up(&mut self, x: i32, y: i32) {
        if let Some(ChromeHit::Tab(id) | ChromeHit::TabClose(id)) = self.chrome_hit(x, y)
            && let Some(menu) = self.tab_menu(id)
        {
            self.queue(WindowAction::Menu {
                menu,
                anchor: (x, y),
                right_align: false,
            });
            return;
        }
        self.bar_context_menu(x, y);
    }

    fn tab_menu(&self, id: TabId) -> Option<Menu> {
        let tabs = self.browser.tabs();
        let tab = tabs.get(id)?;
        let index = tabs.index_of(id)?;
        let is_active = tabs.active_id() == Some(id);
        let can_sleep = !is_active && matches!(tab.lifecycle, Lifecycle::Background { .. });
        Some(
            Menu::default()
                .item("Reload", Command::ReloadTab(id), tab.lifecycle.has_view())
                .item(
                    if tab.pinned { "Unpin tab" } else { "Pin tab" },
                    Command::TogglePin(id),
                    true,
                )
                .item("Duplicate", Command::DuplicateTab(id), true)
                .item(
                    if tab.muted {
                        "Unmute site"
                    } else {
                        "Mute site"
                    },
                    Command::ToggleMute(id),
                    true,
                )
                .item("Put tab to sleep", Command::SleepTab(id), can_sleep)
                .separator()
                .item("Close tab\tCtrl+W", Command::CloseTab(id), true)
                .item(
                    "Close other tabs",
                    Command::CloseOtherTabs(id),
                    tabs.len() > 1,
                )
                .item(
                    "Close tabs to the right",
                    Command::CloseTabsToTheRight(id),
                    index + 1 < tabs.len(),
                )
                .separator()
                .item(
                    "Reopen closed tab\tCtrl+Shift+T",
                    Command::ReopenClosedTab,
                    tabs.has_closed(),
                ),
        )
    }

    pub fn take_fullscreen(&mut self) -> Option<Restore> {
        self.page_fullscreen = false;
        self.fullscreen.take()
    }

    pub fn set_fullscreen(&mut self, restore: Restore) {
        self.fullscreen = Some(restore);
        self.set_key_focus(None);
        if self.editing {
            self.browser.focus_page();
        }
    }

    // ---- Keyboard ------------------------------------------------------------------------

    /// Handles keys before normal dispatch. Returns true if the message was consumed.
    pub fn pre_translate(&mut self, msg: &MSG) -> bool {
        if msg.message != WM_KEYDOWN && msg.message != WM_SYSKEYDOWN {
            return false;
        }
        let key = msg.wParam.0 as u32;
        let chord = platform::keyboard::chord(key);
        let in_address_bar = msg.hwnd == self.address_bar.hwnd();
        let tab = key == u32::from(VK_TAB.0) && !chord.ctrl && !chord.alt;
        if in_address_bar {
            if let Ok(key) = u16::try_from(key)
                && self.omnibox_key(key)
            {
                return true;
            }
            if key == u32::from(VK_RETURN.0) {
                let text = self.address_bar.text();
                self.execute(Command::Navigate(text));
                return true;
            }
            if key == u32::from(VK_ESCAPE.0) {
                self.sync_address_bar(true);
                self.browser.focus_page();
                return true;
            }
            if tab {
                self.move_focus(ChromeHit::Address, !chord.shift);
                return true;
            }
        }
        if msg.hwnd == self.hwnd
            && let Some(focused) = self.key_focus
        {
            let plain = !chord.ctrl && !chord.alt;
            match key {
                _ if tab => self.move_focus(focused, !chord.shift),
                k if plain && k == u32::from(VK_RIGHT.0) => self.move_focus(focused, true),
                k if plain && k == u32::from(VK_LEFT.0) => self.move_focus(focused, false),
                k if plain && (k == u32::from(VK_RETURN.0) || k == u32::from(VK_SPACE.0)) => {
                    self.activate(focused);
                }
                k if k == u32::from(VK_ESCAPE.0) => {
                    self.set_key_focus(None);
                    self.browser.focus_page();
                }
                _ => return self.shortcut(chord),
            }
            return true;
        }
        if !in_address_bar && msg.hwnd != self.hwnd {
            return false;
        }
        self.shortcut(chord)
    }

    fn shortcut(&mut self, chord: KeyChord) -> bool {
        match shortcuts::command_for(chord) {
            Some(command) => {
                self.execute(command);
                true
            }
            None => false,
        }
    }
}

/// One reading at debug level: system pressure and where the group's memory is.
fn log_sample(pressure: MemoryPressure, s: &MemorySnapshot) {
    let mb = |kind| s.group.kind(kind).ram >> 20;
    debug!(
        ?pressure,
        load_percent = s.system.load_percent,
        commit_percent = s.system.commit_percent(),
        group_ram_mb = s.group.total.ram >> 20,
        group_commit_mb = s.group.total.commit >> 20,
        processes = s.group.total.processes,
        host_mb = mb(ProcessKind::Host),
        browser_mb = mb(ProcessKind::Browser),
        renderers_mb = mb(ProcessKind::Renderer),
        gpu_mb = mb(ProcessKind::Gpu),
        sample_us = s.took.as_micros() as u64,
        "memory sample"
    );
}
