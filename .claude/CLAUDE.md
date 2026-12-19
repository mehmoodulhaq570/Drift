# Drift Browser

Custom Windows 10/11 desktop browser written in Rust, using Microsoft WebView2 as the rendering engine.
We build the browser itself (UI, tabs, navigation, storage, privacy, resource management); WebView2 renders pages.

Full architecture and MVP acceptance criteria: [docs/ARCHITECTURE.md](../docs/ARCHITECTURE.md) — read it before structural changes.

**Philosophy — "Balanced+":** performance first, memory efficiency second, stability always.
React to real memory pressure; never enforce a fixed RAM cap. Never claim savings we haven't measured.

## Tech stack

| Area | Choice |
|---|---|
| Language | Rust (stable, `x86_64-pc-windows-msvc`) |
| Windowing / UI | Win32 via the `windows` crate; chrome drawn with Direct2D + DirectWrite |
| Engine binding | `webview2-com` 0.39 (ADR 0002). Its `windows` dep pins ours (0.62) — upgrade both together |
| Storage | SQLite (`rusqlite`, bundled) for history/bookmarks/downloads; TOML for settings |
| Serialization | `serde` |
| Logging | `tracing` + `tracing-subscriber` |
| Errors | `thiserror` in modules, `anyhow` only in `main.rs` / app wiring |
| Background work | Plain threads or Tokio **only** inside services, never on the UI thread |

Do not add a dependency without a clear reason; prefer small, well-maintained crates.

## Architecture (layers, top depends on bottom only)

1. **ui/** — window, title bar, tab strip, toolbar, address bar, menus, settings UI
2. **browser/** (not `core`, which clashes with Rust's core crate) — commands, events, browser state, navigation/URL resolution, session
3. **tabs/** — tab records, lifecycle state machine, restoration
4. **services/** — history, bookmarks, downloads, permissions, privacy, search, settings
5. **performance/** — memory monitor, resource policy, suspension/discard decisions
6. **engine/** — the ONLY place that touches WebView2 types
7. **platform/** — Win32 helpers, DPI, paths, filesystem
8. **storage/** — SQLite + config file access
9. **models/** — plain shared data types (no behavior that touches Windows or WebView2)

### Hard rules

- **WebView2 types never leak out of `engine/`.** The rest of the app talks to an `Engine` trait / `TabId`-based API.
  `tabs/` knows "a tab", not "an ICoreWebView2Controller".
- **UI never manages WebView lifecycle directly.** UI emits a `Command`; browser/tabs decide; engine executes.
- **One shared `ICoreWebView2Environment`** and one user-data folder (`%LOCALAPPDATA%\Drift\User Data`). Never create per-tab environments.
  An InPrivate window is a second `drift.exe --inprivate` process with its own environment object on the same folder (ADR 0018).
- **Tab record ≠ live WebView.** A `BrowserTab` can exist with no controller (`NotCreated`, `Discarded`).
- **UI thread is sacred.** All WebView2 COM calls and callbacks happen on the STA UI thread inside the Win32 message loop. No blocking I/O there; push it to services.
- **No `unwrap()`/`expect()` in non-test code** except for true invariants, each with a comment explaining why.
- `unsafe` is confined to `platform/` and `engine/`, each block with a `// SAFETY:` comment.
- Browser chrome is native (Direct2D), not an HTML page inside a second WebView.
- The main window must **not** have `WS_SYSMENU` (DWM would paint duplicate caption buttons); we own the system menu (ADR 0001).
- Never hold a `RefCell`/state borrow across a WebView2 call — they can re-enter the window procedure (ADR 0003).

### Tab lifecycle

`NotCreated → Active ⇄ Background (Low memory target) → Sleeping (TrySuspend) → Discarded (controller closed) → restored on focus`

Measured per idle background tab (Spike B): ~165 MB hidden, ~50 MB Low, ~15 MB suspended, 0 discarded.
Discard only under Protect pressure (ADR 0004).

Resource modes (ADR 0005): Performance · **Balanced (default)** · Memory Saver, in `settings.toml`.
The policy in `src/performance/policy.rs` is pure and must stay that way — it returns decisions, never calls the engine.

Suspension is best-effort and does not guarantee memory reduction. Policies must be driven by measurements.

## Commands

```sh
cargo build                  # debug build
cargo run                    # launch Drift
cargo build --release
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt
```

Before finishing any task: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` must pass.

## Conventions

- Modules are added when their feature is implemented — no empty placeholder files.
- Unit tests live next to code (`#[cfg(test)] mod tests`); cross-module tests in `tests/`.
- Logic that doesn't need Windows (URL resolution, lifecycle state machine, resource policy) must be pure and unit-tested.
- Architecture decisions go in `docs/adr/NNNN-title.md` (short: context, decision, consequences).
- Design tokens live in `src/ui/theme.rs` and must match `docs/design/tokens.md`.

## Performance measurement

Always measure the **whole WebView2 process group** (browser, renderer, GPU, utility processes), not only `drift.exe`.
Metrics: cold/warm startup, idle RAM, RAM per extra tab, suspended-tab RAM, idle CPU, navigation time, restore time.
Compare against Chrome and Edge on the same machine, same site set, same tab count.

## Roadmap

- **MVP 0 Foundations**: done — Spikes A/B/C, ADRs 0001–0004, design v2 approved (D-Wake logo, Indigo `#5B5BF0`)
- **0.1 Engine Host**: done (`docs/benchmarks/0.1.md`); multi-monitor DPI test still open
- **0.2 Native browser UI**: done (`docs/benchmarks/0.2.md`, ADR 0006); UI is command-driven through `browser/dispatcher.rs`
- **0.3 Tab management**: done (`docs/benchmarks/0.3.md`) — lifecycle in `tabs/lifecycle.rs`, session in `session.toml`
- **0.4 Memory optimization**: done (`docs/benchmarks/0.4.md`, 1.0 targets in ARCHITECTURE.md §16.3)
- **0.5 Services**: done — history, bookmarks, downloads, permissions, privacy, settings page, InPrivate (ADRs 0008–0018)
- **0.9 Beta**: done — crash handling, installer, first run, jump list, signing step (ADRs 0019–0021); GitHub pre-release
- **1.0 Release** ← next: release checks (clean installs, soak test, code signing, published benchmarks)

## Out of scope (for now)

Own rendering/JS engine, custom networking stack, extensions, AI assistant, multiple WebView2 environments, memory tuning without profiling.
