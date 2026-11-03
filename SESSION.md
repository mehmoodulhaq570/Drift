# Drift — Session State

> Snapshot of where the project stands, for picking up work in a new session.
> **Last updated:** 2026-11-03 · **Version:** 0.2.0 · **Current milestone:** MVP 0.4 (next) — MVP 0.3 done (unreleased)

## Where we are

| Milestone | State |
|---|---|
| MVP 0 — Foundations | ✅ Done |
| MVP 0.1 — Engine Host | ✅ Done (one item open: multi-monitor DPI test) |
| Resource modes (ADR 0005) | ✅ Stages 1–6 done — decisions executed since 0.3; settings UI in 0.5 |
| MVP 0.2 — Native browser UI | ✅ Done — all acceptance criteria met (`docs/benchmarks/0.2.md`) |
| MVP 0.3 — Tab management | ✅ Done — all acceptance criteria met (`docs/benchmarks/0.3.md`) |
| MVP 0.4 – 1.0 | Planned |

## What we've done

### Planning and decisions
- Architecture and full MVP plan: `docs/ARCHITECTURE.md`; assistant guide: `.claude/CLAUDE.md`.
- ADRs in `docs/adr/` (0006: chrome hosting — layered address field, page host, queued window actions, popups):
  - **0001** Native chrome: Win32 custom frame + Direct2D/DirectWrite; native EDIT for text input;
    the window must **not** have `WS_SYSMENU` (DWM would draw duplicate caption buttons) — we build our own window menu.
  - **0002** WebView2 binding: `webview2-com` 0.39 (`windows-webview` lacks `TrySuspend`, process info, favicons).
  - **0003** Threading: UI thread owns all WebView2 objects; engine callbacks only enqueue events.
  - **0004** Tiered memory policy: ReduceMemory → Suspend → Discard; discard only under High pressure.
  - **0005** Resource modes: Performance · **Balanced (default)** · Memory Saver.

### Measurements
- **Spike A** (`docs/benchmarks/spike-a.md`): custom title bar, Mica, Snap Layouts, window menu, dark mode — all pass.
- **Spike B** (`docs/benchmarks/spike-b.md`), per idle background tab: ~165 MB hidden · ~50 MB Low target ·
  ~15 MB suspended · 0 discarded. Suspend frees RAM but **not commit**; only discard does. Resume ~ms, reload 2–3 s.
- **MVP 0.1 baseline** (`docs/benchmarks/0.1.md`, release, warm): window 34 ms · first page 0.78 s ·
  idle 75 MB group (drift.exe 2.4 MB).

### Design (approved v2)
- D-Wake monogram, Drift Indigo `#5B5BF0` (dark `#8E8EFF`), Segoe UI Variable.
- Classic layout with signature elements: tab pills in the title bar, centered pill address bar with site chip,
  "N sleeping" memory pill, floating page card on Mica.
- Spec: `docs/design/tokens.md` · Mockups: `design/*.dc.html` and the design canvas
  (https://claude.ai/artifact/DvjRtYpRM4XzXJD2TUAwwG).

### Code (`src/`)
- **app/** window wiring, message loop, logging, 5 s resource tick.
- **browser/** commands, address-bar resolution, shortcuts (pure, tested).
- **engine/** `Engine` trait + `WebView2Engine` (navigation, error pages, crash/browser-exit events, accelerators).
- **performance/** memory monitor, pressure classifier, policy, resource manager (pure parts tested).
- **storage/** `settings.toml` (atomic writes, `.bad` backup).
- **platform/**, **ui/**, **models/** helpers, address bar, layout, error pages, data types.
- **tabs/** `TabManager`: tab records, open/activate/close, neighbor selection (pure, tested).
- **ui/** (0.2) `theme.rs` (tokens), `chrome.rs` / `tab_strip.rs` / `toolbar.rs` (pure layout + hit test),
  `renderer.rs` (chrome painter), `icons.rs`, `url_display.rs`, `new_tab_page.rs`.
  The Direct2D wrapper lives in `platform/canvas.rs` so `unsafe` stays in `platform/`.
- **engine/** (0.2) multi-view, page-host parent, popups (`adopt_new_window`), history and full-screen events,
  virtual host for internal pages.
- **browser/** (0.2) `dispatcher.rs`: commands + engine events → tab state, engine calls and `Effect`s.
- **tabs/** (0.3) `lifecycle.rs` (state machine); **services/** `session_writer.rs`; **storage/** `session.rs`.
- Tests: **140 unit tests** passing (30 dispatcher tests on a fake engine); `cargo clippy -D warnings` clean.

## Open items from finished work

- [ ] Multi-monitor DPI test (100 % ↔ 200 %) — needs a second monitor.
- [ ] True cold-start measurement (after reboot).
- [ ] Tracker-blocking memory trial (Strict tracking prevention, renderer limit) — postponed to MVP 0.4.
- [ ] Address field: a URL longer than the field shows its end when selected (standard EDIT behaviour).

## MVP 0.2 — Native browser UI (done)

Goal: build the approved v2 design and support multiple tabs. Acceptance criteria: ARCHITECTURE.md §18 (all met).

1. ✅ **Custom frame** — `platform/window.rs`: no `WS_SYSMENU`, own window menu, Mica, Snap Layouts.
2. ✅ **Renderer + theme** — `platform/canvas.rs` + `ui/renderer.rs`, `ui/theme.rs` mirroring `docs/design/tokens.md`.
3. ✅ **Tab manager** — `tabs/manager.rs`; engine gained `destroy_view` / `set_visible` (views start hidden).
4. ✅ **Tab strip** — pills (active, hover, spinner, close), new-tab button, overflow shrink, middle-click close.
   Verified: 18 tabs open → 18 views; all closed → 0 views, window closes, no leftover WebView2 processes.
   Known gaps: favicons (globe placeholder), hidden overflow tabs only reachable once Ctrl+Tab lands (step 8),
   icons are Segoe Fluent glyphs, not the SVG set; hover/Snap Layouts/dark mode need a manual look.
   The native address bar is a layered child window: GDI on the Mica frame otherwise renders see-through.
5. ✅ **Toolbar** — `ui/toolbar.rs` (layout), `ui/icons.rs` (mockup SVGs as D2D paths), app menu (native popup).
   Address pill draws lock/warning + site chip + path (`ui/url_display.rs`); the native EDIT shows only while editing.
6. ✅ **Page card + progress bar** — views live in a page-host child window with a rounded region (ADR 0006);
   progress sweep/fade on the 2 dip above the card edge.
7. ✅ **New-tab page** — `assets/pages/newtab.html`, written to `%LOCALAPPDATA%\Drift\pages`, served as
   `https://drift.internal/` (virtual host mapping in every view).
8. ✅ **Shortcuts + popups** — tab shortcuts, F11 / page full screen; popups adopted via deferred
   `NewWindowRequested` + `SetNewWindow` (verified `window.opener` works).
9. 🚧 **Verify** — see `docs/benchmarks/0.2.md`. Passed: light visuals, 18-tab open/close (no leaks), full screen,
   popups, menu, clean shutdown, and with real mouse/keyboard input: dark mode, Snap Layouts, hover states,
   drag/double-click/right-click on the title bar, Ctrl shortcuts, typing in the address pill.
10. ✅ **Dispatcher** — tab/navigation logic moved from `app/` to `browser/dispatcher.rs` (returns `Effect`s for
   the window); 15 tests on `engine/fake.rs`.
11. ✅ **Startup** — engine first, show the window, then build the chrome: window shown −13 % vs. the 0.1 build
   (same-conditions A/B); idle CPU 0 ms in 30 s.
12. ✅ **Keyboard** — Tab / Shift+Tab through page ↔ toolbar (WebView2 `MoveFocusRequested`), focus ring, Enter/Space.

Known gaps: a URL longer than the field shows its end when selected (standard EDIT behaviour); favicons (globe placeholder); overflow tabs have no scroll arrows; the address field has no
suggestions; settings (search engine, theme override, homepage) are not in `settings.toml` yet.

## MVP 0.3 — Tab management (done)

1. ✅ **Lifecycle** — `tabs/lifecycle.rs` (all 70 state × trigger pairs tested); the dispatcher executes the
   policy through it. Engine: low memory target, TrySuspend/Resume, mute, audio and favicon events.
2. ✅ **Visuals** — dimmed tabs with a moon badge, speaker badge, "N sleeping" pill.
3. ✅ **Session** — `session.toml` written by `services/session_writer.rs` on every change; lazy restore.
4. ✅ **Tabs** — pinned tabs, drag to reorder, favicons (WIC → Direct2D), tab context menu, Ctrl+Shift+T.
5. ✅ **Verified** — `docs/benchmarks/0.3.md` (`scripts/bench-tabs.ps1`, `tests/pages/`).

Known gaps: camera/mic capture and unsaved form input are not detected (policy inputs stay false); window
bounds are not saved in the session; perceived resume time not measured; no scroll arrows for overflowing tabs.

## What to do next — MVP 0.4: Adaptive memory & performance

See ARCHITECTURE.md §18 (MVP 0.4): tune ADR 0005 timings and thresholds with benchmarks, process-group memory
(`GetProcessInfos`), `drift://performance`, Chrome/Edge comparison on the same site set.

## After that

- **MVP 0.5** — SQLite history/bookmarks/downloads, permissions, privacy, `drift://settings` (incl. resource modes).
- **1.0** — installer, default-browser registration, crash handling, accessibility, published benchmarks.

## How to resume

```sh
cargo test && cargo clippy --all-targets -- -D warnings   # confirm a green baseline
cargo run                                                 # current browser (0.2 chrome)
```

Read first: `.claude/CLAUDE.md` → `docs/ARCHITECTURE.md` §10 and §18 → `docs/design/tokens.md`.
Benchmarks: `pwsh scripts/bench.ps1` (startup, idle) and `pwsh scripts/bench-tabs.ps1` (memory per tab state).
Testing on the owner's PC: send input with posted window messages and capture with `PrintWindow`
(never steal focus or screenshot other apps). Posted key messages can't carry Ctrl/Shift state
(`GetKeyState`); when the owner asks for real-input tests, use `SendInput`/`keybd_event` with Drift in front and
capture only Drift's own window area.
