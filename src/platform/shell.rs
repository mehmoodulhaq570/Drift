//! Windows shell: the Downloads folder, choosing a folder or where to save a file, opening a
//! file, and showing it in File Explorer.
//! Opening and showing run on a short-lived thread: the shell can take a while (it may start
//! Explorer or the file's app), and the UI thread must not wait (CLAUDE.md).

use std::path::{Path, PathBuf};

use tracing::warn;
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
        },
        UI::{
            Shell::{
                ASSOCF_IS_PROTOCOL, ASSOCSTR_EXECUTABLE, AssocQueryStringW, FOLDERID_Downloads,
                FOS_FORCEFILESYSTEM, FOS_NOREADONLYRETURN, FOS_OVERWRITEPROMPT, FOS_PICKFOLDERS,
                FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog,
                ILCreateFromPathW, ILFree, IShellItem, KNOWN_FOLDER_FLAG,
                SHCreateItemFromParsingName, SHGetKnownFolderPath, SHOpenFolderAndSelectItems,
                SIGDN_FILESYSPATH, ShellExecuteW,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HSTRING, PWSTR, w},
};

/// The user's Downloads folder (it can be moved, so it is looked up, not built from the profile).
pub fn downloads_folder() -> Option<PathBuf> {
    // SAFETY: the returned string is CoTaskMem-allocated and freed here after copying it.
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_Downloads, KNOWN_FOLDER_FLAG(0), None).ok()?;
        let path = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const _));
        path.map(PathBuf::from)
    }
}

/// Asks for a folder (modal, owned by `owner`), starting in `start`. `None` if cancelled.
/// Runs a modal loop: call it with no app state borrowed.
pub fn pick_folder(owner: HWND, start: Option<&Path>) -> Option<PathBuf> {
    // SAFETY: COM is initialized on the UI thread; the dialog and items are COM objects released
    // on drop; the result string is CoTaskMem-allocated and freed after copying.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let options = dialog.GetOptions().ok()?;
        dialog
            .SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
            .ok()?;
        let _ = dialog.SetTitle(w!("Save downloads to"));
        if let Some(start) = start {
            let item: windows::core::Result<IShellItem> =
                SHCreateItemFromParsingName(&HSTRING::from(start), None);
            if let Ok(item) = item {
                let _ = dialog.SetFolder(&item);
            }
        }
        // Cancelling is an error result too.
        dialog.Show(Some(owner)).ok()?;
        let raw = dialog
            .GetResult()
            .ok()?
            .GetDisplayName(SIGDN_FILESYSPATH)
            .ok()?;
        let path = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const _));
        path.map(PathBuf::from)
    }
}

/// Asks where to save a download (the Windows Save dialog, modal, owned by `owner`), starting
/// with `suggested`'s folder and name. `None` if cancelled. Runs a modal loop: call it with no
/// app state borrowed.
pub fn save_file(owner: HWND, suggested: &Path) -> Option<PathBuf> {
    // SAFETY: COM is initialized on the UI thread; the dialog and items are COM objects released
    // on drop; the strings outlive the calls; the result string is CoTaskMem-allocated and freed
    // after copying.
    unsafe {
        let dialog: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let options = dialog.GetOptions().ok()?;
        dialog
            .SetOptions(options | FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM | FOS_NOREADONLYRETURN)
            .ok()?;
        if let Some(folder) = suggested.parent() {
            let item: windows::core::Result<IShellItem> =
                SHCreateItemFromParsingName(&HSTRING::from(folder), None);
            if let Ok(item) = item {
                let _ = dialog.SetFolder(&item);
            }
        }
        if let Some(name) = suggested.file_name() {
            let _ = dialog.SetFileName(&HSTRING::from(name));
        }
        // A name typed without an extension keeps the download's.
        if let Some(ext) = suggested.extension() {
            let _ = dialog.SetDefaultExtension(&HSTRING::from(ext));
        }
        // Cancelling is an error result too.
        dialog.Show(Some(owner)).ok()?;
        let raw = dialog
            .GetResult()
            .ok()?
            .GetDisplayName(SIGDN_FILESYSPATH)
            .ok()?;
        let path = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const _));
        path.map(PathBuf::from)
    }
}

/// Opens a file with its default app, as a double-click in Explorer would (Windows shows its own
/// warning for downloaded programs).
pub fn open(path: &Path) {
    let path = HSTRING::from(path);
    in_background(move || {
        // SAFETY: valid strings; called on a thread with COM initialized.
        let result = unsafe { ShellExecuteW(None, w!("open"), &path, None, None, SW_SHOWNORMAL) };
        // ShellExecuteW returns a value greater than 32 on success.
        if result.0 as usize <= 32 {
            warn!(code = result.0 as usize, "couldn't open the file");
        }
    });
}

/// Opens a web page in the default browser and waits for the hand-off, for use while Drift is
/// about to exit (a background thread could be cut off).
pub fn open_url_now(url: &str) {
    // When Drift is the default browser the page would start Drift again, so Edge opens it.
    let url = if is_default_browser() {
        HSTRING::from(format!("microsoft-edge:{url}"))
    } else {
        HSTRING::from(url)
    };
    // SAFETY: valid strings; the shell only reads them during the call.
    let result = unsafe { ShellExecuteW(None, w!("open"), &url, None, None, SW_SHOWNORMAL) };
    // ShellExecuteW returns a value greater than 32 on success.
    if result.0 as usize <= 32 {
        warn!(code = result.0 as usize, "couldn't open the page");
    }
}

/// Opens Windows' Default apps page at Drift's entry; the user picks Drift there (Windows doesn't
/// let a program make itself the default).
pub fn open_default_apps() {
    in_background(|| {
        // `registeredAppUser` names the value under HKCU\Software\RegisteredApplications that the
        // installer writes (installer/drift.wxs).
        let uri = w!("ms-settings:defaultapps?registeredAppUser=Drift");
        // SAFETY: valid strings; called on a thread with COM initialized.
        let result = unsafe { ShellExecuteW(None, w!("open"), uri, None, None, SW_SHOWNORMAL) };
        // ShellExecuteW returns a value greater than 32 on success.
        if result.0 as usize <= 32 {
            warn!(code = result.0 as usize, "couldn't open Default apps");
        }
    });
}

/// Whether `https` links open in this executable (a registry lookup).
pub fn is_default_browser() -> bool {
    let Ok(this) = std::env::current_exe() else {
        return false;
    };
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: buf and len describe a writable buffer that outlives the call.
    let found = unsafe {
        AssocQueryStringW(
            ASSOCF_IS_PROTOCOL,
            ASSOCSTR_EXECUTABLE,
            w!("https"),
            None,
            Some(PWSTR(buf.as_mut_ptr())),
            &mut len,
        )
    };
    if found.is_err() {
        return false;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let exe = String::from_utf16_lossy(&buf[..end]);
    exe.eq_ignore_ascii_case(&this.to_string_lossy())
}

/// Opens the file's folder in Explorer with the file selected.
pub fn show_in_folder(path: &Path) {
    let path = HSTRING::from(path);
    in_background(move || {
        // SAFETY: the item list comes from ILCreateFromPathW and is freed here; COM is initialized.
        unsafe {
            let item = ILCreateFromPathW(&path);
            if item.is_null() {
                warn!("couldn't find the file to show");
                return;
            }
            if let Err(e) = SHOpenFolderAndSelectItems(item, None, 0) {
                warn!(error = %e, "couldn't show the file in its folder");
            }
            ILFree(Some(item));
        }
    });
}

/// Runs a shell call on its own STA thread (shell calls need COM).
pub(super) fn in_background(work: impl FnOnce() + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("shell".into())
        .spawn(move || {
            // SAFETY: this new thread initializes COM once and uninitializes it on success.
            let com =
                unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
            work();
            if com.is_ok() {
                // SAFETY: balances the successful CoInitializeEx above.
                unsafe { CoUninitialize() };
            }
        });
    if let Err(e) = spawned {
        warn!(error = %e, "couldn't start a shell thread");
    }
}

/// Starts another Drift as an InPrivate window (ADR 0018). It inherits this process's
/// environment, so it uses the same data folder and engine options.
pub fn start_in_private_window() -> std::io::Result<()> {
    let exe = std::env::current_exe()?;
    std::process::Command::new(exe)
        .arg(IN_PRIVATE_ARG)
        .spawn()
        .map(drop)
}

/// The command-line switch of an InPrivate window.
pub const IN_PRIVATE_ARG: &str = "--inprivate";
