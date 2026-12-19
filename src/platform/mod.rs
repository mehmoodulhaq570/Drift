//! Thin, safe wrappers over the Win32 APIs Drift needs. All `unsafe` Win32 calls outside the
//! engine live here.

pub mod canvas;
pub mod clock;
pub mod crash;
pub mod instance;
pub mod jump_list;
pub mod keyboard;
pub mod paths;
pub mod process;
pub mod shell;
pub mod window;

use windows::Win32::{
    System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
    UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
};

/// Per-thread COM apartment for the UI thread; uninitialises on drop.
pub struct ComApartment(());

impl ComApartment {
    /// Initialises an STA, as WebView2 requires for the thread that hosts it.
    pub fn init_ui_thread() -> windows::core::Result<Self> {
        // SAFETY: called on the UI thread before any COM use; balanced by Drop.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        Ok(Self(()))
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        // SAFETY: balances the successful CoInitializeEx in `init_ui_thread`.
        unsafe { CoUninitialize() };
    }
}

/// Per-monitor DPI awareness. The embedded manifest already sets it; this covers builds
/// without the manifest (tests, examples). Failure means it is already set.
pub fn enable_per_monitor_dpi() {
    // SAFETY: no preconditions; must run before the first window is created.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}
