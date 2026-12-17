//! Drift — a lightweight, adaptive Windows browser built on WebView2.
//! Architecture: docs/ARCHITECTURE.md.

// Release builds are GUI apps; debug builds keep a console for log output.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod browser;
mod engine;
mod models;
mod performance;
mod platform;
mod services;
mod storage;
mod tabs;
mod ui;

use std::{process::ExitCode, time::Instant};

use browser::navigation::{self, SearchEngine};
use platform::paths::DriftPaths;

fn main() -> ExitCode {
    let started = Instant::now();
    // `drift.exe --inprivate [url]` is an InPrivate window (ADR 0018).
    let mut args = std::env::args().skip(1).peekable();
    let in_private = args
        .next_if(|a| a == platform::shell::IN_PRIVATE_ARG)
        .is_some();
    let paths = if in_private {
        DriftPaths::from_env().in_private()
    } else {
        DriftPaths::from_env()
    };
    if let Err(e) = paths.create_dirs() {
        platform::window::error_dialog(
            None,
            &format!("Drift couldn't create its data folder: {e}"),
        );
        return ExitCode::FAILURE;
    }
    if let Err(e) = app::logging::init(&paths.logs) {
        eprintln!("logging disabled: {e}");
    }
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        in_private,
        pid = std::process::id(),
        "Drift starting"
    );
    // Before anything else can panic (ADR 0019).
    let crashed = app::crash::begin(&paths);

    // `drift.exe <url or search>` opens that in a new tab after restoring the session.
    let open_url = args
        .next()
        .and_then(|arg| navigation::resolve(&arg, &SearchEngine::GOOGLE).ok())
        .map(|r| r.into_url());

    let result = app::run(paths, started, open_url, crashed);
    // A failed start is reported and ends on purpose; only a crash leaves the marker.
    app::crash::clean_exit();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(error = %e, "startup failed");
            platform::window::error_dialog(None, &e.to_string());
            ExitCode::FAILURE
        }
    }
}
