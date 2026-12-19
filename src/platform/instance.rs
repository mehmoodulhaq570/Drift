//! One Drift process per profile (ADR 0020). The first process claims a named mutex for its
//! user-data folder and tags its main window; a later `drift.exe <url>` (a link clicked in another
//! program once Drift is the default browser) hands its argument to that window with
//! `WM_COPYDATA` and exits. InPrivate processes don't take part.

use std::{path::Path, thread, time::Duration};

use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, WPARAM,
        },
        System::{DataExchange::COPYDATASTRUCT, Threading::CreateMutexW},
        UI::WindowsAndMessaging::{
            ASFW_ANY, AllowSetForegroundWindow, FindWindowExW, GetPropW, IsIconic,
            SMTO_ABORTIFHUNG, SW_RESTORE, SendMessageTimeoutW, SetForegroundWindow, SetPropW,
            ShowWindow, WM_COPYDATA,
        },
    },
    core::{HSTRING, w},
};

/// `COPYDATASTRUCT::dwData` of a forwarded command line ("DRFT").
pub const COPYDATA_OPEN: usize = 0x4452_4654;
/// The main window class (`app::message_loop`).
const MAIN_CLASS: windows::core::PCWSTR = w!("DriftMainWindow");
/// Window property holding the profile key on the main window of the profile's first process.
const PROFILE_PROP: windows::core::PCWSTR = w!("DriftProfile");

/// Held by the first process of a profile until it exits.
pub struct Primary(HANDLE);

impl Drop for Primary {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateMutexW and is closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub enum Claim {
    Primary(Primary),
    /// Another process already runs this profile.
    Secondary,
}

/// Claims the profile in `user_data`. If the mutex can't be created at all, this process acts
/// as the first one (the old behaviour) rather than refusing to start.
pub fn claim(user_data: &Path) -> Claim {
    let name = HSTRING::from(format!("Local\\Drift-{:08x}", profile_key(user_data)));
    // SAFETY: a named mutex with default security; the name outlives the call.
    match unsafe { CreateMutexW(None, false, &name) } {
        // SAFETY: GetLastError is read right after the call that set it.
        Ok(handle) if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS => {
            // SAFETY: we own this handle and don't need it.
            let _ = unsafe { CloseHandle(handle) };
            Claim::Secondary
        }
        Ok(handle) => Claim::Primary(Primary(handle)),
        Err(e) => {
            tracing::warn!(error = %e, "single-instance mutex unavailable");
            Claim::Primary(Primary(HANDLE::default()))
        }
    }
}

/// Marks `hwnd` as the main window of the profile in `user_data`, so later processes find it.
pub fn tag_main_window(hwnd: HWND, user_data: &Path) {
    let key = profile_key(user_data) as usize;
    // SAFETY: hwnd is our window; the property holds a plain number, not a real handle, and is
    // removed by Windows when the window is destroyed.
    let _ = unsafe { SetPropW(hwnd, PROFILE_PROP, Some(HANDLE(key as *mut _))) };
}

/// Hands `arg` (a URL, file path or search text; empty = just a new tab) to the profile's
/// running Drift. Waits up to 10 s for its window, which may still be starting. `false` if no
/// running Drift took it.
pub fn forward(user_data: &Path, arg: &str) -> bool {
    let key = profile_key(user_data) as usize;
    let text: Vec<u16> = arg.encode_utf16().collect();
    for _ in 0..100 {
        if let Some(hwnd) = find_main_window(key) {
            let data = COPYDATASTRUCT {
                dwData: COPYDATA_OPEN,
                cbData: (text.len() * 2) as u32,
                lpData: text.as_ptr() as *mut _,
            };
            let mut result = 0usize;
            // SAFETY: `data` and `text` outlive the synchronous send; WM_COPYDATA copies the bytes
            // into the receiver. Letting the other process take the foreground is what a click
            // on a link expects.
            let sent = unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                SendMessageTimeoutW(
                    hwnd,
                    WM_COPYDATA,
                    WPARAM(0),
                    LPARAM(&data as *const _ as isize),
                    SMTO_ABORTIFHUNG,
                    10_000,
                    Some(&mut result),
                )
            };
            return sent.0 != 0 && result == 1;
        }
        thread::sleep(Duration::from_millis(100));
    }
    false
}

/// Reads a forwarded argument from a `WM_COPYDATA` `lparam`; `None` if it isn't ours.
///
/// # Safety
/// `lparam` must be the `lparam` of a `WM_COPYDATA` message being handled right now.
pub unsafe fn read_forwarded(lparam: LPARAM) -> Option<String> {
    // SAFETY: per the caller, lparam points to a COPYDATASTRUCT valid during the message.
    let data = unsafe { (lparam.0 as *const COPYDATASTRUCT).as_ref()? };
    if data.dwData != COPYDATA_OPEN || data.cbData % 2 != 0 {
        return None;
    }
    if data.cbData == 0 {
        return Some(String::new());
    }
    // SAFETY: cbData bytes at lpData, an even count, as checked above.
    let units =
        unsafe { std::slice::from_raw_parts(data.lpData as *const u16, data.cbData as usize / 2) };
    Some(String::from_utf16_lossy(units))
}

/// Brings `hwnd` to the front: restored if minimized, then foreground.
pub fn bring_to_front(hwnd: HWND) {
    // SAFETY: hwnd is our own window. SetForegroundWindow may be refused; the taskbar then flashes.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

fn find_main_window(key: usize) -> Option<HWND> {
    let mut after = None;
    loop {
        // SAFETY: plain top-level window enumeration by class.
        let hwnd = unsafe { FindWindowExW(None, after, MAIN_CLASS, None) }.ok()?;
        // SAFETY: reading a property of another window is allowed.
        if unsafe { GetPropW(hwnd, PROFILE_PROP) }.0 as usize == key {
            return Some(hwnd);
        }
        after = Some(hwnd);
    }
}

/// A non-zero key for a user-data folder (FNV-1a of its lower-case path), so test profiles and
/// the real profile don't see each other.
fn profile_key(user_data: &Path) -> u32 {
    let path = user_data.to_string_lossy().to_lowercase();
    let mut hash: u32 = 0x811c_9dc5;
    for b in path.trim_end_matches('\\').bytes() {
        hash ^= u32::from(b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_key_ignores_case_and_trailing_separator() {
        let a = profile_key(Path::new(r"C:\Users\A\AppData\Local\Drift\User Data"));
        let b = profile_key(Path::new(r"c:\users\a\appdata\local\drift\user data\"));
        assert_eq!(a, b);
        assert_ne!(a, 0);
        assert_ne!(a, profile_key(Path::new(r"C:\Scratch\Drift\User Data")));
    }
}
