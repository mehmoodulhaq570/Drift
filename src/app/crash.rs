//! Crash handling at the process level (ADR 0019): a run marker that tells the next start whether
//! Drift exited cleanly, the panic hook, and the dump folder.
//!
//! The marker is `crashes\running-<pid>`, written at startup and deleted on a clean exit
//! (including a Windows shutdown). A marker whose Drift process is gone means that run crashed.
//! InPrivate windows write no marker and no dumps (ADR 0018: nothing of their browsing is kept).

use std::{
    io,
    path::{Path, PathBuf},
    sync::Mutex,
};

use tracing::{error, info, warn};

use crate::platform::{crash, paths::DriftPaths, process::ProcessHandle};

/// Dumps kept in `crashes\` (newest first).
const KEEP_DUMPS: usize = 5;
const MARKER_PREFIX: &str = "running-";

/// This run's marker, deleted by [`clean_exit`].
static MARKER: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Starts crash handling for this run. Returns whether an earlier run didn't exit cleanly.
pub fn begin(paths: &DriftPaths) -> bool {
    install_panic_hook(!paths.in_private);
    if paths.in_private {
        return false;
    }
    crash::install(&paths.crashes);
    prune_dumps(&paths.crashes);
    let crashed = match take_stale_markers(&paths.crashes) {
        Ok(stale) => {
            for pid in &stale {
                warn!(pid, "an earlier Drift run didn't exit cleanly");
            }
            !stale.is_empty()
        }
        Err(e) => {
            warn!(error = %e, "couldn't read the run markers");
            false
        }
    };
    let marker = paths
        .crashes
        .join(format!("{MARKER_PREFIX}{}", std::process::id()));
    match std::fs::write(&marker, b"") {
        Ok(()) => *lock() = Some(marker),
        Err(e) => warn!(error = %e, "couldn't write the run marker"),
    }
    crashed
}

/// Drift is exiting normally (or Windows is shutting down): the next start isn't a crash.
pub fn clean_exit() {
    if let Some(marker) = lock().take()
        && let Err(e) = std::fs::remove_file(&marker)
    {
        warn!(error = %e, "couldn't delete the run marker");
    }
}

/// A panic only poisons this lock if it hit while the lock was held, which can't happen:
/// nothing in between can panic. The value stays usable either way.
fn lock() -> std::sync::MutexGuard<'static, Option<PathBuf>> {
    MARKER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Deletes the markers of runs that are gone and returns their process ids. A marker whose
/// process still runs belongs to another Drift window and stays.
fn take_stale_markers(dir: &Path) -> io::Result<Vec<u32>> {
    let own_exe = ProcessHandle::current().exe_name();
    let mut stale = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let Ok(name) = entry?.file_name().into_string() else {
            continue;
        };
        let Some(pid) = marker_pid(&name) else {
            continue;
        };
        if is_drift_running(pid, own_exe.as_deref()) {
            continue;
        }
        let _ = std::fs::remove_file(dir.join(&name));
        stale.push(pid);
    }
    Ok(stale)
}

fn marker_pid(name: &str) -> Option<u32> {
    name.strip_prefix(MARKER_PREFIX)?.parse().ok()
}

/// `pid` is a running Drift. A reused process id with another program isn't.
fn is_drift_running(pid: u32, own_exe: Option<&str>) -> bool {
    if pid == std::process::id() {
        return true;
    }
    ProcessHandle::open(pid).is_ok_and(|p| {
        p.is_running()
            && p.exe_name()
                .is_some_and(|name| own_exe.is_none_or(|own| name.eq_ignore_ascii_case(own)))
    })
}

fn prune_dumps(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let names = entries
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    for name in dumps_to_prune(names, KEEP_DUMPS) {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

/// Dumps beyond the newest `keep` (names start with the time, so they sort by age).
fn dumps_to_prune(mut names: Vec<String>, keep: usize) -> Vec<String> {
    names.retain(|n| n.starts_with("drift-") && n.ends_with(".dmp"));
    // Same-length numbers sort like text; a longer one is newer.
    names.sort_unstable_by(|a, b| b.len().cmp(&a.len()).then_with(|| b.cmp(a)));
    names.split_off(keep.min(names.len()))
}

/// Logs every panic with its backtrace and, with `dumps`, writes a minidump. A panic inside a
/// window procedure or a WebView2 callback then ends the process (it can't unwind there); the
/// marker stays, so the next start knows.
fn install_panic_hook(dumps: bool) {
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        let location = info.location().map(ToString::to_string).unwrap_or_default();
        let thread = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_owned();
        let backtrace = std::backtrace::Backtrace::force_capture();
        error!(message, location, thread, "panic\n{backtrace}");
        if dumps {
            match crash::write_dump() {
                Some(Ok(path)) => info!(path = %path.display(), "crash dump written"),
                Some(Err(e)) => error!(error = %e, "couldn't write a crash dump"),
                None => {}
            }
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_names_parse() {
        assert_eq!(marker_pid("running-1234"), Some(1234));
        assert_eq!(marker_pid("running-"), None);
        assert_eq!(marker_pid("drift-1-2.dmp"), None);
    }

    #[test]
    fn keeps_the_newest_dumps() {
        let names = [
            "drift-1700000000-1.dmp",
            "drift-999999999-2.dmp",
            "running-5",
            "drift-1700000500-3.dmp",
            "drift-1700000100-4.dmp",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            dumps_to_prune(names, 2),
            vec!["drift-1700000000-1.dmp", "drift-999999999-2.dmp"]
        );
    }

    #[test]
    fn markers_of_gone_runs_are_stale_and_live_ones_stay() {
        let dir = std::env::temp_dir().join(format!("drift-marker-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let own = format!("{MARKER_PREFIX}{}", std::process::id());
        // Process ids are multiples of 4 on Windows; this one is never a process.
        std::fs::write(dir.join("running-4294967293"), b"").expect("marker");
        std::fs::write(dir.join(&own), b"").expect("marker");
        let stale = take_stale_markers(&dir).expect("readable");
        let own_left = dir.join(&own).exists();
        let gone_left = dir.join("running-4294967293").exists();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(stale, vec![4_294_967_293]);
        assert!(own_left && !gone_left);
    }
}
