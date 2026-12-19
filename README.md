# Drift

**A lightweight, adaptive web browser for Windows, written in Rust.**

Drift uses Microsoft WebView2 (Chromium) to render web pages and builds everything else itself: the window,
navigation, tabs, storage, privacy controls and — its main focus — **adaptive memory management** that keeps
the tab you're using fast while putting the tabs you're not using to sleep.

> **Status: beta (v0.9.0).** Drift has its designed interface, puts background tabs to sleep, restores your
> tabs after a restart or a crash, and has history, bookmarks, downloads, site permissions, privacy controls,
> InPrivate windows, a settings page, crash handling and an installer. Next: release checks for 1.0 (clean
> installs, a long soak test, code signing) — see [Roadmap](#roadmap).

## Why Drift

- **Performance first, memory second, stability always.** Drift reacts to real memory pressure instead of
  enforcing a fixed RAM cap.
- **Measured, not claimed.** Every memory decision is based on benchmarks in [`docs/benchmarks/`](docs/benchmarks/).
  In Drift 0.3, a background tab costs ~149 MB while running, ~15 MB asleep and nothing once discarded
  ([0.3 benchmark](docs/benchmarks/0.3.md)). In Drift 0.4, with 10 tabs left alone for 11 minutes, Drift used
  466 MB against 1724 MB for Edge and 1826 MB for Chrome ([0.4 benchmark](docs/benchmarks/0.4.md)).
- **Three resource modes:** Performance · **Balanced (default)** · Memory Saver ([ADR 0005](docs/adr/0005-resource-modes.md)).
- **Native Windows 11 look:** custom title bar, Mica, tab pills and a floating page card
  ([design tokens](docs/design/tokens.md)).

## Requirements

- Windows 10 or 11 (x64)
- [Microsoft Edge WebView2 Runtime](https://go.microsoft.com/fwlink/p/?LinkId=2124703) (preinstalled on Windows 11)
- To build: [Rust](https://rustup.rs) stable with the `x86_64-pc-windows-msvc` toolchain and the
  Visual Studio C++ build tools

## Install

Download `DriftSetup-<version>.exe` from [Releases](https://github.com/mehmoodulhaq570/Drift/releases) and
run it. It installs Drift for your Windows account (no admin prompt) and installs the WebView2 Runtime if
it is missing. The beta is not code-signed: if SmartScreen says "Windows protected your PC", choose
More info, then Run anyway. Uninstall from Settings > Apps; your profile in `%LOCALAPPDATA%\Drift` is kept.

## Build and run

```sh
cargo run                      # debug build: restores your tabs, or opens the new-tab page
cargo run -- example.com       # also open an address, in a new tab
cargo run -- "rust ownership"  # or a search
cargo build --release          # optimized build: target/release/drift.exe
```

## Using Drift (v0.9)

| Action | Shortcut |
|---|---|
| New tab / close tab | Ctrl+T / Ctrl+W · Ctrl+F4 (or the + button, × on a tab, middle-click a tab) |
| Reopen closed tab | Ctrl+Shift+T (the last 25 are kept) |
| Tab menu: pin, mute, put to sleep, duplicate, close others / to the right | Right-click a tab |
| Reorder tabs | Drag a tab |
| Next / previous tab | Ctrl+Tab · Ctrl+PgDn / Ctrl+Shift+Tab · Ctrl+PgUp |
| Go to tab 1–8 / last tab | Ctrl+1 … Ctrl+8 / Ctrl+9 |
| Focus the address bar | Ctrl+L · Alt+D · F6 (or click the address pill) |
| Go / search | Type, then Enter (Esc reverts) |
| Back / forward | Alt+← / Alt+→ (or the toolbar buttons, mouse/keyboard back and forward keys) |
| Reload / hard reload | F5 · Ctrl+R / Ctrl+F5 · Ctrl+Shift+R |
| Stop loading | Esc |
| Full screen | F11 |
| App menu | Alt+F (or ⋯) |
| Move through the toolbar | Tab / Shift+Tab, then Enter or Space |
| History / downloads | Ctrl+H / Ctrl+J |
| Bookmark this page / bookmarks bar / bookmarks manager | Ctrl+D / Ctrl+Shift+B / Ctrl+Shift+O |
| Find on page / print | Ctrl+F / Ctrl+P |
| Zoom in / out / reset | Ctrl++ / Ctrl+- / Ctrl+0 (saved per site) |
| New InPrivate window | Ctrl+Shift+N |

Links that open a new window (`target=_blank`, `window.open`) open as a tab next to the page that opened them.
Drift follows the Windows light/dark setting.

Failed pages and crashed pages show a Drift error page with **Try again**. If WebView2's browser process dies,
Drift restarts its engine and reloads the page.

### Tabs and memory

- **Background tabs sleep.** A tab you leave first runs with a low memory target, then is suspended — its page
  stays exactly as it was and wakes in milliseconds when you return. Sleeping tabs are dimmed with a moon, and
  the toolbar shows how many are asleep ("2 sleeping"). Only under high memory pressure are tabs discarded;
  a discarded tab reloads its page when you open it.
- **Some tabs never sleep:** the tab you're on, tabs that are loading, tabs playing audio (even muted) and
  pinned tabs.
- **Your tabs come back.** Drift saves your tabs on every change, so they return after a restart — or after a
  crash. Only the tab you were on loads at startup; the others load when you open them. After a crash, a
  note under the address bar says so; with the startup setting "New tab" it offers to restore your tabs.
- How soon tabs sleep depends on the resource mode and on memory pressure (Balanced: 10 minutes, 1 minute when
  memory is tight — [ADR 0005](docs/adr/0005-resource-modes.md)).

## Settings and data

Everything lives in `%LOCALAPPDATA%\Drift\`:

| Path | Contents |
|---|---|
| `settings.toml` | Preferences — change them on `drift://settings` (⋯ → Settings) |
| `drift.db` | History, bookmarks, downloads list, site permissions and zoom levels (SQLite) |
| `session.toml` | Your open tabs, saved on every change and restored at startup |
| `User Data\` | WebView2 profile: cookies, cache, site storage |
| `pages\` | Drift's internal pages (the new-tab page) |
| `crashes\` | Crash dumps (last 5) and run markers; dumps stay on this computer |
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
├─ app/             Wiring: window, chrome and address field; applies dispatcher effects; message loop
├─ browser/         Dispatcher (commands + engine events → tabs), address resolution, shortcuts, error pages
├─ tabs/            Tab records and order; lifecycle state machine (active, background, sleeping, discarded)
├─ services/        Background work: the session writer
├─ engine/          Engine trait + WebView2 implementation (the only WebView2 code) + fake for tests
├─ performance/     Memory monitor, pressure levels, resource policy
├─ storage/         settings.toml, session.toml
├─ platform/        Win32 helpers: custom frame, Direct2D canvas, keyboard, paths
├─ ui/              Chrome layout and painting, design tokens, icons, address field, new-tab page
└─ models/          Plain shared data types
design/             Design canvas source (mockups)
docs/               Architecture, ADRs, benchmarks, design tokens
examples/           Spikes A (custom frame) and B (memory measurement)
assets/             App manifest, new-tab page
scripts/            bench.ps1, bench-tabs.ps1, check-orphans.ps1
tests/pages/        Test pages for manual acceptance checks (page state, audio)
```

Start with [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md). Key decisions are recorded in
[`docs/adr/`](docs/adr/).

## Development

```sh
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
pwsh scripts/bench.ps1 -Runs 5          # startup + idle-memory baseline (release build)
pwsh scripts/bench-tabs.ps1             # memory per tab state: running, low target, sleeping, discarded
pwsh scripts/check-orphans.ps1          # no WebView2 processes left after closing Drift
cargo run --example spike_a_frame       # custom title bar prototype
cargo run --release --example spike_b_memory -- 30   # tab memory per lifecycle state
```

All three checks (format, clippy, tests) must pass before a change is done; CI runs them on Windows.

`DRIFT_DEV_COMMANDS=1` enables developer commands (posted window messages that sleep, discard or switch tabs)
and pauses the automatic policy, so benchmarks control the tab states themselves. Never set it for normal use.

## Roadmap

| Version | Milestone | Status |
|---|---|---|
| 0.0 | Foundations: spikes, ADRs, design direction | Done |
| 0.1 | Engine Host: window, WebView2, navigation, errors, clean shutdown | Done |
| 0.2 | Native UI: custom title bar, tab pills, toolbar, address bar, multiple tabs | Done |
| 0.3 | Tab management: sleeping, discarding, session restore, pinned tabs | Done |
| 0.4 | Memory performance: tuned policies, `drift://performance`, Chrome/Edge comparison | Done |
| 0.5 | Services: history, bookmarks, downloads, permissions, privacy, settings page, InPrivate | Done |
| **0.9** | **Beta: installer, default browser, crash handling, first run, jump list** | **Done** |
| 1.0 | Release checks: clean installs, soak test, code signing, published benchmarks | Next |

Details and acceptance criteria: [ARCHITECTURE.md §18](docs/ARCHITECTURE.md#18-mvp-roadmap).
Release notes: [CHANGELOG.md](CHANGELOG.md).

## License

Licensed under the [Apache License, Version 2.0](LICENSE). See [NOTICE](NOTICE).
The setup includes the licenses of the Rust crates Drift uses (`THIRD-PARTY-NOTICES.html`).
