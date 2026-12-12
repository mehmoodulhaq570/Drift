//! WebView2 implementation of [`Engine`]: one shared environment, one controller per live tab.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
};

use webview2_com::{
    AcceleratorKeyPressedEventHandler, CallDevToolsProtocolMethodCompletedHandler, CoTaskMemPWSTR,
    ContainsFullScreenElementChangedEventHandler, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler,
    DocumentTitleChangedEventHandler, FaviconChangedEventHandler, GetFaviconCompletedHandler,
    HistoryChangedEventHandler, IsDocumentPlayingAudioChangedEventHandler,
    Microsoft::Web::WebView2::Win32::*, MoveFocusRequestedEventHandler,
    NavigationCompletedEventHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, ProcessFailedEventHandler, SourceChangedEventHandler,
    TrySuspendCompletedHandler, WebMessageReceivedEventHandler,
};
use windows::{
    Win32::Foundation::{E_POINTER, HWND, RECT},
    core::{BOOL, Error, HSTRING, Interface, PCWSTR, PWSTR, Result, w},
};

use super::{Engine, EngineError, EngineEvent, EventSink, NewWindowRequest};
use crate::{
    models::{
        EngineProcess, KeyChord, KeyDisposition, LoadOutcome, NavError, ProcessKind, Rect, TabId,
        url_host,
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

/// State written by WebView2 callbacks. Borrows are always short and never span a COM call.
#[derive(Default)]
struct Shared {
    env: Option<ICoreWebView2Environment>,
    views: HashMap<TabId, View>,
    new_windows: HashMap<u64, PendingWindow>,
    next_request: u64,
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
}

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
    /// Views are created as children of `parent`.
    pub fn start(
        parent: HWND,
        user_data: &Path,
        sink: EventSink,
        key_filter: KeyFilter,
        hosts: Vec<VirtualHost>,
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
        let view = self.ctx.shared.borrow_mut().views.remove(&tab);
        if let Some(view) = view {
            // SAFETY: UI-thread call; the controller is dropped right after.
            if let Err(e) = unsafe { view.controller.Close() } {
                tracing::debug!(error = %e, ?tab, "closing controller failed (already gone?)");
            }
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
        let (views, windows): (Vec<View>, Vec<PendingWindow>) = {
            let mut shared = self.ctx.shared.borrow_mut();
            shared.env = None;
            (
                shared.views.drain().map(|(_, v)| v).collect(),
                shared.new_windows.drain().map(|(_, w)| w).collect(),
            )
        };
        for window in windows {
            window.cancel();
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
        // SAFETY: UI-thread call; completion arrives through the message loop.
        if let Err(e) = unsafe { env.CreateCoreWebView2Controller(self.parent, &handler) } {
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

/// Reads a COM-allocated string out-parameter.
///
/// # Safety
/// `get` must be a WebView2 getter that writes a CoTaskMem-allocated string (or null).
unsafe fn take_string(get: impl FnOnce(*mut PWSTR) -> Result<()>) -> Result<String> {
    let mut raw = PWSTR::null();
    get(&mut raw)?;
    Ok(CoTaskMemPWSTR::from(raw).to_string())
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
        let mut token = 0i64;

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
        COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED => return LoadOutcome::Cancelled,
        COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED => NavError::Offline,
        COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED => NavError::NameNotResolved,
        COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT => NavError::Timeout,
        COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT
        | COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE
        | COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED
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
