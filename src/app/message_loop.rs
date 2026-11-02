use std::{cell::RefCell, time::Instant};

use tracing::info;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

use super::{App, AppError};
use crate::platform::{self, ComApartment, paths::DriftPaths};

/// Posted by the engine's event sink: "there are engine events to drain".
pub const WM_APP_ENGINE_EVENTS: u32 = WM_APP + 1;

/// Resource-management sampling tick. Reading system memory takes microseconds, so it runs on
/// the UI thread, where WebView2 process metrics must be read anyway.
const RESOURCE_TIMER_ID: usize = 1;
const RESOURCE_TICK_MS: u32 = 5_000;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` with the app unless it is absent or already borrowed further up the stack
/// (engine calls can synchronously re-enter the window procedure).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| cell.try_borrow_mut().ok()?.as_mut().map(f))
}

pub fn run(paths: DriftPaths, started: Instant, initial_url: String) -> Result<(), AppError> {
    platform::enable_per_monitor_dpi();
    let _com = ComApartment::init_ui_thread()?;
    let hwnd = platform::window::create_main_window(w!("DriftMainWindow"), "Drift", Some(wndproc))?;
    let app = match App::new(hwnd, paths, started, initial_url) {
        Ok(app) => app,
        Err(e) => {
            platform::window::destroy(hwnd);
            return Err(e);
        }
    };
    APP.with(|cell| *cell.borrow_mut() = Some(app));
    with_app(App::layout);
    platform::window::show(hwnd);
    info!(ms = started.elapsed().as_millis(), "window shown");
    platform::window::start_timer(hwnd, RESOURCE_TIMER_ID, RESOURCE_TICK_MS);

    let mut msg = MSG::default();
    // SAFETY: standard Win32 message loop on the thread that owns the window.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if with_app(|app| app.pre_translate(&msg)).unwrap_or(false) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    // Drop the app (and with it the engine) before COM is uninitialised.
    APP.with(|cell| cell.borrow_mut().take());
    info!("exited cleanly");
    Ok(())
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_APP_ENGINE_EVENTS => {
            let busy = APP.with(|cell| match cell.try_borrow_mut() {
                Ok(mut app) => {
                    if let Some(app) = app.as_mut() {
                        app.drain_engine_events();
                    }
                    false
                }
                Err(_) => true,
            });
            if busy {
                // Re-entered while the app is mid-update: try again from the message loop.
                platform::window::post(hwnd, WM_APP_ENGINE_EVENTS);
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == RESOURCE_TIMER_ID => {
            with_app(App::on_resource_tick);
            LRESULT(0)
        }
        WM_SIZE => {
            with_app(App::layout);
            LRESULT(0)
        }
        WM_MOVE | WM_MOVING => {
            with_app(App::on_moved);
            // SAFETY: default handling for a message we only observe.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_DPICHANGED => {
            // SAFETY: for WM_DPICHANGED, lparam points to the suggested window RECT.
            let suggested = unsafe { &*(lparam.0 as *const RECT) };
            platform::window::apply_suggested_rect(hwnd, suggested);
            with_app(App::on_dpi_changed);
            LRESULT(0)
        }
        WM_SETFOCUS => {
            with_app(App::restore_focus);
            LRESULT(0)
        }
        WM_CLOSE => {
            with_app(App::shutdown);
            platform::window::destroy(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: ends this thread's message loop.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: default handling for every other message.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
