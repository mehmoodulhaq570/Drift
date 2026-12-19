//! Top-level window with Drift's custom frame (ADR 0001): the top band is client area we draw
//! ourselves, while Windows keeps the left/right/bottom resize borders, the DWM shadow, Aero Snap
//! and — because we report `HTMAXBUTTON` — the Windows 11 Snap Layouts flyout.

use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::{
                DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE, DWMSBT_MAINWINDOW,
                DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
                DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmExtendFrameIntoClientArea,
                DwmSetWindowAttribute,
            },
            Gdi::{
                BeginPaint, ClientToScreen, CreateRoundRectRgn, EndPaint, GetMonitorInfoW,
                InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
                PAINTSTRUCT, ScreenToClient, SetWindowRgn,
            },
        },
        System::{
            LibraryLoader::GetModuleHandleW,
            Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
        },
        UI::{
            Controls::MARGINS,
            HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
            Input::KeyboardAndMouse::{
                GetFocus, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TME_NONCLIENT,
                TRACKMOUSEEVENT, TrackMouseEvent,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, Error, HSTRING, PCWSTR, Result, w},
};

use crate::models::Rect;

/// Registers the main window class and creates a hidden top-level window with a custom frame.
pub fn create_main_window(class: PCWSTR, title: &str, wndproc: WNDPROC) -> Result<HWND> {
    // SAFETY: class/title strings outlive the calls; wndproc is a valid `extern "system"` fn.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: wndproc,
            hInstance: instance,
            // Taskbar and Alt+Tab use the big icon, the window menu and thumbnails the small one.
            hIcon: app_icon(instance, SM_CXICON, SM_CYICON),
            hIconSm: app_icon(instance, SM_CXSMICON, SM_CYSMICON),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err(Error::from_thread());
        }
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            &HSTRING::from(title),
            // No WS_SYSMENU: with it, DWM paints its own caption buttons under ours (ADR 0001).
            // We show the window menu ourselves (right-click on the title bar, Alt+Space).
            WS_CAPTION | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            None,
            None,
            Some(instance),
            None,
        )
    }
}

/// Drift's icon (group icon resource 1, embedded by `build.rs`) at the size of a system metric.
/// Falls back to no icon (Windows shows its default) rather than failing window creation.
fn app_icon(instance: HINSTANCE, cx: SYSTEM_METRICS_INDEX, cy: SYSTEM_METRICS_INDEX) -> HICON {
    // Resource ids are passed as a pointer-sized integer (MAKEINTRESOURCE).
    let id = PCWSTR(std::ptr::without_provenance(1));
    // SAFETY: `instance` is this module; `id` is a resource ordinal, never dereferenced as a string.
    unsafe {
        LoadImageW(
            Some(instance),
            id,
            IMAGE_ICON,
            GetSystemMetrics(cx),
            GetSystemMetrics(cy),
            LR_DEFAULTCOLOR,
        )
    }
    .map(|h| HICON(h.0))
    .unwrap_or_default()
}

/// Re-runs `WM_NCCALCSIZE` so the custom frame takes effect on an existing window.
pub fn frame_changed(hwnd: HWND) {
    // SAFETY: hwnd is a window owned by this thread.
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
}

/// `WM_NCCALCSIZE` (wparam = TRUE): keeps the standard frame on the left, right and bottom and
/// gives the top band to the client area.
pub fn on_nccalcsize(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: for WM_NCCALCSIZE with wparam = TRUE, lparam points to a NCCALCSIZE_PARAMS that
    // stays valid for the duration of the message.
    unsafe {
        let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
        let top = params.rgrc[0].top;
        let r = DefWindowProcW(hwnd, WM_NCCALCSIZE, wparam, lparam);
        if r.0 != 0 {
            return r;
        }
        params.rgrc[0].top = top;
        if is_maximized(hwnd) && has_caption(hwnd) {
            // A maximized window overhangs the monitor by the frame thickness (not in full
            // screen, where the frame styles are removed).
            params.rgrc[0].top += resize_border(hwnd);
        }
        LRESULT(0)
    }
}

/// The caption buttons Drift draws itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptionButton {
    Minimize,
    Maximize,
    Close,
}

/// What a point in the window is, for `WM_NCHITTEST`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameHit {
    /// Interactive chrome or web content.
    Client,
    /// Empty title-bar space: drag, double-click to maximize, right-click for the window menu.
    Caption,
    /// The resize strip along the top edge (the other edges are handled by Windows).
    TopBorder,
    Button(CaptionButton),
}

impl FrameHit {
    pub fn to_code(self) -> LRESULT {
        let code = match self {
            Self::Client => HTCLIENT,
            Self::Caption => HTCAPTION,
            Self::TopBorder => HTTOP,
            Self::Button(CaptionButton::Minimize) => HTMINBUTTON,
            Self::Button(CaptionButton::Maximize) => HTMAXBUTTON,
            Self::Button(CaptionButton::Close) => HTCLOSE,
        };
        LRESULT(code as isize)
    }

    /// The caption button for a hit-test code from a `WM_NC*` message's wparam.
    pub fn button_from_code(code: usize) -> Option<CaptionButton> {
        match code as u32 {
            HTMINBUTTON => Some(CaptionButton::Minimize),
            HTMAXBUTTON => Some(CaptionButton::Maximize),
            HTCLOSE => Some(CaptionButton::Close),
            _ => None,
        }
    }
}

/// Lets Windows hit-test its own frame edges first; `None` means the point is in our client area.
pub fn default_hit_test(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    // SAFETY: default handling of WM_NCHITTEST with the original parameters.
    let r = unsafe { DefWindowProcW(hwnd, WM_NCHITTEST, wparam, lparam) };
    (r.0 as u32 != HTCLIENT).then_some(r)
}

/// Height of the top resize strip in physical pixels.
pub fn resize_border(hwnd: HWND) -> i32 {
    let dpi = dpi(hwnd);
    // SAFETY: GetSystemMetricsForDpi has no preconditions.
    unsafe {
        GetSystemMetricsForDpi(SM_CYFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    }
}

fn style(hwnd: HWND) -> WINDOW_STYLE {
    // SAFETY: hwnd is a valid window.
    WINDOW_STYLE(unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32)
}

fn has_caption(hwnd: HWND) -> bool {
    style(hwnd).contains(WS_CAPTION)
}

/// What `exit_fullscreen` needs to put the window back.
pub struct Restore {
    placement: WINDOWPLACEMENT,
    style: WINDOW_STYLE,
}

/// Removes the frame and covers the window's monitor. Sends `WM_SIZE` synchronously.
pub fn enter_fullscreen(hwnd: HWND) -> Restore {
    let mut placement = WINDOWPLACEMENT {
        length: size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    let style = style(hwnd);
    let mut monitor = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: out-structs are initialised with their sizes; hwnd is owned by this thread.
    unsafe {
        let _ = GetWindowPlacement(hwnd, &mut placement);
        let _ = GetMonitorInfoW(
            MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        );
        SetWindowLongW(
            hwnd,
            GWL_STYLE,
            (style & !(WS_CAPTION | WS_THICKFRAME)).0 as i32,
        );
        let m = monitor.rcMonitor;
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            m.left,
            m.top,
            m.right - m.left,
            m.bottom - m.top,
            SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
        );
    }
    Restore { placement, style }
}

/// Undoes `enter_fullscreen`. Sends `WM_SIZE` synchronously.
pub fn exit_fullscreen(hwnd: HWND, restore: &Restore) {
    // SAFETY: restore came from enter_fullscreen for this window.
    unsafe {
        SetWindowLongW(hwnd, GWL_STYLE, restore.style.0 as i32);
        let _ = SetWindowPlacement(hwnd, &restore.placement);
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED,
        );
    }
}

pub fn is_maximized(hwnd: HWND) -> bool {
    // SAFETY: hwnd is a valid window.
    unsafe { IsZoomed(hwnd).as_bool() }
}

pub fn minimize(hwnd: HWND) {
    // SAFETY: hwnd is a window owned by this thread.
    let _ = unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
}

pub fn toggle_maximize(hwnd: HWND) {
    let cmd = if is_maximized(hwnd) {
        SW_RESTORE
    } else {
        SW_MAXIMIZE
    };
    // SAFETY: hwnd is a window owned by this thread.
    let _ = unsafe { ShowWindow(hwnd, cmd) };
}

/// Asks the window to close through the normal `WM_CLOSE` path.
pub fn request_close(hwnd: HWND) {
    post(hwnd, WM_CLOSE);
}

/// Shows the window menu (Restore, Move, Size, Minimize, Maximize, Close) at a screen point.
/// Without `WS_SYSMENU`, `GetSystemMenu` returns null, so we build the menu ourselves.
pub fn show_window_menu(hwnd: HWND, x: i32, y: i32) {
    // SAFETY: the menu is created, shown modally and destroyed on this thread.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let maximized = is_maximized(hwnd);
        let state = |enabled: bool| if enabled { MF_ENABLED } else { MF_GRAYED };
        for (id, label, enabled) in [
            (SC_RESTORE, w!("&Restore"), maximized),
            (SC_MOVE, w!("&Move"), !maximized),
            (SC_SIZE, w!("&Size"), !maximized),
            (SC_MINIMIZE, w!("Mi&nimize"), true),
            (SC_MAXIMIZE, w!("Ma&ximize"), !maximized),
        ] {
            let _ = AppendMenuW(menu, MF_STRING | state(enabled), id as usize, label);
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, SC_CLOSE as usize, w!("&Close\tAlt+F4"));
        let _ = SetMenuDefaultItem(menu, SC_CLOSE, 0);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            x,
            y,
            None,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        if cmd.0 != 0 {
            let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(cmd.0 as usize), LPARAM(0));
        }
    }
}

/// One entry of a popup menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuItem {
    Item {
        id: u32,
        label: String,
        enabled: bool,
    },
    Separator,
    /// Opens another menu (bookmark folders).
    Submenu {
        label: String,
        items: Vec<MenuItem>,
    },
}

/// Builds a popup menu with its submenus. Destroying it destroys them too.
///
/// # Safety
/// Call on the UI thread; the caller destroys the returned menu.
unsafe fn build_menu(items: &[MenuItem]) -> Option<HMENU> {
    // SAFETY: the caller's contract; labels outlive the AppendMenuW calls, which copy them.
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for item in items {
            let _ = match item {
                MenuItem::Item { id, label, enabled } => {
                    let state = if *enabled { MF_ENABLED } else { MF_GRAYED };
                    AppendMenuW(
                        menu,
                        MF_STRING | state,
                        *id as usize,
                        &HSTRING::from(label.as_str()),
                    )
                }
                MenuItem::Separator => AppendMenuW(menu, MF_SEPARATOR, 0, None),
                MenuItem::Submenu { label, items } => match build_menu(items) {
                    // The parent owns the submenu from here on.
                    Some(sub) => AppendMenuW(
                        menu,
                        MF_STRING | MF_POPUP,
                        sub.0 as usize,
                        &HSTRING::from(label.as_str()),
                    ),
                    None => continue,
                },
            };
        }
        Some(menu)
    }
}

/// Shows a popup menu at a client point — its top-right corner there when `right_align`, else
/// its top-left — and returns the chosen id. Runs a modal loop: call it without app state held.
pub fn show_popup_menu(
    hwnd: HWND,
    items: &[MenuItem],
    (x, y): (i32, i32),
    right_align: bool,
) -> Option<u32> {
    let mut pt = POINT { x, y };
    // SAFETY: the menu is created, shown modally and destroyed on this thread.
    unsafe {
        let _ = ClientToScreen(hwnd, &mut pt);
        let menu = build_menu(items)?;
        let align = if right_align {
            TPM_RIGHTALIGN
        } else {
            TPM_LEFTALIGN
        };
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | align | TPM_TOPALIGN,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        (cmd.0 != 0).then_some(cmd.0 as u32)
    }
}

/// Shows the window menu below the title bar's top-left corner (for Alt+Space).
pub fn show_window_menu_at_caption(hwnd: HWND, titlebar_height: i32) {
    let mut rc = RECT::default();
    // SAFETY: rc is a valid out-pointer.
    let _ = unsafe { GetWindowRect(hwnd, &mut rc) };
    show_window_menu(
        hwnd,
        rc.left + resize_border(hwnd),
        rc.top + titlebar_height,
    );
}

/// Whether the system menu key (Alt+Space) produced this `WM_SYSCOMMAND`.
pub fn is_window_menu_key(wparam: WPARAM, lparam: LPARAM) -> bool {
    (wparam.0 & 0xFFF0) as u32 == SC_KEYMENU && lparam.0 == ' ' as isize
}

/// Signed x/y packed into a mouse message's lparam.
pub fn point_from_lparam(lparam: LPARAM) -> (i32, i32) {
    (
        (lparam.0 & 0xFFFF) as i16 as i32,
        ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
    )
}

pub fn screen_to_client(hwnd: HWND, (x, y): (i32, i32)) -> (i32, i32) {
    let mut pt = POINT { x, y };
    // SAFETY: pt is a valid in/out pointer.
    let _ = unsafe { ScreenToClient(hwnd, &mut pt) };
    (pt.x, pt.y)
}

pub fn client_to_screen(hwnd: HWND, (x, y): (i32, i32)) -> (i32, i32) {
    let mut pt = POINT { x, y };
    // SAFETY: pt is a valid in/out pointer.
    let _ = unsafe { ClientToScreen(hwnd, &mut pt) };
    (pt.x, pt.y)
}

/// A borderless popup above `owner` that never takes activation, so the window that has the
/// keyboard (the address field) keeps it while the popup is clicked (address bar suggestions).
/// Rounded corners and a shadow on Windows 11.
pub fn create_popup(owner: HWND, class: PCWSTR, wndproc: WNDPROC) -> Result<HWND> {
    // SAFETY: class name is static; wndproc is a valid window procedure; the attribute pointer
    // references a local of the size passed.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: wndproc,
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err(Error::from_thread());
        }
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            class,
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            Some(owner),
            None,
            Some(instance),
            None,
        )?;
        let corners: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corners as *const _ as *const _,
            size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );
        Ok(hwnd)
    }
}

/// Moves a popup to `r` (screen pixels) and shows it without activating it.
pub fn show_popup(hwnd: HWND, r: Rect) {
    // SAFETY: hwnd is a window owned by this thread.
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            r.x,
            r.y,
            r.width,
            r.height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
    };
}

pub fn hide(hwnd: HWND) {
    // SAFETY: hwnd is a window owned by this thread.
    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
}

/// Sends all mouse input to the window until `release_mouse` (dragging a tab).
pub fn capture_mouse(hwnd: HWND) {
    // SAFETY: hwnd is a window owned by this thread.
    unsafe { SetCapture(hwnd) };
}

pub fn release_mouse() {
    // SAFETY: releases a capture held by this thread, if any.
    let _ = unsafe { ReleaseCapture() };
}

/// Gives the window keyboard focus.
pub fn focus(hwnd: HWND) {
    // SAFETY: hwnd is a window owned by this thread.
    let _ = unsafe { SetFocus(Some(hwnd)) };
}

/// Whether keyboard focus can be inside `hwnd` right now: it is the foreground window (the one
/// the user is typing into) and not minimized. Asked live: a window shown behind another app
/// never gets `WM_ACTIVATE`, so tracked activation state can be stale.
pub fn can_take_focus(hwnd: HWND) -> bool {
    // SAFETY: plain queries on window handles; a foreground window of another process is fine.
    unsafe {
        let foreground = GetForegroundWindow();
        !foreground.is_invalid()
            && GetAncestor(foreground, GA_ROOT) == hwnd
            && !IsIconic(hwnd).as_bool()
    }
}

pub fn has_focus(hwnd: HWND) -> bool {
    // SAFETY: GetFocus has no preconditions.
    unsafe { GetFocus() == hwnd }
}

/// The cursor position in client coordinates.
pub fn cursor_pos(hwnd: HWND) -> (i32, i32) {
    let mut pt = POINT::default();
    // SAFETY: pt is a valid out-pointer.
    let _ = unsafe { GetCursorPos(&mut pt) };
    screen_to_client(hwnd, (pt.x, pt.y))
}

/// Shows the text-selection cursor (for `WM_SETCURSOR` over text fields we draw).
pub fn set_ibeam_cursor() {
    // SAFETY: IDC_IBEAM is a system cursor; shared cursors need no cleanup.
    unsafe {
        if let Ok(cursor) = LoadCursorW(None, IDC_IBEAM) {
            SetCursor(Some(cursor));
        }
    }
}

/// Creates the child window that hosts the web views: the floating page card. Its rounded window
/// region clips the views' corners.
pub fn create_page_host(parent: HWND) -> Result<HWND> {
    let class = w!("DriftPageHost");
    // SAFETY: class name is static; page_host_proc is a valid window procedure.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(page_host_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err(Error::from_thread());
        }
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            w!(""),
            WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN,
            0,
            0,
            0,
            0,
            Some(parent),
            None,
            Some(instance),
            None,
        )
    }
}

extern "system" fn page_host_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        // The web views cover the host; never paint a background under them.
        WM_ERASEBKGND => LRESULT(1),
        // SAFETY: default handling for every other message.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Moves a child window and clips it to a rounded rectangle (`radius` 0 = square).
pub fn place_rounded(hwnd: HWND, r: Rect, radius: i32) {
    // SAFETY: hwnd is our child window; on success the system owns the region.
    unsafe {
        let _ = MoveWindow(hwnd, r.x, r.y, r.width, r.height, true);
        let region = (radius > 0)
            .then(|| CreateRoundRectRgn(0, 0, r.width + 1, r.height + 1, 2 * radius, 2 * radius));
        SetWindowRgn(hwnd, region, true);
    }
}

/// Requests one `WM_MOUSELEAVE` (or `WM_NCMOUSELEAVE` for the non-client area).
pub fn track_mouse_leave(hwnd: HWND, nonclient: bool) {
    let mut tme = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: if nonclient {
            TME_LEAVE | TME_NONCLIENT
        } else {
            TME_LEAVE
        },
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    // SAFETY: tme is fully initialised and hwnd belongs to this thread.
    let _ = unsafe { TrackMouseEvent(&mut tme) };
}

/// Whether "Choose your app mode" is Dark.
pub fn system_uses_dark_mode() -> bool {
    let mut value: u32 = 1;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: value/size point to valid locals of the declared size.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    status.is_ok() && value == 0
}

/// Extends the DWM frame over the whole client area and requests Mica. Returns whether Mica is on
/// (false on Windows 10 and early Windows 11, where the chrome paints a solid surface instead).
pub fn apply_backdrop(hwnd: HWND, dark: bool) -> bool {
    let dark_flag = BOOL::from(dark);
    let backdrop = DWMSBT_MAINWINDOW;
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    // SAFETY: attribute pointers reference locals of the exact size passed.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_flag as *const _ as *const _,
            size_of::<BOOL>() as u32,
        );
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &backdrop as *const _ as *const _,
            size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        )
        .is_ok()
    }
}

/// Validates the window's update region around `paint`, as `WM_PAINT` requires.
pub fn paint(hwnd: HWND, paint: impl FnOnce()) {
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: BeginPaint/EndPaint are paired on the window's own thread.
    unsafe { BeginPaint(hwnd, &mut ps) };
    paint();
    // SAFETY: ps was filled by the BeginPaint above.
    let _ = unsafe { EndPaint(hwnd, &ps) };
}

/// Marks `area` (physical pixels; `None` = everything) for repainting.
pub fn invalidate(hwnd: HWND, area: Option<Rect>) {
    let rc = area.map(|r| RECT {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    });
    // SAFETY: rc, if any, outlives the call; hwnd is a window owned by this thread.
    let _ = unsafe { InvalidateRect(Some(hwnd), rc.as_ref().map(|r| r as *const RECT), false) };
}

pub fn show(hwnd: HWND) {
    // SAFETY: hwnd is a window owned by this thread.
    let _ = unsafe { ShowWindow(hwnd, SW_SHOWDEFAULT) };
}

pub fn destroy(hwnd: HWND) {
    // SAFETY: hwnd is a window owned by this thread.
    let _ = unsafe { DestroyWindow(hwnd) };
}

pub fn set_title(hwnd: HWND, title: &str) {
    // SAFETY: the HSTRING outlives the call.
    let _ = unsafe { SetWindowTextW(hwnd, &HSTRING::from(title)) };
}

/// Client-area size in physical pixels.
pub fn client_size(hwnd: HWND) -> (i32, i32) {
    let mut rc = RECT::default();
    // SAFETY: rc is a valid out-pointer.
    let _ = unsafe { GetClientRect(hwnd, &mut rc) };
    (rc.right - rc.left, rc.bottom - rc.top)
}

pub fn dpi(hwnd: HWND) -> u32 {
    // SAFETY: hwnd is a valid window; returns 0 on failure, which we map to 96.
    match unsafe { GetDpiForWindow(hwnd) } {
        0 => 96,
        dpi => dpi,
    }
}

/// Moves/resizes the window to the rectangle Windows suggests in `WM_DPICHANGED`.
pub fn apply_suggested_rect(hwnd: HWND, rc: &RECT) {
    // SAFETY: hwnd is a window owned by this thread.
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            None,
            rc.left,
            rc.top,
            rc.right - rc.left,
            rc.bottom - rc.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    };
}

pub fn post(hwnd: HWND, msg: u32) {
    // SAFETY: posting to our own window; failure only means the window is gone.
    let _ = unsafe { PostMessageW(Some(hwnd), msg, WPARAM(0), LPARAM(0)) };
}

/// A `Send` function that posts `msg` to the window, for background threads to wake the UI
/// thread. Posting to a window that is gone fails harmlessly.
pub fn poster(hwnd: HWND, msg: u32) -> impl Fn() + Send + 'static {
    // HWND is a plain handle value; carry it across threads as an integer.
    let raw = hwnd.0 as isize;
    move || post(HWND(raw as *mut _), msg)
}

/// Starts (or restarts) a repeating `WM_TIMER` with the given id on the window's thread.
pub fn start_timer(hwnd: HWND, id: usize, interval_ms: u32) {
    // SAFETY: hwnd is a window owned by this thread; the timer dies with the window.
    unsafe { SetTimer(Some(hwnd), id, interval_ms, None) };
}

pub fn stop_timer(hwnd: HWND, id: usize) {
    // SAFETY: hwnd is a window owned by this thread; killing an absent timer is harmless.
    let _ = unsafe { KillTimer(Some(hwnd), id) };
}

/// A failed start destroys the main window, which posts `WM_QUIT`; a message box would see it and
/// close at once, before the user could read it.
fn drop_pending_quit() {
    let mut msg = MSG::default();
    // SAFETY: msg is a valid out-parameter; only WM_QUIT is removed from this thread's queue.
    let _ = unsafe { PeekMessageW(&mut msg, None, WM_QUIT, WM_QUIT, PM_REMOVE) };
}

pub fn error_dialog(owner: Option<HWND>, text: &str) {
    drop_pending_quit();
    // SAFETY: strings outlive the modal call.
    unsafe {
        MessageBoxW(
            owner,
            &HSTRING::from(text),
            w!("Drift"),
            MB_OK | MB_ICONERROR,
        );
    }
}

/// An error with a Yes/No question. True when the user picks Yes.
pub fn error_question(owner: Option<HWND>, text: &str) -> bool {
    drop_pending_quit();
    // SAFETY: strings outlive the modal call.
    let answer = unsafe {
        MessageBoxW(
            owner,
            &HSTRING::from(text),
            w!("Drift"),
            MB_YESNO | MB_ICONERROR,
        )
    };
    answer == IDYES
}
