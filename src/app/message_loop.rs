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

use super::{App, AppError, WindowAction};
use crate::browser::commands::Command;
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
/// Posted by the app: "there are queued window actions" (see [`WindowAction`]).
pub const WM_APP_WINDOW_ACTIONS: u32 = WM_APP + 2;
/// Posted when the address field or the main window gains or loses focus; handled once the
/// app is free (focus changes arrive from inside `SetFocus`, mid-update).
const WM_APP_FOCUS_CHANGED: u32 = WM_APP + 3;
/// Posted by the monitor thread: "a new memory reading is ready".
pub const WM_APP_MEMORY_SAMPLE: u32 = WM_APP + 4;
/// The service worker queued replies (history page results).
pub const WM_APP_SERVICE_REPLY: u32 = WM_APP + 5;
/// The address field's text changed (`EN_CHANGE` arrives mid-update, from `SetWindowText`).
const WM_APP_ADDRESS_EDITED: u32 = WM_APP + 6;
/// Developer commands (see `App::on_dev_command`); ignored unless `DRIFT_DEV_COMMANDS=1`.
const WM_APP_DEV: u32 = WM_APP + 10;

thread_local! {
    static DEV_COMMANDS: bool = std::env::var_os("DRIFT_DEV_COMMANDS").is_some_and(|v| v == "1");
}

/// Developer mode: dev commands are accepted and the automatic resource policy is paused, so
/// benchmarks control the tab tiers themselves.
pub fn dev_commands() -> bool {
    DEV_COMMANDS.with(|on| *on)
}

/// Animation frames (spinner, progress bar); started and stopped by the app.
pub const ANIMATION_TIMER_ID: usize = 2;

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` with the app unless it is absent or already borrowed further up the stack
/// (engine calls can synchronously re-enter the window procedure).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| cell.try_borrow_mut().ok()?.as_mut().map(f))
}

pub fn run(
    paths: DriftPaths,
    started: Instant,
    open_url: Option<String>,
    crashed: bool,
) -> Result<(), AppError> {
    platform::enable_per_monitor_dpi();
    let _com = ComApartment::init_ui_thread()?;
    let hwnd = platform::window::create_main_window(w!("DriftMainWindow"), "Drift", Some(wndproc))?;
    if !paths.in_private {
        // Later `drift.exe <url>` starts find this window (ADR 0020).
        platform::instance::tag_main_window(hwnd, &paths.user_data);
    }
    tracing::debug!(
        ms = started.elapsed().as_millis(),
        "startup: window created"
    );
    let startup = App::start(hwnd, &paths, started).inspect_err(|_| {
        platform::window::destroy(hwnd);
    })?;
    // Re-run WM_NCCALCSIZE so the custom frame takes effect, then show the window right away:
    // the chrome is built while the window appears and paints from the message loop below.
    platform::window::frame_changed(hwnd);
    platform::window::show(hwnd);
    info!(ms = started.elapsed().as_millis(), "window shown");
    let app = App::new(hwnd, paths, started, open_url, crashed, startup).inspect_err(|_| {
        platform::window::destroy(hwnd);
    })?;
    APP.with(|cell| *cell.borrow_mut() = Some(app));
    with_app(App::layout);
    platform::window::invalidate(hwnd, None);
    with_app(App::on_shown);
    tracing::debug!(ms = started.elapsed().as_millis(), "startup: chrome ready");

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

/// Runs queued window actions with the app released: they send `WM_SIZE` and friends
/// synchronously, or run a modal loop (menus).
fn run_window_actions(hwnd: HWND) {
    for action in with_app(App::take_window_actions).unwrap_or_default() {
        match action {
            WindowAction::Caption(CaptionButton::Minimize) => platform::window::minimize(hwnd),
            WindowAction::Caption(CaptionButton::Maximize) => {
                platform::window::toggle_maximize(hwnd);
            }
            WindowAction::Caption(CaptionButton::Close) => platform::window::request_close(hwnd),
            WindowAction::Menu {
                menu,
                anchor,
                right_align,
            } => {
                let chosen =
                    platform::window::show_popup_menu(hwnd, &menu.items, anchor, right_align);
                if let Some(id) = chosen {
                    with_app(|app| app.on_menu_command(&menu, id));
                }
            }
            WindowAction::PickDownloadFolder(start) => {
                if let Some(folder) = platform::shell::pick_folder(hwnd, start.as_deref()) {
                    with_app(|app| app.on_download_folder_picked(folder));
                }
            }
            WindowAction::SaveAs { request, suggested } => {
                let chosen = platform::shell::save_file(hwnd, &suggested);
                with_app(|app| app.on_save_path_chosen(request, chosen));
            }
            WindowAction::ToggleFullscreen => {
                match with_app(App::take_fullscreen).flatten() {
                    Some(restore) => platform::window::exit_fullscreen(hwnd, &restore),
                    None => {
                        let restore = platform::window::enter_fullscreen(hwnd);
                        with_app(|app| app.set_fullscreen(restore));
                    }
                }
                with_app(App::layout);
                platform::window::invalidate(hwnd, None);
            }
        }
    }
}

/// The address bar dropdown: shows rows, reports the mouse, never takes activation.
/// The downloads flyout: like the dropdown, it never takes activation.
pub(super) extern "system" fn flyout_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let (x, y) = platform::window::point_from_lparam(lparam);
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            with_app(|app| app.on_flyout_mouse(x, y, false));
            platform::window::track_mouse_leave(hwnd, false);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_app(App::on_flyout_leave);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            with_app(|app| app.on_flyout_mouse(x, y, true));
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut painted = false;
            platform::window::paint(hwnd, || painted = with_app(App::paint_flyout).is_some());
            if !painted {
                platform::window::invalidate(hwnd, None);
            }
            LRESULT(0)
        }
        _ => default(hwnd, msg, wparam, lparam),
    }
}

/// The site popup (permission prompt, site info): like the flyout, it never takes activation.
pub(super) extern "system" fn site_popup_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let (x, y) = platform::window::point_from_lparam(lparam);
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            with_app(|app| app.on_site_popup_mouse(x, y, false));
            platform::window::track_mouse_leave(hwnd, false);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_app(App::on_site_popup_leave);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            with_app(|app| app.on_site_popup_mouse(x, y, true));
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut painted = false;
            platform::window::paint(hwnd, || {
                painted = with_app(App::paint_site_popup).is_some();
            });
            if !painted {
                platform::window::invalidate(hwnd, None);
            }
            LRESULT(0)
        }
        _ => default(hwnd, msg, wparam, lparam),
    }
}

pub(super) extern "system" fn popup_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let y = || platform::window::point_from_lparam(lparam).1;
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            with_app(|app| app.on_popup_mouse(y(), false));
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            with_app(|app| app.on_popup_mouse(y(), true));
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut painted = false;
            platform::window::paint(hwnd, || painted = with_app(App::paint_popup).is_some());
            if !painted {
                platform::window::invalidate(hwnd, None);
            }
            LRESULT(0)
        }
        _ => default(hwnd, msg, wparam, lparam),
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
            if let Some(button) = FrameHit::button_from_code(wparam.0) {
                with_app(|app| app.on_nc_left_up(button));
            }
            LRESULT(0)
        }
        WM_APP_DEV if dev_commands() => {
            with_app(|app| app.on_dev_command(wparam.0, lparam.0));
            LRESULT(0)
        }
        WM_APP_WINDOW_ACTIONS => {
            run_window_actions(hwnd);
            LRESULT(0)
        }
        WM_COMMAND => {
            // Address field focus changes arrive mid-update (from SetFocus); handle them later.
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            if code == EN_SETFOCUS || code == EN_KILLFOCUS {
                platform::window::post(hwnd, WM_APP_FOCUS_CHANGED);
            } else if code == EN_CHANGE {
                platform::window::post(hwnd, WM_APP_ADDRESS_EDITED);
            }
            LRESULT(0)
        }
        WM_APP_ADDRESS_EDITED => {
            with_app(App::on_address_edited);
            LRESULT(0)
        }
        WM_APP_FOCUS_CHANGED => {
            with_app(App::sync_focus);
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            platform::window::post(hwnd, WM_APP_FOCUS_CHANGED);
            LRESULT(0)
        }
        WM_SETCURSOR
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT
                && with_app(|app| app.cursor_over_address()).unwrap_or(false) =>
        {
            platform::window::set_ibeam_cursor();
            LRESULT(1)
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
        WM_CAPTURECHANGED => {
            with_app(App::on_capture_lost);
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (x, y) = point();
            with_app(|app| app.on_right_up(x, y));
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            let (x, y) = point();
            with_app(|app| app.on_middle_up(x, y));
            LRESULT(0)
        }
        WM_APP_SERVICE_REPLY => {
            let busy = APP.with(|cell| match cell.try_borrow_mut() {
                Ok(mut app) => {
                    if let Some(app) = app.as_mut() {
                        app.drain_service_replies();
                    }
                    false
                }
                Err(_) => true,
            });
            if busy {
                // Re-entered while the app is mid-update: try again from the message loop.
                platform::window::post(hwnd, WM_APP_SERVICE_REPLY);
            }
            LRESULT(0)
        }
        WM_APP_MEMORY_SAMPLE => {
            with_app(App::on_memory_sample);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == ANIMATION_TIMER_ID => {
            with_app(App::on_animation_tick);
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
        WM_COPYDATA => {
            // SAFETY: this is the lparam of the WM_COPYDATA being handled.
            let Some(arg) = (unsafe { platform::instance::read_forwarded(lparam) }) else {
                return LRESULT(0);
            };
            if with_app(|app| app.execute(Command::OpenFromOtherProgram(arg))).is_none() {
                return LRESULT(0);
            }
            // With the app released: activation re-enters this procedure.
            platform::instance::bring_to_front(hwnd);
            LRESULT(1)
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
        // Windows is shutting down or signing out and may end Drift once this returns: save
        // everything and drop the marker now, so the next start isn't taken for a crash.
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION if wparam.0 != 0 => {
            info!("Windows is ending the session");
            with_app(App::shutdown);
            // Dropping the app flushes the session writer and the service worker.
            APP.with(|cell| cell.try_borrow_mut().ok().and_then(|mut app| app.take()));
            super::crash::clean_exit();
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
