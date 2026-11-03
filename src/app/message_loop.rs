use std::{cell::RefCell, time::Instant};

use tracing::info;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::HDC,
        UI::{Controls::WM_MOUSELEAVE, WindowsAndMessaging::*},
    },
    core::w,
};

use super::{App, AppError};
use crate::{
    platform::{
        self, ComApartment,
        paths::DriftPaths,
        window::{CaptionButton, FrameHit},
    },
    ui::{layout, theme},
};

/// Posted by the engine's event sink: "there are engine events to drain".
pub const WM_APP_ENGINE_EVENTS: u32 = WM_APP + 1;

/// Resource-management sampling tick. Reading system memory takes microseconds, so it runs on
/// the UI thread, where WebView2 process metrics must be read anyway.
const RESOURCE_TIMER_ID: usize = 1;
const RESOURCE_TICK_MS: u32 = 5_000;
/// Loading-spinner frames; started and stopped by the app.
pub const SPINNER_TIMER_ID: usize = 2;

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
    // Re-run WM_NCCALCSIZE now that the app exists so the custom frame takes effect.
    platform::window::frame_changed(hwnd);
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

/// Window actions run after the app borrow ends: they send `WM_SIZE` and friends synchronously.
fn caption_action(hwnd: HWND, button: CaptionButton) {
    match button {
        CaptionButton::Minimize => platform::window::minimize(hwnd),
        CaptionButton::Maximize => platform::window::toggle_maximize(hwnd),
        CaptionButton::Close => platform::window::request_close(hwnd),
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let point = || platform::window::point_from_lparam(lparam);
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
        WM_NCCALCSIZE if wparam.0 != 0 => platform::window::on_nccalcsize(hwnd, wparam, lparam),
        WM_NCHITTEST => {
            if let Some(edge) = platform::window::default_hit_test(hwnd, wparam, lparam) {
                return edge;
            }
            let (x, y) = platform::window::screen_to_client(hwnd, point());
            with_app(|app| app.frame_hit(x, y))
                .unwrap_or(FrameHit::Client)
                .to_code()
        }
        WM_NCMOUSEMOVE => {
            let button = FrameHit::button_from_code(wparam.0);
            if button.is_some() {
                platform::window::track_mouse_leave(hwnd, true);
            }
            with_app(|app| app.on_nc_mouse_move(button));
            default(hwnd, msg, wparam, lparam)
        }
        WM_NCMOUSELEAVE => {
            with_app(App::on_nc_mouse_leave);
            LRESULT(0)
        }
        // Swallow presses on our caption buttons so Windows doesn't draw classic ones (and so
        // Snap Layouts appears on maximize-button hover); act on release.
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if FrameHit::button_from_code(wparam.0).is_some() => {
            if let Some(button) = FrameHit::button_from_code(wparam.0) {
                with_app(|app| app.on_nc_left_down(button));
            }
            LRESULT(0)
        }
        WM_NCLBUTTONUP if FrameHit::button_from_code(wparam.0).is_some() => {
            let clicked = FrameHit::button_from_code(wparam.0)
                .and_then(|button| with_app(|app| app.on_nc_left_up(button)).flatten());
            if let Some(button) = clicked {
                caption_action(hwnd, button);
            }
            LRESULT(0)
        }
        WM_NCRBUTTONUP if wparam.0 as u32 == HTCAPTION => {
            let (x, y) = point();
            platform::window::show_window_menu(hwnd, x, y);
            LRESULT(0)
        }
        WM_SYSCOMMAND if platform::window::is_window_menu_key(wparam, lparam) => {
            let titlebar = layout::scale(theme::size::TITLEBAR as i32, platform::window::dpi(hwnd));
            platform::window::show_window_menu_at_caption(hwnd, titlebar);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            platform::window::track_mouse_leave(hwnd, false);
            let (x, y) = point();
            with_app(|app| app.on_mouse_move(x, y));
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_app(App::on_mouse_leave);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = point();
            with_app(|app| app.on_left_down(x, y));
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = point();
            with_app(|app| app.on_left_up(x, y));
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            let (x, y) = point();
            with_app(|app| app.on_middle_up(x, y));
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == RESOURCE_TIMER_ID => {
            with_app(App::on_resource_tick);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == SPINNER_TIMER_ID => {
            with_app(App::on_spinner_tick);
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            let (hdc, edit) = (HDC(wparam.0 as *mut _), HWND(lparam.0 as *mut _));
            match with_app(|app| app.edit_colors(edit, hdc)).flatten() {
                Some(brush) => LRESULT(brush.0 as isize),
                None => default(hwnd, msg, wparam, lparam),
            }
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut painted = false;
            platform::window::paint(hwnd, || painted = with_app(App::paint).is_some());
            if !painted {
                // Re-entered mid-update: paint again once the app is free.
                platform::window::invalidate(hwnd, None);
            }
            LRESULT(0)
        }
        WM_SIZE => {
            with_app(App::layout);
            LRESULT(0)
        }
        WM_MOVE | WM_MOVING => {
            with_app(App::on_moved);
            default(hwnd, msg, wparam, lparam)
        }
        WM_ACTIVATE => {
            let active = (wparam.0 & 0xFFFF) as u32 != WA_INACTIVE;
            with_app(|app| app.on_activate(active));
            default(hwnd, msg, wparam, lparam)
        }
        WM_SETTINGCHANGE => {
            with_app(App::on_settings_changed);
            default(hwnd, msg, wparam, lparam)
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
        _ => default(hwnd, msg, wparam, lparam),
    }
}

fn default(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: default handling with the original message parameters.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
