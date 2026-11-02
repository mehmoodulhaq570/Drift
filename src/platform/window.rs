use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::Gdi::{COLOR_WINDOW, GetSysColorBrush},
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
    },
    core::{Error, HSTRING, PCWSTR, Result, w},
};

/// Registers the main window class and creates a hidden top-level window.
pub fn create_main_window(class: PCWSTR, title: &str, wndproc: WNDPROC) -> Result<HWND> {
    // SAFETY: class/title strings outlive the calls; wndproc is a valid `extern "system"` fn.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: wndproc,
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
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
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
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
    let _ = unsafe {
        PostMessageW(
            Some(hwnd),
            msg,
            windows::Win32::Foundation::WPARAM(0),
            windows::Win32::Foundation::LPARAM(0),
        )
    };
}

/// Starts a repeating `WM_TIMER` with the given id on the window's thread.
pub fn start_timer(hwnd: HWND, id: usize, interval_ms: u32) {
    // SAFETY: hwnd is a window owned by this thread; the timer dies with the window.
    unsafe { SetTimer(Some(hwnd), id, interval_ms, None) };
}

pub fn error_dialog(owner: Option<HWND>, text: &str) {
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
