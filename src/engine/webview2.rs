//! WebView2 implementation of [`Engine`]: one shared environment, one controller per live tab.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use webview2_com::{
    AcceleratorKeyPressedEventHandler, BytesReceivedChangedEventHandler,
    CallDevToolsProtocolMethodCompletedHandler, ClearBrowsingDataCompletedHandler, CoTaskMemPWSTR,
    ContainsFullScreenElementChangedEventHandler, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    DocumentTitleChangedEventHandler, DownloadStartingEventHandler, FaviconChangedEventHandler,
    FindStartCompletedHandler, GetFaviconCompletedHandler, HistoryChangedEventHandler,
    IsDocumentPlayingAudioChangedEventHandler, Microsoft::Web::WebView2::Win32::*,
    MoveFocusRequestedEventHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    PermissionRequestedEventHandler, ProcessFailedEventHandler, SetPermissionStateCompletedHandler,
    SourceChangedEventHandler, StateChangedEventHandler, TrySuspendCompletedHandler,
    WebMessageReceivedEventHandler, ZoomFactorChangedEventHandler,
};
use windows::{
    Win32::Foundation::{E_POINTER, HWND, RECT},
    core::{BOOL, Error, HSTRING, Interface, PCWSTR, PWSTR, Result, w},
};

use super::{
    Engine, EngineError, EngineEvent, EventSink, NewWindowRequest, PermissionAnswer,
    PermissionRequest, SaveRequest,
};
use crate::{
    models::{
        ClearData, DownloadError, DownloadId, DownloadState, EngineProcess, KeyChord,
        KeyDisposition, LoadOutcome, NavError, PermissionKind, PermissionState, ProcessKind, Rect,
        TabId, Theme, TrackingPrevention, file_name, is_dangerous, origin_of, unconfirmed_path,
        url_host,
        zoom::{factor_from_percent, percent_from_factor},
    },
    platform,
};

/// Decides, synchronously, what happens to a key pressed inside web content.
pub type KeyFilter = Rc<dyn Fn(KeyChord) -> KeyDisposition>;

#[derive(Clone)]
struct View {
    controller: ICoreWebView2Controller,
    webview: ICoreWebView2,
}

/// A popup the page asked for, held open (deferred) until the app gives it a tab.
struct PendingWindow {
    args: ICoreWebView2NewWindowRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
}

impl PendingWindow {
    /// Gives up on the popup without letting WebView2 open a window of its own.
    fn cancel(self) {
        // SAFETY: UI-thread calls on a live deferred request.
        unsafe {
            let _ = self.args.SetHandled(true);
            let _ = self.deferral.Complete();
        }
    }
}

/// A permission request held open (deferred) until the user answers it.
struct PendingPermission {
    tab: TabId,
    args: ICoreWebView2PermissionRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
}

impl PendingPermission {
    fn complete(self, answer: PermissionAnswer) {
        let state = match answer {
            PermissionAnswer::Allow => COREWEBVIEW2_PERMISSION_STATE_ALLOW,
            PermissionAnswer::Block | PermissionAnswer::Dismiss => {
                COREWEBVIEW2_PERMISSION_STATE_DENY
            }
        };
        // SAFETY: UI-thread calls on a live deferred request.
        unsafe {
            // Saving needs `_3`; without it the engine saves the answer itself (its default).
            if let Ok(args3) = self
                .args
                .cast::<ICoreWebView2PermissionRequestedEventArgs3>()
            {
                let _ = args3.SetSavesInProfile(answer != PermissionAnswer::Dismiss);
            }
            if let Err(e) = self.args.SetState(state) {
                tracing::debug!(tab = ?self.tab, error = %e, "couldn't answer a permission request");
            }
            let _ = self.deferral.Complete();
        }
    }
}

/// A download held (deferred) while the user chooses where to save it.
struct PendingSave {
    tab: TabId,
    args: ICoreWebView2DownloadStartingEventArgs,
    deferral: ICoreWebView2Deferral,
}

/// State written by WebView2 callbacks. Borrows are always short and never span a COM call.
#[derive(Default)]
struct Shared {
    env: Option<ICoreWebView2Environment>,
    views: HashMap<TabId, View>,
    new_windows: HashMap<u64, PendingWindow>,
    next_request: u64,
    /// Applied to every new view; all views share one profile.
    profile: ProfileSettings,
    /// Downloads that can still be paused, resumed or cancelled, and the tab that started each.
    downloads: HashMap<DownloadId, (TabId, ICoreWebView2DownloadOperation)>,
    next_download: u64,
    /// Views of closed tabs that still have downloads: a download keeps going without its view,
    /// but its events stop, so the view is kept (hidden) until they end (ADR 0014).
    parked: HashMap<TabId, View>,
    /// Every download waits for a path from the app (ADR 0016).
    ask_where_to_save: bool,
    saves: HashMap<u64, PendingSave>,
    next_save: u64,
    /// Permission requests waiting for the user (ADR 0015).
    permissions: HashMap<u64, PendingPermission>,
    next_permission: u64,
    /// Site permissions to set in the profile once there is a view to reach it through.
    queued_permissions: Vec<(String, PermissionKind, Option<PermissionState>)>,
}

/// Maps `https://{host}/` to a local folder in every view (Drift's internal pages).
#[derive(Clone, Debug)]
pub struct VirtualHost {
    pub host: String,
    pub folder: PathBuf,
}

/// Everything a view's event handlers need.
#[derive(Clone)]
struct Context {
    sink: EventSink,
    key_filter: KeyFilter,
    shared: Rc<RefCell<Shared>>,
    hosts: Rc<[VirtualHost]>,
}

pub struct WebView2Engine {
    parent: HWND,
    ctx: Context,
    /// Views use the in-memory InPrivate profile (ADR 0018).
    in_private: bool,
}

/// The engine profile of InPrivate windows: kept in memory and dropped when its last view closes.
/// Every InPrivate window shares it, as in other browsers.
const IN_PRIVATE_PROFILE: &str = "InPrivate";

/// Version of the installed WebView2 Runtime, or `None` if it is missing.
pub fn runtime_version() -> Option<String> {
    let mut raw = PWSTR::null();
    // SAFETY: raw is a valid out-pointer; ownership of the string passes to CoTaskMemPWSTR.
    unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut raw) }.ok()?;
    if raw.is_null() {
        return None;
    }
    Some(CoTaskMemPWSTR::from(raw).to_string())
}

impl WebView2Engine {
    /// Starts creating the shared environment; completes with `Ready` or `StartFailed`.
    /// Views are created as children of `parent`, in the InPrivate profile if `in_private`.
    pub fn start(
        parent: HWND,
        user_data: &Path,
        sink: EventSink,
        key_filter: KeyFilter,
        hosts: Vec<VirtualHost>,
        in_private: bool,
    ) -> std::result::Result<Self, EngineError> {
        let shared = Rc::new(RefCell::new(Shared::default()));
        let options: ICoreWebView2EnvironmentOptions =
            CoreWebView2EnvironmentOptions::default().into();
        let (slot, events) = (shared.clone(), sink.clone());
        let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
            move |result, env: Option<ICoreWebView2Environment>| {
                match result.and_then(|()| env.ok_or_else(|| Error::from(E_POINTER))) {
                    Ok(env) => {
                        slot.borrow_mut().env = Some(env);
                        events.push(EngineEvent::Ready);
                    }
                    Err(e) => events.push(EngineEvent::StartFailed(e.message())),
                }
                Ok(())
            },
        ));
        // SAFETY: strings outlive the call; completion arrives through the UI message loop.
        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                &HSTRING::from(user_data),
                &options,
                &handler,
            )?;
        }
        Ok(Self {
            parent,
            ctx: Context {
                sink,
                key_filter,
                shared,
                hosts: hosts.into(),
            },
            in_private,
        })
    }

    fn env(&self) -> std::result::Result<ICoreWebView2Environment, EngineError> {
        self.ctx
            .shared
            .borrow()
            .env
            .clone()
            .ok_or(EngineError::NotReady)
    }

    fn view(&self, tab: TabId) -> std::result::Result<View, EngineError> {
        self.ctx
            .shared
            .borrow()
            .views
            .get(&tab)
            .cloned()
            .ok_or(EngineError::NoView(tab))
    }

    /// Changes a profile setting for views created from now on and applies it to the profile
    /// (all views share one, so setting it through any live view covers them all).
    fn update_profile(
        &mut self,
        change: impl FnOnce(&mut ProfileSettings),
    ) -> std::result::Result<(), EngineError> {
        let (profile, any) = {
            let mut shared = self.ctx.shared.borrow_mut();
            change(&mut shared.profile);
            let any = shared.views.values().next().map(|v| v.webview.clone());
            (shared.profile.clone(), any)
        };
        if let Some(webview) = any {
            apply_profile(&webview, &profile)?;
        }
        Ok(())
    }

    fn download(
        &self,
        id: DownloadId,
    ) -> std::result::Result<ICoreWebView2DownloadOperation, EngineError> {
        self.ctx
            .shared
            .borrow()
            .downloads
            .get(&id)
            .map(|(_, op)| op.clone())
            .ok_or(EngineError::UnknownDownload(id))
    }
}

impl Engine for WebView2Engine {
    fn create_view(&mut self, tab: TabId, bounds: Rect) -> std::result::Result<(), EngineError> {
        let env = self.env()?;
        self.create_controller(&env, tab, bounds, None)
    }

    fn adopt_new_window(
        &mut self,
        request: NewWindowRequest,
        tab: TabId,
        bounds: Rect,
    ) -> std::result::Result<(), EngineError> {
        let pending = self.ctx.shared.borrow_mut().new_windows.remove(&request.0);
        let pending = pending.ok_or(EngineError::UnknownRequest)?;
        match self.env() {
            Ok(env) => self.create_controller(&env, tab, bounds, Some(pending)),
            Err(e) => {
                pending.cancel();
                Err(e)
            }
        }
    }

    fn destroy_view(&mut self, tab: TabId) {
        // Release the borrow before calling into WebView2 (ADR 0003).
        let (view, requests) = {
            let mut shared = self.ctx.shared.borrow_mut();
            let ids: Vec<u64> = shared
                .permissions
                .iter()
                .filter(|(_, p)| p.tab == tab)
                .map(|(&id, _)| id)
                .collect();
            let requests: Vec<PendingPermission> = ids
                .iter()
                .filter_map(|id| shared.permissions.remove(id))
                .collect();
            let view = shared.views.remove(&tab);
            let view = match view {
                Some(view) if shared.downloads.values().any(|(t, _)| *t == tab) => {
                    shared.parked.insert(tab, view.clone());
                    tracing::debug!(?tab, "view kept for its downloads");
                    // Already hidden: the app hides a tab's view before closing it.
                    None
                }
                view => view,
            };
            (view, requests)
        };
        for request in requests {
            request.complete(PermissionAnswer::Dismiss);
        }
        if let Some(view) = view {
            close_controller(tab, &view);
        }
    }

    fn set_visible(&mut self, tab: TabId, visible: bool) -> std::result::Result<(), EngineError> {
        let view = self.view(tab)?;
        // SAFETY: UI-thread call on a live controller.
        unsafe { view.controller.SetIsVisible(visible)? };
        Ok(())
    }

    fn navigate(&mut self, tab: TabId, url: &str) -> std::result::Result<(), EngineError> {
        let view = self.view(tab)?;
        // SAFETY: UI-thread call on a live webview.
        unsafe { view.webview.Navigate(&HSTRING::from(url))? };
        Ok(())
    }

    fn show_html(&mut self, tab: TabId, html: &str) -> std::result::Result<(), EngineError> {
        let view = self.view(tab)?;
        // SAFETY: UI-thread call on a live webview.
        unsafe { view.webview.NavigateToString(&HSTRING::from(html))? };
        Ok(())
    }

    fn go_back(&mut self, tab: TabId) -> std::result::Result<(), EngineError> {
        let view = self.view(tab)?;
        // SAFETY: UI-thread call on a live webview; a no-op without history.
        unsafe { view.webview.GoBack()? };
        Ok(())
    }

    fn go_forward(&mut self, tab: TabId) -> std::result::Result<(), EngineError> {
        let view = self.view(tab)?;
        // SAFETY: UI-thread call on a live webview; a no-op without history.
        unsafe { view.webview.GoForward()? };
        Ok(())
    }

    fn reload(&mut self, tab: TabId, bypass_cache: bool) -> std::result::Result<(), EngineError> {
        let view = self.view(tab)?;
        // SAFETY: UI-thread calls on a live webview.
        unsafe {
            if bypass_cache {
                let done =
                    CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
                view.webview.CallDevToolsProtocolMethod(
                    w!("Page.reload"),
                    w!(r#"{"ignoreCache":true}"#),
                    &done,
                )?;
            } else {
                view.webview.Reload()?;
            }
        }
        Ok(())
    }

    fn stop(&mut self, tab: TabId) -> std::result::Result<(), EngineError> {
        let view = self.view(tab)?;
        // SAFETY: UI-thread call on a live webview.
        unsafe { view.webview.Stop()? };
        Ok(())
    }

    fn set_bounds(&mut self, tab: TabId, bounds: Rect) -> std::result::Result<(), EngineError> {
        let view = self.view(tab)?;
        // SAFETY: UI-thread call on a live controller.
        unsafe { view.controller.SetBounds(to_rect(bounds))? };
        Ok(())
    }

    fn focus(&mut self, tab: TabId) -> std::result::Result<(), EngineError> {
        let view = self.view(tab)?;
        // SAFETY: UI-thread call on a live controller.
        unsafe {
            view.controller
                .MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)?;
        }
        Ok(())
    }

    fn focus_from(&mut self, tab: TabId, forward: bool) -> std::result::Result<(), EngineError> {
        let view = self.view(tab)?;
        let reason = if forward {
            COREWEBVIEW2_MOVE_FOCUS_REASON_NEXT
        } else {
            COREWEBVIEW2_MOVE_FOCUS_REASON_PREVIOUS
        };
        // SAFETY: UI-thread call on a live controller.
        unsafe { view.controller.MoveFocus(reason)? };
        Ok(())
    }

    fn set_low_memory(&mut self, tab: TabId, low: bool) -> std::result::Result<(), EngineError> {
        let webview: ICoreWebView2_19 = self.view(tab)?.webview.cast()?;
        let level = if low {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
        } else {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
        };
        // SAFETY: UI-thread call on a live webview.
        unsafe { webview.SetMemoryUsageTargetLevel(level)? };
        Ok(())
    }

    fn try_suspend(&mut self, tab: TabId) -> std::result::Result<(), EngineError> {
        let webview: ICoreWebView2_3 = self.view(tab)?.webview.cast()?;
        let sink = self.ctx.sink.clone();
        let handler = TrySuspendCompletedHandler::create(Box::new(move |result, suspended| {
            sink.push(EngineEvent::SuspendCompleted {
                tab,
                suspended: result.is_ok() && suspended,
            });
            Ok(())
        }));
        // SAFETY: UI-thread call; the dispatcher only suspends hidden views, as TrySuspend requires.
        unsafe { webview.TrySuspend(&handler)? };
        Ok(())
    }

    fn resume(&mut self, tab: TabId) -> std::result::Result<(), EngineError> {
        let webview: ICoreWebView2_3 = self.view(tab)?.webview.cast()?;
        // SAFETY: UI-thread call on a live webview; a no-op unless suspended.
        unsafe { webview.Resume()? };
        Ok(())
    }

    fn set_muted(&mut self, tab: TabId, muted: bool) -> std::result::Result<(), EngineError> {
        let webview: ICoreWebView2_8 = self.view(tab)?.webview.cast()?;
        // SAFETY: UI-thread call on a live webview.
        unsafe { webview.SetIsMuted(muted)? };
        Ok(())
    }

    fn set_zoom(&mut self, tab: TabId, percent: u16) -> std::result::Result<(), EngineError> {
        let controller = self.view(tab)?.controller;
        // SAFETY: UI-thread call on a live controller. The dispatcher records the zoom itself:
        // ZoomFactorChanged isn't reliably raised for zoom set here (ADR 0012).
        unsafe { controller.SetZoomFactor(factor_from_percent(percent))? };
        Ok(())
    }

    fn find(&mut self, tab: TabId) -> std::result::Result<(), EngineError> {
        let webview: ICoreWebView2_28 = self.view(tab)?.webview.cast()?;
        let env: ICoreWebView2Environment15 = self.env()?.cast()?;
        // SAFETY: UI-thread calls on a live webview. The engine's own find bar is shown (not
        // suppressed); it takes the text and handles Enter, F3 and Esc itself.
        unsafe {
            let options = env.CreateFindOptions()?;
            options.SetSuppressDefaultFindDialog(false)?;
            options.SetShouldHighlightAllMatches(true)?;
            let handler = FindStartCompletedHandler::create(Box::new(move |result| {
                if let Err(e) = result {
                    tracing::debug!(error = %e, ?tab, "find didn't start");
                }
                Ok(())
            }));
            webview.Find()?.Start(&options, &handler)?;
        }
        Ok(())
    }

    fn print(&mut self, tab: TabId) -> std::result::Result<(), EngineError> {
        let webview: ICoreWebView2_16 = self.view(tab)?.webview.cast()?;
        // SAFETY: UI-thread call on a live webview; the preview is the engine's own window.
        unsafe { webview.ShowPrintUI(COREWEBVIEW2_PRINT_DIALOG_KIND_BROWSER)? };
        Ok(())
    }

    fn pause_download(&mut self, id: DownloadId) -> std::result::Result<(), EngineError> {
        let op = self.download(id)?;
        // SAFETY: UI-thread call on a live download operation; StateChanged reports the pause.
        unsafe { op.Pause()? };
        Ok(())
    }

    fn resume_download(&mut self, id: DownloadId) -> std::result::Result<(), EngineError> {
        let op = self.download(id)?;
        // SAFETY: as above.
        unsafe { op.Resume()? };
        Ok(())
    }

    fn cancel_download(&mut self, id: DownloadId) -> std::result::Result<(), EngineError> {
        let op = self.download(id)?;
        // SAFETY: as above.
        unsafe { op.Cancel()? };
        Ok(())
    }

    fn set_tracking_prevention(
        &mut self,
        level: TrackingPrevention,
    ) -> std::result::Result<(), EngineError> {
        self.update_profile(|p| p.tracking_prevention = level)
    }

    fn clear_browsing_data(
        &mut self,
        what: ClearData,
        since: Option<i64>,
    ) -> std::result::Result<(), EngineError> {
        let webview = self
            .ctx
            .shared
            .borrow()
            .views
            .values()
            .next()
            .map(|v| v.webview.clone())
            .ok_or(EngineError::NotReady)?;
        let mut kinds = COREWEBVIEW2_BROWSING_DATA_KINDS(0);
        for (on, kind) in [
            (
                what.history,
                COREWEBVIEW2_BROWSING_DATA_KINDS_BROWSING_HISTORY,
            ),
            (what.cookies, COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE),
            (what.cache, COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE),
            (
                what.downloads,
                COREWEBVIEW2_BROWSING_DATA_KINDS_DOWNLOAD_HISTORY,
            ),
        ] {
            if on {
                kinds.0 |= kind.0;
            }
        }
        let sink = self.ctx.sink.clone();
        let done = ClearBrowsingDataCompletedHandler::create(Box::new(move |result| {
            if let Err(e) = &result {
                tracing::warn!(error = %e, "clearing browsing data failed");
            }
            sink.push(EngineEvent::BrowsingDataCleared { ok: result.is_ok() });
            Ok(())
        }));
        // SAFETY: UI-thread calls on a live webview and its profile; completion arrives through
        // the message loop.
        unsafe {
            let profile = webview
                .cast::<ICoreWebView2_13>()?
                .Profile()?
                .cast::<ICoreWebView2Profile2>()?;
            match since {
                Some(since) => {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0.0, |d| d.as_secs_f64());
                    profile.ClearBrowsingDataInTimeRange(
                        kinds,
                        since as f64 / 1000.0,
                        now + 60.0,
                        &done,
                    )?;
                }
                None => profile.ClearBrowsingData(kinds, &done)?,
            }
        }
        Ok(())
    }

    fn set_ask_where_to_save(&mut self, ask: bool) {
        self.ctx.shared.borrow_mut().ask_where_to_save = ask;
    }

    fn finish_save_as(&mut self, request: SaveRequest, path: Option<&Path>) {
        let Some(save) = self.ctx.shared.borrow_mut().saves.remove(&request.0) else {
            tracing::debug!(?request, "download to save is already gone");
            return;
        };
        // SAFETY: UI-thread calls on a live deferred download; no state borrow is held.
        let result = unsafe {
            match path {
                Some(path) => save
                    .args
                    .SetResultFilePath(&HSTRING::from(path))
                    .and_then(|()| start_download(save.tab, &save.args, &self.ctx)),
                None => save.args.SetCancel(true),
            }
        };
        if let Err(e) = result {
            tracing::warn!(error = %e, "couldn't start the download");
        }
        // SAFETY: as above; completing lets the engine go on with the download (or drop it).
        let _ = unsafe { save.deferral.Complete() };
    }

    fn answer_permission(&mut self, request: PermissionRequest, answer: PermissionAnswer) {
        let pending = self.ctx.shared.borrow_mut().permissions.remove(&request.0);
        match pending {
            Some(pending) => pending.complete(answer),
            None => tracing::debug!(?request, "permission request already gone"),
        }
    }

    fn set_site_permission(
        &mut self,
        origin: &str,
        kind: PermissionKind,
        state: Option<PermissionState>,
    ) {
        let any = {
            let mut shared = self.ctx.shared.borrow_mut();
            let any = shared.views.values().next().map(|v| v.webview.clone());
            if any.is_none() {
                shared
                    .queued_permissions
                    .push((origin.to_owned(), kind, state));
            }
            any
        };
        if let Some(webview) = any
            && let Err(e) = set_profile_permission(&webview, origin, kind, state)
        {
            tracing::warn!(error = %e, "couldn't set a site permission in the profile");
        }
    }

    fn set_color_scheme(&mut self, theme: Theme) -> std::result::Result<(), EngineError> {
        self.update_profile(|p| p.color_scheme = theme)
    }

    fn set_download_folder(&mut self, folder: &Path) -> std::result::Result<(), EngineError> {
        self.update_profile(|p| p.download_folder = Some(folder.to_owned()))
    }

    fn post_json(
        &mut self,
        tab: TabId,
        expected_url: &str,
        json: &str,
    ) -> std::result::Result<bool, EngineError> {
        let view = self.view(tab)?;
        // SAFETY: UI-thread calls on a live webview; the message is delivered asynchronously.
        unsafe {
            let source = take_string(|p| view.webview.Source(p))?;
            if source != expected_url {
                return Ok(false);
            }
            view.webview.PostWebMessageAsJson(&HSTRING::from(json))?;
        }
        Ok(true)
    }

    fn parent_window_moved(&mut self) {
        let views: Vec<View> = self.ctx.shared.borrow().views.values().cloned().collect();
        for view in views {
            // SAFETY: UI-thread call on a live controller.
            let _ = unsafe { view.controller.NotifyParentWindowPositionChanged() };
        }
    }

    fn close_all(&mut self) {
        let (views, windows, requests): (Vec<View>, Vec<PendingWindow>, Vec<PendingPermission>) = {
            let mut shared = self.ctx.shared.borrow_mut();
            shared.env = None;
            shared.downloads.clear();
            let parked: Vec<View> = shared.parked.drain().map(|(_, v)| v).collect();
            (
                shared.views.drain().map(|(_, v)| v).chain(parked).collect(),
                shared.new_windows.drain().map(|(_, w)| w).collect(),
                shared.permissions.drain().map(|(_, p)| p).collect(),
            )
        };
        for window in windows {
            window.cancel();
        }
        for request in requests {
            request.complete(PermissionAnswer::Dismiss);
        }
        let saves: Vec<PendingSave> = self
            .ctx
            .shared
            .borrow_mut()
            .saves
            .drain()
            .map(|(_, s)| s)
            .collect();
        for save in saves {
            // SAFETY: UI-thread calls on a live deferred download.
            unsafe {
                let _ = save.args.SetCancel(true);
                let _ = save.deferral.Complete();
            }
        }
        for view in views {
            // SAFETY: UI-thread call; the controller is dropped right after.
            if let Err(e) = unsafe { view.controller.Close() } {
                tracing::debug!(error = %e, "closing controller failed (already gone?)");
            }
        }
    }

    fn processes(&self) -> Vec<EngineProcess> {
        let Ok(env) = self.env() else {
            return Vec::new();
        };
        match process_infos(&env) {
            Ok(processes) => processes,
            Err(e) => {
                tracing::debug!(error = %e, "reading the engine's processes failed");
                Vec::new()
            }
        }
    }
}

/// The environment's processes (`ICoreWebView2Environment8::GetProcessInfos`, runtime 1.0.1108+).
fn process_infos(env: &ICoreWebView2Environment) -> Result<Vec<EngineProcess>> {
    let env8: ICoreWebView2Environment8 = env.cast()?;
    let mut count = 0u32;
    // SAFETY: UI-thread calls on a live environment; out-pointers are valid locals.
    let infos = unsafe {
        let infos = env8.GetProcessInfos()?;
        infos.Count(&mut count)?;
        infos
    };
    let mut processes = Vec::with_capacity(count as usize);
    for index in 0..count {
        let (mut pid, mut kind) = (0i32, COREWEBVIEW2_PROCESS_KIND::default());
        // SAFETY: index < Count; out-pointers are valid locals.
        unsafe {
            let info = infos.GetValueAtIndex(index)?;
            info.ProcessId(&mut pid)?;
            info.Kind(&mut kind)?;
        }
        let Ok(pid) = u32::try_from(pid) else {
            continue;
        };
        processes.push(EngineProcess {
            pid,
            kind: process_kind(kind),
        });
    }
    Ok(processes)
}

fn process_kind(kind: COREWEBVIEW2_PROCESS_KIND) -> ProcessKind {
    match kind {
        COREWEBVIEW2_PROCESS_KIND_BROWSER => ProcessKind::Browser,
        COREWEBVIEW2_PROCESS_KIND_RENDERER => ProcessKind::Renderer,
        COREWEBVIEW2_PROCESS_KIND_GPU => ProcessKind::Gpu,
        COREWEBVIEW2_PROCESS_KIND_UTILITY => ProcessKind::Utility,
        _ => ProcessKind::Other,
    }
}

impl WebView2Engine {
    /// Creates a hidden view for `tab`. For a popup, the new view becomes the page's new window,
    /// so `window.opener` keeps working.
    fn create_controller(
        &self,
        env: &ICoreWebView2Environment,
        tab: TabId,
        bounds: Rect,
        popup: Option<PendingWindow>,
    ) -> std::result::Result<(), EngineError> {
        let ctx = self.ctx.clone();
        let popup = Rc::new(RefCell::new(popup));
        let pending = popup.clone();
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |result, controller: Option<ICoreWebView2Controller>| {
                let attached = result
                    .and_then(|()| controller.ok_or_else(|| Error::from(E_POINTER)))
                    .and_then(|c| attach(tab, c, bounds, &ctx));
                let popup = pending.borrow_mut().take();
                match attached {
                    Ok(view) => {
                        if let Some(popup) = popup {
                            // SAFETY: UI-thread calls; the new webview has not navigated yet.
                            unsafe {
                                if let Err(e) = popup.args.SetNewWindow(&view.webview) {
                                    tracing::warn!(error = %e, ?tab, "couldn't attach popup");
                                }
                                let _ = popup.deferral.Complete();
                            }
                        }
                        ctx.shared.borrow_mut().views.insert(tab, view);
                        ctx.sink.push(EngineEvent::ViewReady(tab));
                    }
                    Err(e) => {
                        if let Some(popup) = popup {
                            popup.cancel();
                        }
                        ctx.sink.push(EngineEvent::ViewFailed {
                            tab,
                            message: e.message(),
                        });
                    }
                }
                Ok(())
            },
        ));
        // SAFETY: UI-thread calls; completion arrives through the message loop.
        let created = unsafe {
            if self.in_private {
                env.cast::<ICoreWebView2Environment10>().and_then(|env| {
                    let options = env.CreateCoreWebView2ControllerOptions()?;
                    options.SetProfileName(&HSTRING::from(IN_PRIVATE_PROFILE))?;
                    options.SetIsInPrivateModeEnabled(true)?;
                    env.CreateCoreWebView2ControllerWithOptions(self.parent, &options, &handler)
                })
            } else {
                env.CreateCoreWebView2Controller(self.parent, &handler)
            }
        };
        if let Err(e) = created {
            let popup = popup.borrow_mut().take();
            if let Some(popup) = popup {
                popup.cancel();
            }
            return Err(e.into());
        }
        Ok(())
    }
}

impl Drop for WebView2Engine {
    fn drop(&mut self) {
        self.close_all();
    }
}

fn to_rect(r: Rect) -> RECT {
    RECT {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    }
}

fn close_controller(tab: TabId, view: &View) {
    // SAFETY: UI-thread call; the caller drops the view right after.
    if let Err(e) = unsafe { view.controller.Close() } {
        tracing::debug!(error = %e, ?tab, "closing controller failed (already gone?)");
    }
}

/// Progress is reported at most this often per download.
const DOWNLOAD_PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// Takes over a download the page started: the engine's own download UI stays hidden. With "ask
/// where to save" the download waits for the app's `finish_save_as` (ADR 0016); otherwise it
/// starts at once.
fn on_download_starting(
    tab: TabId,
    args: ICoreWebView2DownloadStartingEventArgs,
    ctx: &Context,
) -> Result<()> {
    // SAFETY: UI-thread calls on the event's arguments inside the event handler. No state
    // borrow is held across them (ADR 0003).
    unsafe {
        args.SetHandled(true)?;
        if !ctx.shared.borrow().ask_where_to_save {
            return start_download(tab, &args, ctx);
        }
        let path = take_string(|p| args.ResultFilePath(p))?;
        let deferral = args.GetDeferral()?;
        let id = {
            let mut shared = ctx.shared.borrow_mut();
            shared.next_save += 1;
            let id = shared.next_save;
            shared.saves.insert(
                id,
                PendingSave {
                    tab,
                    args,
                    deferral,
                },
            );
            id
        };
        ctx.sink.push(EngineEvent::SaveAsRequested {
            tab,
            request: SaveRequest(id),
            path,
        });
    }
    Ok(())
}

/// Reports a download to the app and follows its progress and state (ADR 0014). A file type
/// that can run code is saved under a temporary name until the user keeps it (ADR 0016).
fn start_download(
    tab: TabId,
    args: &ICoreWebView2DownloadStartingEventArgs,
    ctx: &Context,
) -> Result<()> {
    // SAFETY: UI-thread calls on the event's arguments and their download operation, while the
    // event (or its deferral) is live. No state borrow is held across them (ADR 0003).
    unsafe {
        let op = args.DownloadOperation()?;
        let url = take_string(|p| op.Uri(p))?;
        let mut path = take_string(|p| args.ResultFilePath(p))?;
        let mut keep_as = None;
        if is_dangerous(file_name(&path)) {
            let seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64);
            let temporary = unconfirmed_path(&path, seed);
            args.SetResultFilePath(&HSTRING::from(temporary.as_str()))?;
            keep_as = Some(std::mem::replace(&mut path, temporary));
        }
        let mime = take_string(|p| op.MimeType(p))?;
        let mut total = 0i64;
        op.TotalBytesToReceive(&mut total)?;
        let id = {
            let mut shared = ctx.shared.borrow_mut();
            shared.next_download += 1;
            let id = DownloadId(shared.next_download);
            shared.downloads.insert(id, (tab, op.clone()));
            id
        };
        let mut token = 0i64;
        let (s, last) = (ctx.sink.clone(), Rc::new(Cell::new(None::<Instant>)));
        op.add_BytesReceivedChanged(
            &BytesReceivedChangedEventHandler::create(Box::new(move |sender, _| {
                let Some(op) = sender else { return Ok(()) };
                let now = Instant::now();
                if last
                    .get()
                    .is_some_and(|t| now.duration_since(t) < DOWNLOAD_PROGRESS_EVERY)
                {
                    return Ok(());
                }
                last.set(Some(now));
                let (mut received, mut total) = (0i64, 0i64);
                op.BytesReceived(&mut received)?;
                op.TotalBytesToReceive(&mut total)?;
                s.push(EngineEvent::DownloadProgress {
                    id,
                    received: u64::try_from(received).unwrap_or(0),
                    total: u64::try_from(total).ok().filter(|&t| t > 0),
                });
                Ok(())
            })),
            &mut token,
        )?;
        let (s, shared) = (ctx.sink.clone(), ctx.shared.clone());
        op.add_StateChanged(
            &StateChangedEventHandler::create(Box::new(move |sender, _| {
                let Some(op) = sender else { return Ok(()) };
                let (mut state, mut reason) = (
                    COREWEBVIEW2_DOWNLOAD_STATE::default(),
                    COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON::default(),
                );
                let (mut received, mut can_resume) = (0i64, BOOL::default());
                op.State(&mut state)?;
                op.InterruptReason(&mut reason)?;
                op.BytesReceived(&mut received)?;
                op.CanResume(&mut can_resume)?;
                let (state, error) = download_state(state, reason);
                // A closed tab's download that failed can't be resumed: its view goes now.
                let ended = match state {
                    DownloadState::Completed | DownloadState::Cancelled => true,
                    DownloadState::Failed => shared.borrow().parked.contains_key(&tab),
                    DownloadState::InProgress | DownloadState::Paused => false,
                };
                let unparked = if ended {
                    let mut shared = shared.borrow_mut();
                    shared.downloads.remove(&id);
                    let more = shared.downloads.values().any(|(t, _)| *t == tab);
                    if more {
                        None
                    } else {
                        shared.parked.remove(&tab)
                    }
                } else {
                    None
                };
                s.push(EngineEvent::DownloadChanged {
                    id,
                    state,
                    error,
                    can_resume: can_resume.as_bool() && !ended,
                    received: u64::try_from(received).unwrap_or(0),
                });
                if let Some(view) = unparked {
                    close_controller(tab, &view);
                }
                Ok(())
            })),
            &mut token,
        )?;
        ctx.sink.push(EngineEvent::DownloadStarted {
            tab,
            id,
            url,
            path,
            keep_as,
            mime,
            total: u64::try_from(total).ok().filter(|&t| t > 0),
        });
    }
    Ok(())
}

fn download_state(
    state: COREWEBVIEW2_DOWNLOAD_STATE,
    reason: COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON,
) -> (DownloadState, Option<DownloadError>) {
    match state {
        COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS => (DownloadState::InProgress, None),
        COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED => (DownloadState::Completed, None),
        _ => match reason {
            COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_PAUSED => (DownloadState::Paused, None),
            COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_CANCELED => {
                (DownloadState::Cancelled, None)
            }
            reason => (DownloadState::Failed, Some(download_error(reason))),
        },
    }
}

fn download_error(reason: COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON) -> DownloadError {
    match reason {
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_FAILED
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_TIMEOUT
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_DISCONNECTED
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_SERVER_DOWN
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_NETWORK_INVALID_REQUEST => DownloadError::Network,
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_FAILED
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_NO_RANGE
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_BAD_CONTENT
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_UNAUTHORIZED
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_CERTIFICATE_PROBLEM
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_FORBIDDEN
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_UNEXPECTED_RESPONSE
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_CONTENT_LENGTH_MISMATCH
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_SERVER_CROSS_ORIGIN_REDIRECT => {
            DownloadError::Server
        }
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_NO_SPACE => DownloadError::NoSpace,
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_MALICIOUS
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_BLOCKED_BY_POLICY
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_SECURITY_CHECK_FAILED => {
            DownloadError::Blocked
        }
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_FAILED
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_ACCESS_DENIED
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_NAME_TOO_LONG
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_TOO_LARGE
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_TOO_SHORT
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_HASH_MISMATCH
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_FILE_TRANSIENT_ERROR => DownloadError::File,
        COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_USER_SHUTDOWN
        | COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON_DOWNLOAD_PROCESS_CRASHED => {
            DownloadError::Shutdown
        }
        _ => DownloadError::Other,
    }
}

/// Reads a COM-allocated string out-parameter.
///
/// # Safety
/// `get` must be a WebView2 getter that writes a CoTaskMem-allocated string (or null).
unsafe fn take_string(get: impl FnOnce(*mut PWSTR) -> Result<()>) -> Result<String> {
    let mut raw = PWSTR::null();
    get(&mut raw)?;
    Ok(CoTaskMemPWSTR::from(raw).to_string())
}

/// Settings of the one profile all views share.
#[derive(Clone, Debug, Default)]
struct ProfileSettings {
    color_scheme: Theme,
    tracking_prevention: TrackingPrevention,
    /// `None` until the app sets it: the engine's default (the Windows Downloads folder).
    download_folder: Option<PathBuf>,
}

/// Applies Drift's profile settings. Needs `ICoreWebView2_13`.
fn apply_profile(webview: &ICoreWebView2, settings: &ProfileSettings) -> Result<()> {
    let scheme = match settings.color_scheme {
        Theme::System => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO,
        Theme::Light => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
        Theme::Dark => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK,
    };
    let webview: ICoreWebView2_13 = webview.cast()?;
    // SAFETY: UI-thread calls on a live webview and its profile.
    unsafe {
        let profile = webview.Profile()?;
        profile.SetPreferredColorScheme(scheme)?;
        if let Some(folder) = &settings.download_folder {
            profile.SetDefaultDownloadFolderPath(&HSTRING::from(folder.as_path()))?;
        }
        // Needs `ICoreWebView2Profile3`; older runtimes keep the engine's default (balanced).
        match profile.cast::<ICoreWebView2Profile3>() {
            Ok(profile3) => profile3.SetPreferredTrackingPreventionLevel(
                match settings.tracking_prevention {
                    TrackingPrevention::Off => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_NONE,
                    TrackingPrevention::Basic => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BASIC,
                    TrackingPrevention::Balanced => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED,
                    TrackingPrevention::Strict => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT,
                },
            )?,
            Err(e) => tracing::warn!(error = %e, "no tracking prevention level (runtime too old)"),
        }
    }
    Ok(())
}

fn permission_kind(kind: COREWEBVIEW2_PERMISSION_KIND) -> Option<PermissionKind> {
    Some(match kind {
        COREWEBVIEW2_PERMISSION_KIND_CAMERA => PermissionKind::Camera,
        COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => PermissionKind::Microphone,
        COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => PermissionKind::Location,
        COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => PermissionKind::Notifications,
        COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ => PermissionKind::ClipboardRead,
        COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS => {
            PermissionKind::MultipleDownloads
        }
        COREWEBVIEW2_PERMISSION_KIND_OTHER_SENSORS => PermissionKind::Sensors,
        COREWEBVIEW2_PERMISSION_KIND_FILE_READ_WRITE => PermissionKind::FileEditing,
        COREWEBVIEW2_PERMISSION_KIND_LOCAL_FONTS => PermissionKind::LocalFonts,
        COREWEBVIEW2_PERMISSION_KIND_MIDI_SYSTEM_EXCLUSIVE_MESSAGES => PermissionKind::Midi,
        COREWEBVIEW2_PERMISSION_KIND_WINDOW_MANAGEMENT => PermissionKind::WindowManagement,
        COREWEBVIEW2_PERMISSION_KIND_AUTOPLAY => PermissionKind::Autoplay,
        _ => return None,
    })
}

fn engine_permission_kind(kind: PermissionKind) -> COREWEBVIEW2_PERMISSION_KIND {
    match kind {
        PermissionKind::Camera => COREWEBVIEW2_PERMISSION_KIND_CAMERA,
        PermissionKind::Microphone => COREWEBVIEW2_PERMISSION_KIND_MICROPHONE,
        PermissionKind::Location => COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION,
        PermissionKind::Notifications => COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS,
        PermissionKind::ClipboardRead => COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ,
        PermissionKind::MultipleDownloads => {
            COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS
        }
        PermissionKind::Sensors => COREWEBVIEW2_PERMISSION_KIND_OTHER_SENSORS,
        PermissionKind::FileEditing => COREWEBVIEW2_PERMISSION_KIND_FILE_READ_WRITE,
        PermissionKind::LocalFonts => COREWEBVIEW2_PERMISSION_KIND_LOCAL_FONTS,
        PermissionKind::Midi => COREWEBVIEW2_PERMISSION_KIND_MIDI_SYSTEM_EXCLUSIVE_MESSAGES,
        PermissionKind::WindowManagement => COREWEBVIEW2_PERMISSION_KIND_WINDOW_MANAGEMENT,
        PermissionKind::Autoplay => COREWEBVIEW2_PERMISSION_KIND_AUTOPLAY,
    }
}

/// Sets a site's permission in the shared profile. Needs `ICoreWebView2Profile4`.
fn set_profile_permission(
    webview: &ICoreWebView2,
    origin: &str,
    kind: PermissionKind,
    state: Option<PermissionState>,
) -> Result<()> {
    let state = match state {
        Some(PermissionState::Allow) => COREWEBVIEW2_PERMISSION_STATE_ALLOW,
        Some(PermissionState::Block) => COREWEBVIEW2_PERMISSION_STATE_DENY,
        None => COREWEBVIEW2_PERMISSION_STATE_DEFAULT,
    };
    let done = SetPermissionStateCompletedHandler::create(Box::new(|result| {
        if let Err(e) = result {
            tracing::warn!(error = %e, "the profile refused a site permission");
        }
        Ok(())
    }));
    // SAFETY: UI-thread calls on a live webview and its profile; the string outlives the call.
    unsafe {
        let profile = webview
            .cast::<ICoreWebView2_13>()?
            .Profile()?
            .cast::<ICoreWebView2Profile4>()?;
        profile.SetPermissionState(
            engine_permission_kind(kind),
            &HSTRING::from(origin),
            state,
            &done,
        )
    }
}

/// Holds a page's permission request for the app to answer (ADR 0015). Kinds Drift doesn't
/// know, and requests from addresses without an origin, are denied at once.
fn on_permission_requested(
    tab: TabId,
    args: ICoreWebView2PermissionRequestedEventArgs,
    ctx: &Context,
) -> Result<()> {
    // SAFETY: UI-thread calls on the event's arguments inside the event handler; no state
    // borrow is held across them (ADR 0003).
    unsafe {
        let uri = take_string(|p| args.Uri(p))?;
        let mut raw = COREWEBVIEW2_PERMISSION_KIND::default();
        args.PermissionKind(&mut raw)?;
        let (Some(kind), Some(origin)) = (permission_kind(raw), origin_of(&uri)) else {
            tracing::debug!(
                ?tab,
                kind = raw.0,
                "denied a permission Drift doesn't ask for"
            );
            if let Ok(args3) = args.cast::<ICoreWebView2PermissionRequestedEventArgs3>() {
                args3.SetSavesInProfile(false)?;
            }
            return args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY);
        };
        let deferral = args.GetDeferral()?;
        let id = {
            let mut shared = ctx.shared.borrow_mut();
            shared.next_permission += 1;
            let id = shared.next_permission;
            shared.permissions.insert(
                id,
                PendingPermission {
                    tab,
                    args,
                    deferral,
                },
            );
            id
        };
        ctx.sink.push(EngineEvent::PermissionRequested {
            tab,
            request: PermissionRequest(id),
            origin,
            kind,
        });
    }
    Ok(())
}

/// Configures a freshly created controller and wires its events into the sink.
fn attach(
    tab: TabId,
    controller: ICoreWebView2Controller,
    bounds: Rect,
    ctx: &Context,
) -> Result<View> {
    let (sink, filter) = (&ctx.sink, &ctx.key_filter);
    // SAFETY: all calls happen on the UI thread on objects created for this tab.
    unsafe {
        controller.SetBounds(to_rect(bounds))?;
        // The app shows the view if its tab is (still) the active one.
        controller.SetIsVisible(false)?;
        let webview = controller.CoreWebView2()?;
        let settings = webview.Settings()?;
        settings.SetAreDevToolsEnabled(cfg!(debug_assertions))?;
        if !ctx.hosts.is_empty() {
            let webview3: ICoreWebView2_3 = webview.cast()?;
            for host in ctx.hosts.iter() {
                webview3.SetVirtualHostNameToFolderMapping(
                    &HSTRING::from(host.host.as_str()),
                    &HSTRING::from(host.folder.as_path()),
                    COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY_CORS,
                )?;
            }
        }
        let (profile, queued) = {
            let mut shared = ctx.shared.borrow_mut();
            (
                shared.profile.clone(),
                std::mem::take(&mut shared.queued_permissions),
            )
        };
        if let Err(e) = apply_profile(&webview, &profile) {
            tracing::warn!(?tab, error = %e, "couldn't apply the profile settings");
        }
        for (origin, kind, state) in queued {
            if let Err(e) = set_profile_permission(&webview, &origin, kind, state) {
                tracing::warn!(error = %e, "couldn't set a site permission in the profile");
            }
        }
        let mut token = 0i64;

        let c = ctx.clone();
        webview.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(move |_, args| match args {
                Some(args) => on_permission_requested(tab, args, &c),
                None => Ok(()),
            })),
            &mut token,
        )?;

        let s = sink.clone();
        webview.add_HistoryChanged(
            &HistoryChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(wv) = sender {
                    let (mut back, mut forward) = (BOOL::default(), BOOL::default());
                    wv.CanGoBack(&mut back)?;
                    wv.CanGoForward(&mut forward)?;
                    s.push(EngineEvent::HistoryChanged {
                        tab,
                        can_go_back: back.as_bool(),
                        can_go_forward: forward.as_bool(),
                    });
                }
                Ok(())
            })),
            &mut token,
        )?;

        // Downloads go to Drift's list instead of the engine's UI. Optional: older runtimes lack it.
        match webview.cast::<ICoreWebView2_4>() {
            Ok(webview4) => {
                let c = ctx.clone();
                webview4.add_DownloadStarting(
                    &DownloadStartingEventHandler::create(Box::new(move |_, args| match args {
                        Some(args) => on_download_starting(tab, args, &c),
                        None => Ok(()),
                    })),
                    &mut token,
                )?;
            }
            Err(e) => tracing::warn!(error = %e, "no download handling (WebView2 Runtime too old)"),
        }

        // Favicons for the tab strip. Optional: older runtimes lack them.
        match webview.cast::<ICoreWebView2_15>() {
            Ok(webview15) => {
                let s = sink.clone();
                webview15.add_FaviconChanged(
                    &FaviconChangedEventHandler::create(Box::new(move |sender, _| {
                        let Some(wv) = sender else { return Ok(()) };
                        let s = s.clone();
                        let done =
                            GetFaviconCompletedHandler::create(Box::new(move |result, stream| {
                                let png = match (result, stream) {
                                    (Ok(()), Some(stream)) => read_stream(&stream),
                                    _ => Vec::new(),
                                };
                                s.push(EngineEvent::FaviconChanged { tab, png });
                                Ok(())
                            }));
                        wv.cast::<ICoreWebView2_15>()?
                            .GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, &done)
                    })),
                    &mut token,
                )?;
            }
            Err(e) => tracing::warn!(error = %e, "no favicons (WebView2 Runtime too old)"),
        }

        // Audio state protects a tab from sleeping (ADR 0005). Optional: older runtimes lack it.
        match webview.cast::<ICoreWebView2_8>() {
            Ok(webview8) => {
                let s = sink.clone();
                webview8.add_IsDocumentPlayingAudioChanged(
                    &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(
                        move |sender, _| {
                            if let Some(wv) = sender {
                                let mut playing = BOOL::default();
                                wv.cast::<ICoreWebView2_8>()?
                                    .IsDocumentPlayingAudio(&mut playing)?;
                                s.push(EngineEvent::AudioChanged {
                                    tab,
                                    playing: playing.as_bool(),
                                });
                            }
                            Ok(())
                        },
                    )),
                    &mut token,
                )?;
            }
            Err(e) => tracing::warn!(error = %e, "no audio events (WebView2 Runtime too old)"),
        }

        let s = sink.clone();
        webview.add_ContainsFullScreenElementChanged(
            &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(wv) = sender {
                    let mut fullscreen = BOOL::default();
                    wv.ContainsFullScreenElement(&mut fullscreen)?;
                    s.push(EngineEvent::FullscreenChanged {
                        tab,
                        fullscreen: fullscreen.as_bool(),
                    });
                }
                Ok(())
            })),
            &mut token,
        )?;

        let (s, shared) = (sink.clone(), ctx.shared.clone());
        webview.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let url = take_string(|p| args.Uri(p))?;
                // Hold the request open until the app has made a tab for it.
                let deferral = args.GetDeferral()?;
                let id = {
                    let mut shared = shared.borrow_mut();
                    shared.next_request += 1;
                    let id = shared.next_request;
                    shared
                        .new_windows
                        .insert(id, PendingWindow { args, deferral });
                    id
                };
                s.push(EngineEvent::NewWindowRequested {
                    opener: tab,
                    url,
                    request: NewWindowRequest(id),
                });
                Ok(())
            })),
            &mut token,
        )?;

        let s = sink.clone();
        webview.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let url = take_string(|p| args.Uri(p))?;
                    let mut navigation = 0u64;
                    args.NavigationId(&mut navigation)?;
                    s.push(EngineEvent::NavigationStarting {
                        tab,
                        navigation,
                        url,
                    });
                }
                Ok(())
            })),
            &mut token,
        )?;

        let s = sink.clone();
        webview.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut ok = BOOL::default();
                    let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                    let mut navigation = 0u64;
                    args.IsSuccess(&mut ok)?;
                    args.WebErrorStatus(&mut status)?;
                    args.NavigationId(&mut navigation)?;
                    let outcome = if ok.as_bool() {
                        LoadOutcome::Success
                    } else {
                        // 0 = unknown: the runtime predates the interface or no response came.
                        let mut http_status = 0i32;
                        if let Ok(args2) = args.cast::<ICoreWebView2NavigationCompletedEventArgs2>()
                        {
                            args2.HttpStatusCode(&mut http_status)?;
                        }
                        tracing::debug!(
                            ?tab,
                            status = status.0,
                            http_status,
                            "navigation failed in WebView2"
                        );
                        outcome_for(status, http_status)
                    };
                    s.push(EngineEvent::NavigationCompleted {
                        tab,
                        navigation,
                        outcome,
                    });
                }
                Ok(())
            })),
            &mut token,
        )?;

        let s = sink.clone();
        webview.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(wv) = sender {
                    let url = take_string(|p| wv.Source(p))?;
                    s.push(EngineEvent::SourceChanged { tab, url });
                }
                Ok(())
            })),
            &mut token,
        )?;

        let s = sink.clone();
        webview.add_DocumentTitleChanged(
            &DocumentTitleChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(wv) = sender {
                    let title = take_string(|p| wv.DocumentTitle(p))?;
                    s.push(EngineEvent::TitleChanged { tab, title });
                }
                Ok(())
            })),
            &mut token,
        )?;

        // Page → host messages: only from Drift's own pages (served from its virtual hosts).
        // This handler sees only top-level documents; frames would need their own handler.
        let (s, hosts) = (sink.clone(), ctx.hosts.clone());
        webview.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let source = take_string(|p| args.Source(p))?;
                    let host = url_host(&source);
                    let internal = source.starts_with("https://")
                        && hosts.iter().any(|h| h.host.eq_ignore_ascii_case(&host));
                    if internal {
                        let json = take_string(|p| args.WebMessageAsJson(p))?;
                        s.push(EngineEvent::PageMessage { tab, source, json });
                    } else {
                        tracing::debug!(tab = ?tab, "ignored a message from a web page");
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;

        let s = sink.clone();
        webview.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                    args.ProcessFailedKind(&mut kind)?;
                    match kind {
                        COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => {
                            s.push(EngineEvent::BrowserProcessExited);
                        }
                        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => {
                            s.push(EngineEvent::RendererFailed {
                                tab,
                                unresponsive: false,
                            });
                        }
                        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE => {
                            s.push(EngineEvent::RendererFailed {
                                tab,
                                unresponsive: true,
                            });
                        }
                        other => tracing::warn!(kind = other.0, "helper process failed"),
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;

        let s = sink.clone();
        controller.add_MoveFocusRequested(
            &MoveFocusRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut reason = COREWEBVIEW2_MOVE_FOCUS_REASON::default();
                args.Reason(&mut reason)?;
                let forward = match reason {
                    COREWEBVIEW2_MOVE_FOCUS_REASON_NEXT => true,
                    COREWEBVIEW2_MOVE_FOCUS_REASON_PREVIOUS => false,
                    _ => return Ok(()),
                };
                // Drift moves focus into its toolbar instead of the default (the parent window).
                args.SetHandled(true)?;
                s.push(EngineEvent::FocusLeavingPage { tab, forward });
                Ok(())
            })),
            &mut token,
        )?;

        let s = sink.clone();
        controller.add_ZoomFactorChanged(
            &ZoomFactorChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(controller) = sender {
                    let mut factor = 1.0;
                    controller.ZoomFactor(&mut factor)?;
                    s.push(EngineEvent::ZoomChanged {
                        tab,
                        percent: percent_from_factor(factor),
                    });
                }
                Ok(())
            })),
            &mut token,
        )?;

        let (s, f) = (sink.clone(), filter.clone());
        controller.add_AcceleratorKeyPressed(
            &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                args.KeyEventKind(&mut kind)?;
                if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                    && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
                {
                    return Ok(());
                }
                let mut key = 0u32;
                let mut status = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
                args.VirtualKey(&mut key)?;
                args.PhysicalKeyStatus(&mut status)?;
                let chord = platform::keyboard::chord(key);
                let disposition = f(chord);
                if disposition == KeyDisposition::Consume {
                    args.SetHandled(true)?;
                }
                // Auto-repeat would reload or go back repeatedly; act on the first press only.
                if disposition != KeyDisposition::Ignore && !status.WasKeyDown.as_bool() {
                    s.push(EngineEvent::KeyPressed { tab, chord });
                }
                Ok(())
            })),
            &mut token,
        )?;

        Ok(View {
            controller,
            webview,
        })
    }
}

/// Favicons are small; anything bigger is not drawn.
const MAX_FAVICON_BYTES: usize = 256 * 1024;

/// Reads a whole COM stream (a favicon), giving up past `MAX_FAVICON_BYTES`.
fn read_stream(stream: &windows::Win32::System::Com::IStream) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let mut read = 0u32;
        // SAFETY: chunk is a valid buffer of the size passed; read is a valid out-pointer.
        let hr = unsafe {
            stream.Read(
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                Some(&mut read),
            )
        };
        if hr.is_err() || read == 0 {
            return bytes;
        }
        bytes.extend_from_slice(&chunk[..read as usize]);
        if bytes.len() > MAX_FAVICON_BYTES {
            return Vec::new();
        }
    }
}

/// How a navigation that WebView2 reported as unsuccessful ended for Drift.
///
/// WebView2 also reports "not successful" when the server answered with an HTTP error (a 404
/// page, or the 403 of a bot check such as Cloudflare's "Just a moment..."). The server's own
/// page is on screen then, so the tab has loaded: replacing it with Drift's error page would
/// hide the page and break a challenge that is about to reload itself.
fn outcome_for(status: COREWEBVIEW2_WEB_ERROR_STATUS, http_status: i32) -> LoadOutcome {
    if http_status >= 400 {
        return LoadOutcome::Success;
    }
    let error = match status {
        // CONNECTION_ABORTED is how WebView2 reports Chromium's ERR_ABORTED: the navigation
        // became a download (or a blocked one) or got a 204. Chrome shows no error for these.
        COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED
        | COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED => return LoadOutcome::Cancelled,
        COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED => NavError::Offline,
        COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED => NavError::NameNotResolved,
        COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT => NavError::Timeout,
        COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT
        | COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE
        | COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_RESET => NavError::CannotConnect,
        COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_COMMON_NAME_IS_INCORRECT
        | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_EXPIRED
        | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_IS_INVALID
        | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_REVOKED
        | COREWEBVIEW2_WEB_ERROR_STATUS_CLIENT_CERTIFICATE_CONTAINS_ERRORS => NavError::Certificate,
        _ => NavError::Other,
    };
    LoadOutcome::Failed(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_error_page_counts_as_loaded() {
        // Stack Overflow's Cloudflare check: 403, WebView2 reports status unknown.
        let unknown = COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN;
        assert_eq!(outcome_for(unknown, 403), LoadOutcome::Success);
        assert_eq!(outcome_for(unknown, 404), LoadOutcome::Success);
        assert_eq!(outcome_for(unknown, 503), LoadOutcome::Success);
    }

    #[test]
    fn failures_without_a_server_answer_stay_failures() {
        let unknown = COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN;
        assert_eq!(
            outcome_for(unknown, 0),
            LoadOutcome::Failed(NavError::Other)
        );
        assert_eq!(
            outcome_for(COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED, 0),
            LoadOutcome::Failed(NavError::NameNotResolved)
        );
        assert_eq!(
            outcome_for(COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_EXPIRED, 0),
            LoadOutcome::Failed(NavError::Certificate)
        );
        assert_eq!(
            outcome_for(COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED, 0),
            LoadOutcome::Cancelled
        );
    }
}
