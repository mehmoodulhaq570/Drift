# Drift

**A lightweight, adaptive web browser for Windows, written in Rust.**

Drift uses Microsoft WebView2 (Chromium) to render web pages and builds everything else itself: the window,
navigation, tabs, storage, privacy controls and — its main focus — **adaptive memory management** that keeps
the tab you're using fast while putting the tabs you're not using to sleep.

> **Status: early development (v0.1.0).** Drift browses the web in a single tab with a temporary address bar.
> The designed interface, multiple tabs and tab sleeping arrive in the next milestones — see [Roadmap](#roadmap).

## Why Drift

- **Performance first, memory second, stability always.** Drift reacts to real memory pressure instead of
  enforcing a fixed RAM cap.
- **Measured, not claimed.** Every memory decision is based on benchmarks in [`docs/benchmarks/`](docs/benchmarks/).
  For example, an idle hidden tab costs ~165 MB; suspended, ~15 MB ([Spike B](docs/benchmarks/spike-b.md)).
- **Three resource modes:** Performance · **Balanced (default)** · Memory Saver ([ADR 0005](docs/adr/0005-resource-modes.md)).
- **Native Windows 11 look:** custom title bar, Mica, tab pills and a floating page card
  ([design tokens](docs/design/tokens.md)).

## Requirements

- Windows 10 or 11 (x64)
- [Microsoft Edge WebView2 Runtime](https://go.microsoft.com/fwlink/p/?LinkId=2124703) (preinstalled on Windows 11)
- To build: [Rust](https://rustup.rs) stable with the `x86_64-pc-windows-msvc` toolchain and the
  Visual Studio C++ build tools

## Build and run

```sh
cargo run                      # debug build, opens the home page
cargo run -- example.com       # open an address
cargo run -- "rust ownership"  # or a search
cargo build --release          # optimized build: target/release/drift.exe
```

## Using Drift (v0.1)

| Action | Shortcut |
|---|---|
| Focus the address bar | Ctrl+L · Alt+D · F6 |
| Go / search | Type, then Enter (Esc reverts) |
| Back / forward | Alt+← / Alt+→ (or mouse/keyboard back and forward keys) |
| Reload / hard reload | F5 · Ctrl+R / Ctrl+F5 · Ctrl+Shift+R |
| Stop loading | Esc |

Failed pages and crashed pages show a Drift error page with **Try again**. If WebView2's browser process dies,
Drift restarts its engine and reloads the page.

## Settings and data

Everything lives in `%LOCALAPPDATA%\Drift\`:

| Path | Contents |
|---|---|
| `settings.toml` | Preferences — edit while Drift is closed (a settings page comes in v0.5) |
| `User Data\` | WebView2 profile: cookies, cache, site storage |
| `logs\drift-YYYY-MM-DD.log` | Daily logs, last 7 kept. Set `DRIFT_LOG=debug` for more detail |

Choose a resource mode in `settings.toml`:

```toml
[resource_preferences]
mode = "balanced"            # "performance" | "balanced" | "memory_saver"
automatic_tab_suspension = true
protect_pinned_tabs = true
protect_audio_tabs = true
```

## Project layout

```
src/
├─ main.rs          Entry point: data folders, logging, start the app
├─ app/             Wiring: window, engine and tab state; message loop; logging
├─ browser/         Pure logic: commands, address-bar resolution, shortcuts
├─ engine/          Engine trait + WebView2 implementation (the only WebView2 code)
├─ performance/     Memory monitor, pressure levels, resource policy
├─ storage/         settings.toml
├─ platform/        Win32 helpers: window, DPI, keyboard, paths
├─ ui/              Address bar, layout, error pages
└─ models/          Plain shared data types
design/             Design canvas source (mockups)
docs/               Architecture, ADRs, benchmarks, design tokens
examples/           Spikes A (custom frame) and B (memory measurement)
scripts/            bench.ps1, check-orphans.ps1
```

Start with [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md). Key decisions are recorded in
[`docs/adr/`](docs/adr/).

## Development

```sh
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
pwsh scripts/bench.ps1 -Runs 5          # startup + idle-memory baseline (release build)
pwsh scripts/check-orphans.ps1          # no WebView2 processes left after closing Drift
cargo run --example spike_a_frame       # custom title bar prototype
cargo run --release --example spike_b_memory -- 30   # tab memory per lifecycle state
```

All three checks (format, clippy, tests) must pass before a change is done; CI runs them on Windows.

## Roadmap

| Version | Milestone | Status |
|---|---|---|
| 0.0 | Foundations: spikes, ADRs, design direction | Done |
| **0.1** | **Engine Host: window, WebView2, navigation, errors, clean shutdown** | **Done** |
| 0.2 | Native UI: custom title bar, tab pills, toolbar, address bar, multiple tabs | Next |
| 0.3 | Tab management: sleeping, discarding, session restore, pinned tabs | Planned |
| 0.4 | Memory performance: tuned policies, `drift://performance`, Chrome/Edge comparison | Planned |
| 0.5 | Services: history, bookmarks, downloads, permissions, privacy, settings page | Planned |
| 1.0 | Release: installer, default browser, crash handling, accessibility | Planned |

Details and acceptance criteria: [ARCHITECTURE.md §18](docs/ARCHITECTURE.md#18-mvp-roadmap).
Release notes: [CHANGELOG.md](CHANGELOG.md).

## License

Not yet licensed — all rights reserved.
