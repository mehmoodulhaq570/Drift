# Changelog

All notable changes to Drift are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and Drift uses
[Semantic Versioning](https://semver.org/) (pre-1.0: minor versions are milestones).

## [Unreleased]

### Added
- Custom window frame (ADR 0001): tabs in the title bar over Mica (solid fallback on Windows 10),
  Drift-drawn minimize/maximize/close buttons with Snap Layouts, native resize borders, and the window menu
  on right-click of the title bar and Alt+Space. Follows the Windows light/dark setting.
- Direct2D/DirectWrite chrome renderer; design tokens v2 in `src/ui/theme.rs`.
- Multiple tabs: tab pills with active/hover states, close button, loading spinner, D-Wake logo,
  new-tab (+) button, middle-click to close, overflow shrink that keeps the active tab visible.
  Closing the last tab closes the window. A view is created the first time a tab is shown; only the
  active tab's view is visible.
- Resource modes — **Performance**, **Balanced (default)**, **Memory Saver** — stored in
  `%LOCALAPPDATA%\Drift\settings.toml` and created with defaults on first run ([ADR 0005](docs/adr/0005-resource-modes.md)).
- Memory monitor: samples memory load, commit charge and Windows' low-memory signal every 5 seconds.
- Memory pressure levels (Normal / Elevated / High) with hysteresis and two-sample confirmation.
- Resource policy: per-tab decisions (keep alive, reduce memory, suspend, discard) with protections for the
  active, loading, capturing, pinned and audible tabs, and a per-tick discard budget (least recently used first).
  Decisions are logged only; they are executed once multiple tabs exist (v0.3).
- `settings.toml` is written atomically; an invalid file is kept as `settings.toml.bad` and replaced with defaults.

## [0.1.0] — 2026-11-02 — Engine Host

### Added
- Native Win32 window hosting one WebView2 tab, with Per-Monitor V2 DPI awareness via an embedded manifest.
- Shared WebView2 environment in `%LOCALAPPDATA%\Drift\User Data`; startup check for the WebView2 Runtime
  with an install link if it is missing.
- Address bar: typed addresses open directly (`https://` added, `http://` for localhost and IP addresses),
  anything else searches Google; `javascript:`, `vbscript:` and `data:` are rejected.
- Keyboard shortcuts: Ctrl+L / Alt+D / F6, Alt+← / Alt+→, F5 / Ctrl+R, Ctrl+F5 / Ctrl+Shift+R, Esc —
  working both in the address bar and inside web pages.
- Drift-styled error pages (offline, site not found, can't connect, timeout, certificate, crashed,
  not responding) with a **Try again** button.
- Recovery: a crashed page shows an error page and F5 reloads it; if WebView2's browser process exits,
  Drift restarts its engine and reloads the page.
- Clean shutdown with no leftover WebView2 processes (verified over 10 consecutive runs).
- Daily log files in `%LOCALAPPDATA%\Drift\logs` (7 kept), filter with `DRIFT_LOG`.
- Baseline benchmark script `scripts/bench.ps1` and results in `docs/benchmarks/0.1.md`
  (median: window 34 ms, first page 0.78 s, idle 75 MB across all processes).

## [0.0.0] — 2026-11-02 — Foundations

### Added
- Architecture and MVP plan (`docs/ARCHITECTURE.md`) and project guide (`.claude/CLAUDE.md`).
- Spike A: custom title bar with Mica, Snap Layouts and a WebView2 below it (`examples/spike_a_frame.rs`).
- Spike B: measured tab memory per lifecycle state (`examples/spike_b_memory.rs`, `docs/benchmarks/spike-b.md`).
- Decisions: ADR 0001 (native Direct2D chrome), 0002 (`webview2-com` binding), 0003 (threading model),
  0004 (tiered tab memory policy).
- Design v2: D-Wake monogram, Drift Indigo `#5B5BF0`, floating page card (`docs/design/tokens.md`, `design/`).
- CI on Windows: format, clippy, tests, release build.

[Unreleased]: #unreleased
[0.1.0]: #010--2026-11-02--engine-host
[0.0.0]: #000--2026-11-02--foundations
