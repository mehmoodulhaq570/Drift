//! Daily log files in `%LOCALAPPDATA%\Drift\logs` (last 7 kept), plus stderr in debug builds.

use std::{fs::OpenOptions, io, path::Path, sync::Mutex};

use tracing_subscriber::{EnvFilter, fmt::writer::MakeWriterExt};

use crate::platform::clock;

const KEEP_LOG_FILES: usize = 7;

pub fn init(dir: &Path) -> io::Result<()> {
    prune(dir)?;
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(format!("drift-{}.log", clock::local_date())))?;
    let filter = EnvFilter::try_from_env("DRIFT_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(Mutex::new(file).and(io::stderr))
        .init();
    Ok(())
}

fn prune(dir: &Path) -> io::Result<()> {
    let names: Vec<String> = std::fs::read_dir(dir)?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    for name in to_prune(names, KEEP_LOG_FILES) {
        let _ = std::fs::remove_file(dir.join(name));
    }
    Ok(())
}

/// Log files beyond the newest `keep` (date-stamped names sort chronologically).
fn to_prune(mut names: Vec<String>, keep: usize) -> Vec<String> {
    names.retain(|n| n.starts_with("drift-") && n.ends_with(".log"));
    names.sort_unstable_by(|a, b| b.cmp(a));
    names.split_off(keep.min(names.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_newest_and_ignores_other_files() {
        let names = [
            "drift-2026-11-01.log",
            "drift-2026-10-30.log",
            "notes.txt",
            "drift-2026-11-02.log",
            "drift-2026-10-31.log",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            to_prune(names, 2),
            vec!["drift-2026-10-31.log", "drift-2026-10-30.log"]
        );
    }
}
