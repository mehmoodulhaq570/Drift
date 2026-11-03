//! WebView2 implementation of [`Engine`]: one shared environment, one controller per live tab.

use std::{cell::RefCell, collections::HashMap, path::Path, rc::Rc};

use webview2_com::{
    AcceleratorKeyPressedEventHandler, CallDevToolsProtocolMethodCompletedHandler, CoTaskMemPWSTR,
    CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DocumentTitleChangedEventHandler,
    Microsoft::Web::WebView2::Win32::*, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, ProcessFailedEventHandler, SourceChangedEventHandler,
};
use windows::{
    Win32::Foundation::{E_POINTER, HWND, RECT},
    core::{BOOL, Error, HSTRING, PCWSTR, PWSTR, Result, w},
};

use super::{Engine, EngineError, EngineEvent, EventSink};
use crate::{
    models::{KeyChord, KeyDisposition, LoadOutcome, NavError, Rect, TabId},
    platform,
};

/// Decides, synchronously, what happens to a key pressed inside web content.
pub type KeyFilter = Rc<dyn Fn(KeyChord) -> KeyDisposition>;

#[derive(Clone)]
struct View {
    controller: ICoreWebView2Controller,
    webview: ICoreWebView2,
}

/// State written by WebView2 callbacks. Borrows are always short and never span a COM call.
#[derive(Default)]
struct Shared {
    env: Option<ICoreWebView2Environment>,
    views: HashMap<TabId, View>,
}

pub struct WebView2Engine {
    parent: HWND,
    sink: EventSink,
    key_filter: KeyFilter,
    shared: Rc<RefCell<Shared>>,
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
    pub fn start(
        parent: HWND,
        user_data: &Path,
        sink: EventSink,
        key_filter: KeyFilter,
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
            sink,
            key_filter,
            shared,
        })
    }

    fn view(&self, tab: TabId) -> std::result::Result<View, EngineError> {
        self.shared
            .borrow()
            .views
            .get(&tab)
            .cloned()
            .ok_or(EngineError::NoView(tab))
    }
}

impl Engine for WebView2Engine {
    fn create_view(&mut self, tab: TabId, bounds: Rect) -> std::result::Result<(), EngineError> {
        let env = self
            .shared
            .borrow()
            .env
            .clone()
            .ok_or(EngineError::NotReady)?;
        let (shared, sink, filter) = (
            self.shared.clone(),
            self.sink.clone(),
            self.key_filter.clone(),
        );
        let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
            move |result, controller: Option<ICoreWebView2Controller>| {
                let attached = result
                    .and_then(|()| controller.ok_or_else(|| Error::from(E_POINTER)))
                    .and_then(|c| attach(tab, c, bounds, &sink, &filter));
                match attached {
                    Ok(view) => {
                        shared.borrow_mut().views.insert(tab, view);
                        sink.push(EngineEvent::ViewReady(tab));
                    }
                    Err(e) => sink.push(EngineEvent::ViewFailed {
                        tab,
                        message: e.message(),
                    }),
                }
                Ok(())
            },
        ));
        // SAFETY: UI-thread call; completion arrives through the message loop.
        unsafe { env.CreateCoreWebView2Controller(self.parent, &handler)? };
        Ok(())
    }

    fn destroy_view(&mut self, tab: TabId) {
        // Release the borrow before calling into WebView2 (ADR 0003).
        let view = self.shared.borrow_mut().views.remove(&tab);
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

    fn parent_window_moved(&mut self) {
        let views: Vec<View> = self.shared.borrow().views.values().cloned().collect();
        for view in views {
            // SAFETY: UI-thread call on a live controller.
            let _ = unsafe { view.controller.NotifyParentWindowPositionChanged() };
        }
    }

    fn close_all(&mut self) {
        let views: Vec<View> = {
            let mut shared = self.shared.borrow_mut();
            shared.env = None;
            shared.views.drain().map(|(_, v)| v).collect()
        };
        for view in views {
            // SAFETY: UI-thread call; the controller is dropped right after.
            if let Err(e) = unsafe { view.controller.Close() } {
                tracing::debug!(error = %e, "closing controller failed (already gone?)");
            }
        }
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
    sink: &EventSink,
    filter: &KeyFilter,
) -> Result<View> {
    // SAFETY: all calls happen on the UI thread on objects created for this tab.
    unsafe {
        controller.SetBounds(to_rect(bounds))?;
        // The app shows the view if its tab is (still) the active one.
        controller.SetIsVisible(false)?;
        let webview = controller.CoreWebView2()?;
        let settings = webview.Settings()?;
        settings.SetAreDevToolsEnabled(cfg!(debug_assertions))?;
        let mut token = 0i64;

        let s = sink.clone();
        webview.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let url = take_string(|p| args.Uri(p))?;
                    s.push(EngineEvent::NavigationStarting { tab, url });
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
                    args.IsSuccess(&mut ok)?;
                    args.WebErrorStatus(&mut status)?;
                    let outcome = if ok.as_bool() {
                        LoadOutcome::Success
                    } else {
                        outcome_for(status)
                    };
                    s.push(EngineEvent::NavigationCompleted { tab, outcome });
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

fn outcome_for(status: COREWEBVIEW2_WEB_ERROR_STATUS) -> LoadOutcome {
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
