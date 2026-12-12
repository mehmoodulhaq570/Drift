# Drift — Session State

> Snapshot of where the project stands, for picking up work in a new session.
> **Last updated:** 2026-12-12 · **Version:** 0.4.0 (released: merged into `main`, tag `v0.4.0`)
> · **Current milestone:** MVP 0.5 — Services (steps 1–3 of 9 done on branch `0.5`)

## Start here (next session)

**MVP 0.5 is under way on branch `0.5`** (acceptance criteria: ARCHITECTURE.md §18). Agreed order:
1. ✅ **SQLite foundation + visit recording** (2026-12-12, ADR 0008) — `storage/db.rs` (WAL, migrations by
   `PRAGMA user_version`, damaged file set aside), `services/worker.rs` (`drift-services` thread owns the
   connection, write-only jobs), `services/history.rs`. The dispatcher decides what is a visit: typed/link;
   reloads, restored/discarded tabs, `drift.internal`, error pages and non-http(s)/file URLs are skipped;
   `pushState` changes count unless only the fragment changed; titles update ≤ 5 times per visit.
2. ✅ **History page** (2026-12-12, ADR 0009) — `drift://history`, Ctrl+H, ⋯ menu; switches to an open History
   tab. Grouped by local day in the page, each URL once per day; search (title + URL, `LIKE` with escaping);
   checkboxes replace the icon on hover/focus/while selecting, Shift+click range, ✕ / Delete key, Esc;
   100 rows per request, more on scroll (cursor = time + visit id). Rows are real links; `file://` rows use
   an `open` request. Worker replies: queue + `WM_APP_SERVICE_REPLY` → `post_json`. Site icons per host
   (`favicons`, ≤ 16 KB). 90-day retention at open and every 24 h. Page → host messages: engine passes only
   top-level docs on its virtual hosts; dispatcher only `history.html` in that tab; page won't run in a frame.
   Search on 10 000 visits (release, in-memory): p95 0.4 ms (all), 0.7 ms (match), 10.6 ms (no match).
   Live check: 6 real sites → page shows them with icons; time column widened after the check (12-hour
   times wrapped).
3. ✅ **Address bar suggestions** (2026-12-12, ADR 0010) — popup window (`ui/suggestion_popup.rs`, no
   activation), app side in `app/omnibox.rs` (EN_CHANGE → `WM_APP_ADDRESS_EDITED`), numbered requests with
   stale skipping in the worker, ranking in `services::history::rank`, rows in `browser/suggest.rs`.
   Inline completion for typed/often-visited sites; search row always offered. Live (release, 10 008
   addresses): keystroke → dropdown median 8.9 ms, p95 15.4 ms. Not done: search engine suggestions (opt-in
   setting, step 8), screen reader support (1.0), UI-thread blocking measurement for §18.
4. Bookmarks · 5. Downloads · 6. Permissions + site info · 7. Privacy + InPrivate (no history jobs:
   `Dispatcher::page_loaded`) · 8. `drift://settings` · 9. Find in page, zoom, print.

**0.4.0 is released** (2026-12-12): `0.4` merged into `main` (fast-forward), tag `v0.4.0`. Not pushed.

Done on 2026-12-12: **step 6 benchmark run** (`docs/benchmarks/0.4.md`). Full run 13:03–14:18, then 2 memory
rounds rerun (14:31–15:01) because round 2 hit a network problem (offline / name not resolved in Drift's log).
Results use 3 clean rounds per browser. Power mode was set to Best performance for the runs and set back to Best
power efficiency afterwards. PC not rebooted first (no true cold start).
- Window 89 ms vs. 409 / 470 (Chrome / Edge); first page painted 620 vs. 664 / 813 ms.
- RAM, all tabs running: 1827 vs. 1951 / 1840 MB (level with Edge). After 3 min idle 1220 vs. 1885 / 1815 MB
  (−33 % vs. Edge). After 11 min idle, tabs asleep: 466 vs. 1826 / 1724 MB (−73 %).
- Commit in line with Edge (−3 to +2 %); idle CPU no clear difference.
- Monitor 0.6 ms per reading, every 5 s at Normal ≈ 0.012 % of a core.
- Slow loads: Stack Overflow ~35 s (Cloudflare 403 check, then loads), The Verge 54–102 s; all finished.

## Where we are

| Milestone | State |
|---|---|
| MVP 0 — Foundations | ✅ Done |
| MVP 0.1 — Engine Host | ✅ Done (one item open: multi-monitor DPI test) |
| MVP 0.2 — Native browser UI | ✅ Done — all acceptance criteria met (`docs/benchmarks/0.2.md`) |
| MVP 0.3 — Tab management | ✅ Done — all acceptance criteria met (`docs/benchmarks/0.3.md`) |
| Resource modes (ADR 0005) | ✅ Stages 1–6 done (decisions executed since 0.3); settings UI is MVP 0.5 |
| MVP 0.4 — Adaptive memory & performance | ✅ Done — released as `v0.4.0` (`docs/benchmarks/0.4.md`) |
| MVP 0.5 – 1.0 | Planned |

Releases are tagged on `main`: `v0.2.0`, `v0.3.0`, `v0.4.0`. Work happens on a milestone branch, merged when done.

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
- **0008** Service worker + SQLite: one thread owns `drift.db`; migrations by `user_version`; only a damaged
  file is set aside; what history records.
- **0009** Page → host messages: engine passes on only its own pages' top-level messages; dispatcher only the
  exact page in that tab; closed request set (`browser/history_page.rs`).
- **0010** Address bar suggestions: popup window; numbered requests, stale ones skipped; ranking formula;
  inline completion rules; no search-engine suggestions without opt-in.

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
- **0.5 step 1, A/B vs. v0.4.0** (2026-12-12, `bench.ps1 -Runs 5`, release builds): window shown 45 vs. 45 ms
  (median), first page 879 vs. 976 ms (noise); idle group 81.0 vs. 80.9 MB, `drift.exe` 13.9 vs. 13.6 MB.
  `drift.db` opened in 23 ms when created, 1–4 ms after (on the worker thread). Live: 5 runs → 1 URL,
  5 visits, title "Example Domain", no slow jobs. `drift.exe` 1.9 → 3.6 MB (bundled SQLite).
- **0.4 vs. Chrome and Edge** (2026-12-12, `docs/benchmarks/0.4.md`, every browser's tabs brought to the front):
  window 89 vs. 409 / 470 ms; first paint 620 vs. 664 / 813 ms; RAM all tabs running 1827 vs. 1951 / 1840 MB;
  after 3 min idle −33 % vs. Edge; after 11 min (tabs asleep) 466 vs. 1724 MB (Edge), −73 %; commit level with Edge.

## Code map (`src/`)

| Layer | What lives there |
|---|---|
| `app/` | Window wiring, message loop, applies dispatcher `Effect`s, menus, queued window actions, dev commands |
| `browser/` | `dispatcher.rs` (commands + engine events → tab state, engine calls, effects), navigation, shortcuts, error pages |
| `tabs/` | `manager.rs` (records, order, pinned group, closed stack), `lifecycle.rs` (pure state machine) |
| `services/` | `session_writer.rs` (background thread, coalesced atomic writes), `worker.rs` (`drift-services` thread, owns `drift.db`, reply queue), `history.rs` (what is recorded, visit/query/delete/expiry SQL) |
| `engine/` | `Engine` trait, `webview2.rs` (the only WebView2 code), `fake.rs` (test engine) |
| `performance/` | `memory_monitor.rs` (system memory), `sampler.rs` (monitor thread), `group_memory.rs` (pure: sums, budget interval, process reconcile), `pressure.rs`, `policy.rs` (pure), `resource_manager.rs` |
| `storage/` | `settings.toml`, `session.toml`, `db.rs` (`drift.db`: open, migrations in `migrations/`) |
| `platform/` | Custom frame, Direct2D/WIC canvas, keyboard, paths, `process.rs` (process memory counters) — `unsafe` lives here and in `engine/` |
| `ui/` | Pure layout + hit testing (`chrome`, `tab_strip`, `toolbar`), `renderer.rs`, tokens, icons, address field, new-tab page, `performance_page.rs` (pure report builder; page in `assets/pages/performance.html`) |
| `models/` | Plain data: ids, geometry, keys, navigation, resource prefs (incl. never-sleep matching), engine processes, session |

Tests: **216 unit tests** + 1 ignored timing test (incl. migrations, damaged/newer database, visit rules,
history queries/delete/expiry, page request parsing and source checks) (dispatcher tests on the fake engine, every lifecycle transition, pressure with the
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
- [x] Monitor cost under its < 0.1 % target: 0.012 % of a core at Normal (2026-12-12), 0.09 % under pressure
  with 30 tabs.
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
6. ✅ **Benchmarks — done 2026-12-12** (`docs/benchmarks/0.4.md`, 1.0 targets in ARCHITECTURE.md §16.3). History: Full §16 run vs.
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
