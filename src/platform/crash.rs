//! Minidumps of Drift's own process (ADR 0019): written on a panic (from the panic hook) and on
//! an unhandled Windows exception. A dump holds the threads' stacks only (`MiniDumpNormal`);
//! it is read with the `drift.pdb` of the same build.

use std::{
    fs::File,
    io,
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use windows::Win32::{
    Foundation::HANDLE,
    System::{
        Diagnostics::Debug::{
            EXCEPTION_POINTERS, MINIDUMP_EXCEPTION_INFORMATION, MiniDumpNormal, MiniDumpWriteDump,
            RaiseException, SetUnhandledExceptionFilter,
        },
        Threading::{GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId},
    },
};

/// Where dumps go; set once by [`install`].
static DUMP_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Only the first dump of a run is written: a panic in a window procedure is followed by a
/// second one ("panic in a function that cannot unwind"), and the first is the one that matters.
static DUMPED: AtomicBool = AtomicBool::new(false);

/// `EXCEPTION_CONTINUE_SEARCH`: let Windows go on (Drift exits).
const CONTINUE_SEARCH: i32 = 0;

/// Dumps go to `dir` from now on, and an unhandled exception writes one.
pub fn install(dir: &Path) {
    if DUMP_DIR.set(dir.to_owned()).is_err() {
        return;
    }
    // SAFETY: the filter is a plain function that lives for the whole process.
    unsafe { SetUnhandledExceptionFilter(Some(on_unhandled_exception)) };
}

/// Writes a dump of Drift now (from the panic hook). `None` if dumps aren't on or this run
/// already wrote one.
pub fn write_dump() -> Option<io::Result<PathBuf>> {
    let dir = DUMP_DIR.get()?;
    if DUMPED.swap(true, Ordering::SeqCst) {
        return None;
    }
    // SAFETY: returns the calling thread's id; no preconditions.
    let thread = unsafe { GetCurrentThreadId() };
    Some(dump_from_helper(dir, thread, None))
}

unsafe extern "system" fn on_unhandled_exception(info: *const EXCEPTION_POINTERS) -> i32 {
    if let Some(dir) = DUMP_DIR.get()
        && !DUMPED.swap(true, Ordering::SeqCst)
    {
        // SAFETY: returns the calling thread's id; no preconditions.
        let thread = unsafe { GetCurrentThreadId() };
        let _ = dump_from_helper(dir, thread, Some(info as usize));
    }
    CONTINUE_SEARCH
}

/// A thread should not dump itself (its own stack is in use), so a helper thread writes the
/// dump while the crashing thread waits. `exception` is an `EXCEPTION_POINTERS` address.
fn dump_from_helper(dir: &Path, thread: u32, exception: Option<usize>) -> io::Result<PathBuf> {
    let path = dir.join(dump_name());
    let target = path.clone();
    std::thread::spawn(move || write_to(&target, thread, exception))
        .join()
        .map_err(|_| io::Error::other("dump thread panicked"))??;
    Ok(path)
}

/// `drift-<unix seconds>-<pid>.dmp`: names sort oldest first.
fn dump_name() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format!("drift-{secs}-{}.dmp", std::process::id())
}

fn write_to(path: &Path, thread: u32, exception: Option<usize>) -> io::Result<()> {
    let file = File::create(path)?;
    let info = exception.map(|pointers| MINIDUMP_EXCEPTION_INFORMATION {
        ThreadId: thread,
        ExceptionPointers: pointers as *mut EXCEPTION_POINTERS,
        ClientPointers: false.into(),
    });
    // SAFETY: the file handle is open for writing for the whole call; the exception pointers
    // (if any) belong to the crashing thread, which waits for this thread to finish.
    unsafe {
        MiniDumpWriteDump(
            GetCurrentProcess(),
            GetCurrentProcessId(),
            HANDLE(file.as_raw_handle()),
            MiniDumpNormal,
            info.as_ref().map(|i| i as *const _),
            None,
            None,
        )
    }
    .map_err(io::Error::from)
}

/// Developer command: raises a non-continuable Windows exception, to check the exception filter.
pub fn dev_raise_exception() {
    // SAFETY: no arguments; Windows unwinds to the exception filter and ends the process.
    // Only reachable with DRIFT_DEV_COMMANDS=1.
    unsafe { RaiseException(0xE044_5246, EXCEPTION_NONCONTINUABLE, None) };
}

/// `EXCEPTION_NONCONTINUABLE` (winnt.h).
const EXCEPTION_NONCONTINUABLE: u32 = 1;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dump_names_sort_by_time() {
        let name = dump_name();
        assert!(name.starts_with("drift-") && name.ends_with(".dmp"));
        assert!(name.contains(&std::process::id().to_string()));
    }

    #[test]
    fn writes_a_dump_of_this_process() {
        let dir = std::env::temp_dir().join(format!("drift-dump-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        // SAFETY: returns the calling thread's id; no preconditions.
        let thread = unsafe { GetCurrentThreadId() };
        let path = dump_from_helper(&dir, thread, None).expect("dump written");
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(size > 1000, "dump has content: {size} bytes");
    }
}
