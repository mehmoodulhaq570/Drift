# Drift — Session State

> Snapshot of where the project stands, for picking up work in a new session.
> **Last updated:** 2026-11-18 · **Version:** 0.3.0 (0.4 work on branch `0.4`, not merged to `main`)
> · **Current milestone:** MVP 0.4 — steps 1, 2, 4, 5 done and both load bugs handled; next: the benchmark run (step 6)

## Start here (next session)

**Run the benchmark** (step 6, about **75 min**) — agreed plan with the owner (2026-11-18):

1. Release build (`cargo build --release`), then a ~5 min quick check with the owner present:
   `pwsh scripts/bench-full.ps1 -SkipStartup -Rounds 1 -TabLoad 2 -Settle 5 -Idle 30 -LongIdle 50 -CpuWindow 10`.
2. Laptop plugged in, Best performance power mode, sleep/screen-off off, Windows Update and OneDrive paused,
   Chrome and Edge fully closed (tray too).
3. Reboot, wait ~5 min, `pwsh scripts/bench-full.ps1`, leave the PC alone (overnight or while away). The first
   Drift launch doubles as the true cold-start measurement. Fallback: 3 sittings of `-Rounds 1` (noisier, say so).
4. Check Drift's log for "page still loading after its protection ran out" and flag those tabs' numbers.
5. → `docs/benchmarks/0.4.md`, 1.0 targets in §16, tick ARCHITECTURE.md §18 for 0.4, merge `0.4` into `main`,
   tag `v0.4.0`.

Done on 2026-11-18 (branch `0.4`), both load bugs from the stress test:
- **The 2 failed loads were Stack Overflow** (tabs 5, 15, 25 = the same site; failed in every stress run). Its
  Cloudflare check answers 403; WebView2 reports any HTTP 4xx as a failed navigation (status Unknown), and Drift
  replaced the page with its error page, which also killed the check. Fixed in `engine/webview2.rs`
  (`HttpStatusCode` ≥ 400 → the server's page counts as loaded); checked live: `http_status=403`, the check
  reloads itself, the real page loads.
- **github.com stuck loading: not reproducible.** The case (2026-11-07) was the **homepage** `github.com/`, not the
  benchmark's `github.com/microsoft/windows-rs`, on WebView2 156. On 157 (now), 9 homepage/windows-rs loads sent
  to the background 1–3 s into the load all finished in 2–6 s; every windows-rs load in all stress logs finished.
  The 30 s cap stays; Drift now logs a warning when a load outlasts it, so a repeat shows up in the benchmark log.

Commit `23cacaa` has the wrong message (says benchmark script; holds the 30-tab docs) — the owner may amend it;
nothing depends on it.

Done on 2026-11-08 (branch `0.4`): stress rerun passes with 10 and 30 tabs (discard-budget fix), app icon,
"focus view failed" warnings fixed and checked by hand (Ctrl+Tab then arrow keys / Space scroll the page;
taskbar shows the icon). Commit `23cacaa` has the wrong message (says benchmark script; holds the 30-tab
docs) — the owner may amend it; nothing depends on it.

## Where we are

| Milestone | State |
|---|---|
| MVP 0 — Foundations | ✅ Done |
| MVP 0.1 — Engine Host | ✅ Done (one item open: multi-monitor DPI test) |
| MVP 0.2 — Native browser UI | ✅ Done — all acceptance criteria met (`docs/benchmarks/0.2.md`) |
| MVP 0.3 — Tab management | ✅ Done — all acceptance criteria met (`docs/benchmarks/0.3.md`) |
| Resource modes (ADR 0005) | ✅ Stages 1–6 done (decisions executed since 0.3); settings UI is MVP 0.5 |
| MVP 0.4 — Adaptive memory & performance | 🔄 **In progress** on branch `0.4` — process-group memory, budget, never-sleep list, `drift://performance`, stress test done; full benchmarks next |
| MVP 0.5 – 1.0 | Planned |

Releases are tagged on `main`: `v0.2.0`, `v0.3.0`. Work happens on a milestone branch, merged when done.

## What Drift does today (0.3)

- Custom frame over Mica, tabs in the title bar, toolbar with address pill and site chip, floating page card,
  local new-tab page, light/dark following Windows, full screen, keyboard operation of tabs and toolbar.
- Multiple tabs: pinned tabs, drag to reorder, favicons, tab context menu, Ctrl+Shift+T, popups as tabs.
- Tab lifecycle: background tabs → low memory target → asleep (`TrySuspend`) → discarded only under high
  pressure; audible, loading, pinned and active tabs are protected. Moon badge + "N sleeping" pill.
- Session saved on every change and restored lazily at startup, also after a crash.

Added on branch `0.4` (not released yet):
- A monitor thread measures system memory and Drift's whole process group (`drift.exe` + every WebView2
  process, by type) every 5 s, every 1 s above Normal pressure.
- Soft memory budget for the group (25 % of RAM): over it → Elevated pressure.
- `never_sleep_sites` in `settings.toml`; a loading page protects its tab for 30 s only.
- `drift://performance`: live memory, pressure and its reason, per-tab state and the policy's next action.
- App icon (D-Wake logo) in `drift.exe`, the window and the taskbar: `assets/icons/drift.ico`, drawn by
  `scripts/make-icon.ps1`, embedded by `build.rs` as a `.res` file (no `rc.exe`).
- Page focus is only moved while Drift's window is in front and not minimized; activating the window focuses
  the page (`platform::window::can_take_focus`).

## Decisions (`docs/adr/`)

- **0001** Native chrome: Win32 custom frame + Direct2D/DirectWrite; native EDIT for text input; the window must
  **not** have `WS_SYSMENU` (DWM would draw duplicate caption buttons) — we build our own window menu.
- **0002** WebView2 binding: `webview2-com` 0.39 (`windows-webview` lacks `TrySuspend`, process info, favicons).
- **0003** Threading: UI thread owns all WebView2 objects; engine callbacks only enqueue events.
- **0004** Tiered memory policy: ReduceMemory → Suspend → Discard; discard only under High pressure.
- **0005** Resource modes: Performance · **Balanced (default)** · Memory Saver.
- **0006** Chrome hosting: layered address field, page-host child window (rounded card), queued window actions,
  adopted popups.
- **0007** Internal page data: `drift://` pages are static files in `pages\`; live data goes in as JSON through
  `Engine::post_json`, checked against the view's URL, only to the active, loaded page.

## Measurements (`docs/benchmarks/`)

- **Spike B**, per idle background tab: ~165 MB hidden · ~50 MB low target · ~15 MB suspended · 0 discarded.
- **0.1** baseline: window 34 ms · first page 0.78 s · idle 75 MB group.
- **0.2** (same-conditions A/B vs. the 0.1 build): window shown 45 vs. 52 ms (−13 %), first page 734 vs. 717 ms
  (+2.4 %); idle CPU 0 ms in 30 s; idle group 84 MB (`drift.exe` 12.8 MB, the Direct2D chrome).
- **0.3** (in Drift, Spike B site set): per background tab 149 MB running → 43 MB low target → 15 MB asleep →
  0 discarded; only discard releases commit (−1.7 GB for 9 tabs).
- **vs. Chrome and Edge** (2026-11-06, 3 rounds, Normal pressure, `scripts/bench-full.ps1`):
  - Window up in 112 ms vs. 448 (Chrome) / 519 ms (Edge).
  - RAM after 3 min idle: 1110 vs. 1490 / 1299 MB.
  - All tabs running: about 3 % above Edge on the median of all runs, with a large run-to-run spread. Phase A of the
    benchmark loaded Drift's tabs in the foreground and the others' in the background, so it isn't like for like yet.
  - Commit charge is the highest of the three; idle CPU shows no clear difference.
  - Install: 1.7 MB `drift.exe` vs. 514 / 892 MB.
- **GPU overhead** (`scripts/diag-gpu.ps1`): Drift's GPU process grows ~10–15 MB per hidden tab (~100 MB at 10
  tabs); Edge's doesn't. A low memory target, `TrySuspend` and 0×0 bounds don't release it (0×0 reverted); only
  closing the view does.
- **0.4 group measurement** (2026-11-07): Drift's own reading 97–99 MB RAM / 144 MB commit vs. 102 / 148 MB
  measured from outside (the outside count includes WebView2's crash reporter, which `GetProcessInfos` omits).
- **Stress test** (2026-11-07, 30 tabs, debug build, `docs/benchmarks/stress-2026-11-07.md`): loading pushed the
  machine 62 → 87 % (High); sleeping 29 tabs cut Drift from 3.5 GB to 0.8 GB RAM in 27 s (→ Elevated), commit
  only 4.1 → 3.75 GB; never back to Normal (exit 65 %). GPU process 364–397 MB at 30 tabs, about half of Drift's
  RAM once the tabs sleep. Monitor: 0.8 ms per reading on average (max 18.8 ms), ≈ 0.08 % of a core at 1 s.
- **Stress rerun** (2026-11-08, release build, `docs/benchmarks/stress-2026-11-08.md`): **acceptance criterion
  met with 10 and 30 tabs** (Normal → Elevated → High → Normal 2 s after the helper let go, all checks green).
  Found and fixed a bug: only one tab was ever discarded under High (the already-discarded tab took the per-tick
  budget every tick). Fixed, 30 tabs: 30 of 30 discarded in 29 s, Drift commit 4363 → 394 MB, GPU process
  419 → 115 MB. Monitor in release: 0.55–0.93 ms per reading — no cheaper than debug (Windows calls).

## Code map (`src/`)

| Layer | What lives there |
|---|---|
| `app/` | Window wiring, message loop, applies dispatcher `Effect`s, menus, queued window actions, dev commands |
| `browser/` | `dispatcher.rs` (commands + engine events → tab state, engine calls, effects), navigation, shortcuts, error pages |
| `tabs/` | `manager.rs` (records, order, pinned group, closed stack), `lifecycle.rs` (pure state machine) |
| `services/` | `session_writer.rs` (background thread, coalesced atomic writes) |
| `engine/` | `Engine` trait, `webview2.rs` (the only WebView2 code), `fake.rs` (test engine) |
| `performance/` | `memory_monitor.rs` (system memory), `sampler.rs` (monitor thread), `group_memory.rs` (pure: sums, budget interval, process reconcile), `pressure.rs`, `policy.rs` (pure), `resource_manager.rs` |
| `storage/` | `settings.toml`, `session.toml` |
| `platform/` | Custom frame, Direct2D/WIC canvas, keyboard, paths, `process.rs` (process memory counters) — `unsafe` lives here and in `engine/` |
| `ui/` | Pure layout + hit testing (`chrome`, `tab_strip`, `toolbar`), `renderer.rs`, tokens, icons, address field, new-tab page, `performance_page.rs` (pure report builder; page in `assets/pages/performance.html`) |
| `models/` | Plain data: ids, geometry, keys, navigation, resource prefs (incl. never-sleep matching), engine processes, session |

Tests: **174 unit tests** (dispatcher tests on the fake engine, every lifecycle transition, pressure with the
group budget, never-sleep matching, the performance report); `cargo clippy --all-targets -D warnings` clean.

## Open items

- [ ] Multi-monitor DPI test (100 % ↔ 200 %) — needs a second monitor.
- [ ] True cold-start measurement (after reboot).
- [ ] Camera/microphone capture and unsaved form input are not detected (policy inputs stay false).
- [ ] Perceived resume time of a sleeping tab (first paint) not measured; window bounds not saved in the session.
- [ ] Tab strip: no scroll arrows when tabs overflow; address field: long selected URLs show their end
  (standard EDIT behaviour), no suggestions.
- [ ] Settings for search engine, theme override and home page are not in `settings.toml` yet.
- [ ] github.com homepage never reported finishing its load in a hidden tab (seen once, WebView2 156; not
  reproducible on 157 in 9 tries). The 30 s cap limits the damage; the log now warns when a load outlasts it.
- [x] 2 of 30 loads failed in the stress test (2026-11-18): Stack Overflow's Cloudflare 403 was replaced by Drift's
  error page. HTTP error pages now count as loaded.
- [x] "focus view failed" warnings (2026-11-08): not about new views; WebView2's `MoveFocus` fails with
  `E_INVALIDARG` whenever Drift's window is minimized or behind another app (100 % reproducible minimized).
  `Effect::FocusPage` now checks `platform::window::can_take_focus` first; activation focuses the page.
- [ ] Monitor cost is close to its < 0.1 % target under pressure with many tabs (release, 30 tabs: 0.93 ms per
  reading ≈ 0.09 % of a core at 1 s); idle cost at Normal comes with the step 6 run.
- [ ] `drift://performance` shows tabs but not yet the never-sleep list itself or a way to edit it (MVP 0.5).

## What to do next — MVP 0.4: Adaptive memory & performance

Goal: Drift adapts to the machine and proves it with numbers. Acceptance criteria: ARCHITECTURE.md §18.

1. ✅ **Process-group memory** — done on branch `0.4`: monitor thread (`performance/sampler.rs`) reads system
   memory plus `drift.exe` and every engine process (`GetProcessInfos`), 5 s / 1 s above Normal. Checked against
   the benchmark scripts' counters: 97–99 MB vs. 102 MB measured from outside (the outside count also includes
   WebView2's crash-reporter process, which `GetProcessInfos` doesn't list). One reading takes 0.2–0.6 ms (debug
   build). Group memory is logged but not used by the policy yet — that's step 2.
2. ✅ **Pressure** — done on branch `0.4`: soft group budget = 25 % of physical RAM (4 GB on 16 GB); group RAM
   over it → Elevated (exit below 95 %); never High on its own. The Windows low-memory notification was already
   wired (immediate High). The 70/85 % load thresholds are unchanged until the stress test (step 5) measures them.
   Not yet seen live: needs a group over 4 GB, which is the stress test's job.
3. 🔄 **Policy tuning** — the "never sleep these sites" list is done (`never_sleep_sites` in `settings.toml`; a
   listed site and its subdomains are never suspended or discarded, the low memory target still applies).
   A loading page now protects its tab for 30 s only (`LOADING_PROTECTION`; found live: github.com never
   finished loading while hidden). ADR 0005 timings are unchanged: the stress test didn't give a reason to move
   them yet; revisit with the step 6 benchmarks (15-minute idle phase).
4. ✅ **`drift://performance`** — done (ADR 0007): per-tab state, idle time, protections (incl. never-sleep) and
   the policy's next action; group memory by process type; pressure level and why; sample cost. Pushed to the
   page as JSON (`Engine::post_json`) on each reading, only while it's the active, loaded tab. Checked live at
   High pressure: 1 report per second, 119–124 MB group, 0.3–0.5 ms per reading.
5. ✅ **Stress test** — `scripts/stress.ps1`. First run 2026-11-07 (debug, 30 tabs): Elevated and High, not
   back to Normal. Rerun 2026-11-08 (release, `docs/benchmarks/stress-2026-11-08.md`): the full
   Normal → Elevated → High → Normal cycle passes with 10 and with 30 tabs, after fixing the discard-budget bug
   it exposed (`has_view` in `TabResourceInfo`).
6. ⏸️ **Benchmarks — script ready, run postponed by the owner again (2026-11-08: too long).** Full §16 run vs.
   Chrome and Edge → `docs/benchmarks/0.4.md`; set the 1.0 targets in §16. `scripts/bench-full.ps1` now has
   everything (checked with a 5-min quick run):
   - every browser brings each tab to the front for 8 s (Chrome/Edge through DevTools ports 9333/9334);
   - phase C: an 11-minute idle reading (Drift's tabs sleep after 10 min), in round 1 only (`-LongIdleRounds`);
   - "first page painted" startup test: a local page reports its first contentful paint to the script;
   - Drift's monitor cost and pressure levels, read from its debug log in the memory rounds.

   The defaults take **about 75 min** (the first attempt with a 15-min phase C in all 3 rounds would have
   taken 2 h 40 min and was stopped). Before running: ask the owner first; close other browsers; release build.
   Quick-check numbers (2 s per tab, meaningless for memory): first paint warm 695 (Drift) / 727 (Chrome) /
   923 ms (Edge); window up 113 / 418 / 514 ms.
7. **GPU overhead per hidden tab** (deferred) — try `CoreWebView2CompositionController` only if a prototype shows
   it releases hidden views' GPU memory.

## After that

- **MVP 0.5** — SQLite history/bookmarks/downloads, permissions, privacy, `drift://settings` (incl. resource modes).
- **1.0** — installer, default-browser registration, crash handling, accessibility, published benchmarks.

## How to resume

```sh
cargo test && cargo clippy --all-targets -- -D warnings   # confirm a green baseline
cargo run                                                 # current browser (restores your session)
pwsh scripts/bench.ps1 -Runs 5                            # startup + idle memory
pwsh scripts/bench-tabs.ps1                               # memory per tab state
pwsh scripts/bench-full.ps1                               # vs. Chrome and Edge (3 rounds, ~75 min)
pwsh scripts/diag-processes.ps1                           # memory by process type, Drift vs. Edge
pwsh scripts/diag-gpu.ps1                                 # GPU process with 1 vs. 10 tabs
pwsh scripts/stress.ps1 -Exe target\release\drift.exe -Copies 1   # 10 tabs under memory pressure (~9 min, needs < 65 % load)
```

In Drift, `drift://performance` shows live memory, pressure and per-tab policy decisions.

Read first: `.claude/CLAUDE.md` → `docs/ARCHITECTURE.md` §8–§10 and §18 → `docs/design/tokens.md`.

Testing on the owner's PC: send input with posted window messages and capture with `PrintWindow` (never steal
focus or screenshot other apps). Posted key messages can't carry Ctrl/Shift (`GetKeyState`); use real input
(`keybd_event`, `SetCursorPos`) only when the owner asks, with Drift verified in front before every key.
`DRIFT_DEV_COMMANDS=1` + `WM_APP+10` drives tab states for tests (1 sleep, 2 discard, 3 select index, 4 reduce,
5 resume the automatic policy).
Tests that write `session.toml` or `settings.toml` must back them up and restore them — and close Drift
before restoring, since it saves its session on exit.
Lessons from 2026-11-07:
- In PowerShell, find Drift's window with `$p.MainWindowHandle` (after `$p.Refresh()`), not `FindWindow(class,
  $null)`: PowerShell passes `$null` as an empty string, so the lookup fails while Drift keeps running.
- Ask before resizing Drift's window for a capture (a 1700×2000 window covers most of the screen), and ask the
  owner not to click in it during a timed test: switching tabs resets the idle timers.
- The stress test needs the machine below 65 % memory load at the start (close other browsers first).
- Parallel work: forks in git worktrees under `.claude/worktrees/` (git-ignored); they may start from an old
  commit, so check the base; only one fork may run Drift at a time (shared profile).
