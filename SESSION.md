# Drift — Session State

> Snapshot of where the project stands, for picking up work in a new session.
> **Last updated:** 2026-11-02 · **Version:** 0.1.0 · **Current milestone:** MVP 0.2 (not started)

## Where we are

| Milestone | State |
|---|---|
| MVP 0 — Foundations | ✅ Done |
| MVP 0.1 — Engine Host | ✅ Done (one item open: multi-monitor DPI test) |
| Resource modes (stages 1–3 of ADR 0005) | ✅ Done — decisions logged, not yet executed |
| MVP 0.2 — Native browser UI | ⏭️ **Next** |
| MVP 0.3 – 1.0 | Planned |

## What we've done

### Planning and decisions
- Architecture and full MVP plan: `docs/ARCHITECTURE.md`; assistant guide: `.claude/CLAUDE.md`.
- ADRs in `docs/adr/`:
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
- Tests: **41 unit tests** passing; `cargo clippy -D warnings` clean.

## Open items from finished work

- [ ] Multi-monitor DPI test (100 % ↔ 200 %) — needs a second monitor.
- [ ] True cold-start measurement (after reboot).
- [ ] Tracker-blocking memory trial (Strict tracking prevention, renderer limit) — postponed to MVP 0.4.
- [ ] Commit the README, CHANGELOG, SESSION and version bump to 0.1.0.

## What to do next — MVP 0.2: Native browser UI

Goal: build the approved v2 design and support multiple tabs. Acceptance criteria: ARCHITECTURE.md §18.

1. **Custom frame** — port Spike A into `platform/window.rs`: no `WS_SYSMENU`, own window menu, Mica, Snap Layouts.
2. **Renderer + theme** — `ui/renderer.rs` (Direct2D/DirectWrite) and `ui/theme.rs` mirroring `docs/design/tokens.md`.
3. **Tab manager** — `tabs/manager.rs`: tab records, create/close/switch, one live view per tab (multi-view engine).
4. **Tab strip** — tab pills (active, hover, loading spinner, close), new-tab button, overflow shrink, middle-click close.
5. **Toolbar** — back, forward, reload/stop, centered address bar (restyled native EDIT) with site chip, menu button.
6. **Page card + progress bar** — content inset 8 dip with rounded corners; 2 dip indigo loading bar.
7. **New-tab page** — local "Where to next?" page via virtual host mapping.
8. **Shortcuts** — Ctrl+T, Ctrl+W, Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+1…9, F11; popups/`target=_blank` open as tabs.
9. **Verify** — visual review against the mockups (light + dark), 20-tab open/close with no leaked controllers,
   chrome idle CPU ≈ 0, startup within 10 % of the 0.1 baseline.

## After that

- **MVP 0.3** — execute the resource policy (hide → TrySuspend, close controller), sleeping/discarded tab visuals,
  "N sleeping" pill, session restore, pinned tabs, reopen closed tab.
- **MVP 0.4** — tune ADR 0005 timings/thresholds with benchmarks, `drift://performance`, Chrome/Edge comparison.
- **MVP 0.5** — SQLite history/bookmarks/downloads, permissions, privacy, `drift://settings` (incl. resource modes).
- **1.0** — installer, default-browser registration, crash handling, accessibility, published benchmarks.

## How to resume

```sh
cargo test && cargo clippy --all-targets -- -D warnings   # confirm a green baseline
cargo run                                                 # current browser (v0.1)
```

Read first: `.claude/CLAUDE.md` → `docs/ARCHITECTURE.md` §10 and §18 → `docs/design/tokens.md`.
Testing on the owner's PC: send input with posted window messages and capture with `PrintWindow`
(never steal focus or screenshot other apps).
