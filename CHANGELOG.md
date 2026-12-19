# Changelog

All notable changes to Drift are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and Drift uses
[Semantic Versioning](https://semver.org/) (pre-1.0: minor versions are milestones).

## [Unreleased]

## [0.9.0] — 2026-12-19 — Beta

First release with an installer: download `DriftSetup-0.9.0.exe` and run it. This is a beta (pre-release):
the setup is not code-signed yet, so Windows SmartScreen shows "Windows protected your PC" — choose
More info, then Run anyway. Tested on one Windows 11 PC that already had WebView2. Not tested yet:
installing on a fresh Windows 10 or 11 machine, installing WebView2 on a machine without it, an 8-hour
test with 50 tabs, and two monitors with different scaling. These checks come before 1.0.

### Added
- Crash handling. If Drift didn't close properly, the next start says so under the address bar. With the
  startup setting "New tab", it offers to restore the tabs you had open. Crashes are logged with a
  backtrace, and a small crash dump is saved in `%LOCALAPPDATA%\Drift\crashes` (the last 5 are kept;
  none for InPrivate windows). If the web engine stops more than 3 times in 2 minutes, Drift closes with a
  message instead of restarting it again. Shutting down or signing out of Windows while Drift is open
  isn't counted as a crash ([ADR 0019](docs/adr/0019-crash-handling.md)).
- Installer: `DriftSetup-<version>.exe` installs Drift for the current Windows user, with no admin
  prompt. It puts Drift in `%LOCALAPPDATA%\Programs\Drift`, adds a Start menu shortcut and installs the
  WebView2 Runtime if it is missing. Drift is listed under Settings > Apps > Default apps, where you can
  make it your default browser. Uninstalling keeps your profile (history, bookmarks, session) in
  `%LOCALAPPDATA%\Drift` ([ADR 0020](docs/adr/0020-installer.md)).
- `scripts/build-installer.ps1 -CertificateThumbprint <sha1>` signs the program and the installer with a
  code-signing certificate. Without it the build is unsigned and SmartScreen warns on install.
- Links opened from other programs, and `.html` files opened from Explorer, open in a new tab in the
  running Drift instead of starting a second copy.
- Welcome page on the first start (`drift://welcome`): pick the theme and search engine, import
  bookmarks from Chrome or Edge, and open Windows' Default apps page to make Drift the default browser.
  Imported bookmarks go into a new folder on the bookmarks bar. Import is also on `drift://settings`
  ([ADR 0021](docs/adr/0021-first-run.md)).
- Taskbar jump list: right-click Drift on the taskbar for "New tab" and "New InPrivate window".

### Changed
- If the WebView2 Runtime is missing, the start message offers to open the download page.
- Drift is now licensed under the Apache License 2.0. Setup installs `LICENSE.txt`, `NOTICE.txt` and
  `THIRD-PARTY-NOTICES.html` (licenses of the Rust crates Drift uses) next to `drift.exe`.

### Fixed
- Messages about a failed start (for example a missing WebView2 Runtime) closed by themselves before
  they could be read.

## [0.5.0] — 2026-12-18 — Services

### Added
- InPrivate windows: "New InPrivate window" in the ⋯ menu or Ctrl+Shift+N. Nothing from the window's
  browsing (history, cookies, cache, site data, open tabs) is kept after it closes. Downloaded files and
  new bookmarks are kept. The window has dark chrome and an "InPrivate" label
  ([ADR 0018](docs/adr/0018-inprivate-windows.md)).
- Privacy section on `drift://settings`. "Clear browsing data" removes history, cookies and site data,
  cached files and the downloads list for a chosen time range. "Tracking prevention" sets how strictly
  trackers are blocked: Off, Basic, Balanced (default) or Strict
  ([ADR 0017](docs/adr/0017-privacy-settings.md)).
- Site permissions. When a page asks for the camera, microphone, location, notifications, the clipboard or
  other permissions, a prompt under the address bar asks to Allow or Block; the answer is saved for the site.
  Click the lock in the address bar to see and change the site's permissions, or use "Site permissions" on
  `drift://settings` for all sites. A page that starts several downloads by itself now asks first instead of
  having the later downloads blocked ([ADR 0015](docs/adr/0015-site-permissions.md)).
- "Ask where to save each file" on `drift://settings`: each download opens the Save dialog first.
- Downloaded files that can run code (`.exe`, `.msi`, `.bat`, `.ps1` and similar) are saved under a
  temporary name. When the download ends, the downloads list and `drift://downloads` ask to Keep or Discard
  it; it can't be opened before. Files not kept by the next start are deleted
  ([ADR 0016](docs/adr/0016-download-extras.md)).
- Downloads. A toolbar button shows progress and opens a list of recent downloads with pause, resume,
  cancel and show in folder; click a finished download to open it. `drift://downloads` (Ctrl+J, or
  Downloads in the ⋯ menu) lists all downloads by day with search, remove and clear. Downloads keep
  running when their tab is closed, and a tab with a running download isn't put to sleep. The download
  folder can be changed on `drift://settings` ([ADR 0014](docs/adr/0014-downloads.md)).
- Bookmarks. The star at the right end of the address bar (or Ctrl+D) adds the page to the bookmarks bar;
  clicking the filled star removes it.
- Bookmarks bar under the toolbar, shown by default; Ctrl+Shift+B or the ⋯ menu hides it, and the choice is
  saved as `show_bookmark_bar` in `settings.toml`. Click a bookmark to open it, Ctrl+click or middle-click
  to open it in a new tab. Folders, "Other bookmarks" and » (bookmarks that don't fit) open menus.
  Right-click a bookmark to open it in a new tab or delete it.
- `drift://bookmarks` (Ctrl+Shift+O, Bookmark manager in the ⋯ menu or the bar's right-click menu): a folder
  tree and the selected folder's bookmarks. Search titles and addresses across all folders; add bookmarks and
  folders; edit a bookmark's name, address or folder (pencil button or F2); reorder with drag and drop or
  Alt+Up/Down, or drop onto a folder to move into it; delete single entries (✕ or Delete) or several with the
  checkboxes. Deleting a folder with content or several items asks first. Changes made with the star or the
  bar show up at once ([ADR 0011](docs/adr/0011-bookmarks-manager.md)).
- Sites on the bookmarks bar keep their icons after 90 days without a visit.
- `drift://settings` (⋯ menu → Settings): what opens on startup (last tabs or a new tab), theme (system,
  light or dark, also for pages), search engine (Google, Bing or DuckDuckGo), the bookmarks bar, and the
  memory settings that were only in `settings.toml` before. Changes apply at once
  ([ADR 0013](docs/adr/0013-settings-page.md)).
- Find on page (Ctrl+F or the ⋯ menu) with the engine's find bar, and print (Ctrl+P or the ⋯ menu) with its
  print preview ([ADR 0012](docs/adr/0012-find-zoom-print.md)).
- Page zoom: Ctrl+Plus, Ctrl+Minus and Ctrl+0, the ⋯ menu, or Ctrl+wheel. Zoom is remembered per site and
  applied whenever a tab opens that site. The address bar shows the level (for example "125%") while it
  isn't 100 %; click it to reset.
- Address bar suggestions include bookmarks (matched by address or bookmark name), marked with a star and
  listed above history. A bookmarked site completes inline even if you never visited it.
- Address bar suggestions while typing: what Enter will do (open or search), pages from history and open
  tabs ("Switch to tab"). Sites you typed before or visit often complete inline. Up/Down choose a row,
  Esc closes the list. Ranking and timing: [ADR 0010](docs/adr/0010-address-bar-suggestions.md).
- `drift://history` (Ctrl+H, or History in the ⋯ menu): your visits grouped by day, each page once per day,
  with site icons. Search titles and addresses; delete single entries (✕ or the Delete key) or several at
  once with the checkboxes (Shift+click selects a range). Opens in an existing History tab if there is one.
- History older than 90 days is removed automatically.
- Internal pages can send requests to Drift; only the history and bookmarks pages, in their own tab and not
  inside a frame, are listened to ([ADR 0009](docs/adr/0009-page-to-host-messages.md)).
- Drift records the pages you visit in `%LOCALAPPDATA%\Drift\drift.db` (SQLite). Reloads, restored tabs,
  Drift's own pages and error pages are not recorded, and user names and passwords are removed from
  addresses.
- The database is written on its own thread, never on the UI thread
  ([ADR 0008](docs/adr/0008-service-worker-and-sqlite.md)). A damaged database is set aside and replaced
  by a new one; the browser keeps working if it can't be opened.

### Fixed
- Clicking a link to a file no longer replaces the page with an error page; the page stays as it was.

## [0.4.0] — 2026-12-12 — Adaptive Memory & Performance

### Added
- `drift://performance`: a live view of Drift's memory — the whole process group by process type, the pressure
  level and what caused it, each tab's state, protections and what the policy will do next, and how long a
  reading takes ([ADR 0007](docs/adr/0007-internal-page-data.md)).
- "Never sleep these sites": `never_sleep_sites = ["youtube.com"]` under `[resource_preferences]` in
  `settings.toml`. Tabs on a listed site or its subdomains are never put to sleep or discarded.
- Drift now measures its whole process group: `drift.exe` plus every WebView2 process (browser, renderers, GPU,
  utilities), using the same counters as the benchmark scripts (private working set and private bytes), with a
  breakdown by process type in the debug log.
- Stress test script `scripts/stress.ps1` (site set ×3 while a helper process pushes memory pressure up and
  releases it); first results in [docs/benchmarks/stress-2026-11-07.md](docs/benchmarks/stress-2026-11-07.md).
- Soft memory budget for Drift's process group: a quarter of physical memory. When Drift's processes use more
  RAM than that, pressure rises to Elevated (background tabs sleep after 1 minute in Balanced), even if the rest
  of the system has memory to spare.
- Memory sampling moved off the UI thread to its own monitor thread; it samples every 5 s, and every second
  once memory pressure is above Normal.
- First comparison with Chrome and Edge on the same machine and site set (3 rounds, normal memory pressure):
  [docs/benchmarks/compare-2026-11-06.md](docs/benchmarks/compare-2026-11-06.md). Drift's window is up about
  4× sooner (112 vs. 448 / 519 ms); after 3 minutes idle Drift uses 25 % less RAM than Chrome and 15 % less
  than Edge; with all tabs running it is about 3 % above Edge on the median; commit charge is higher.
  It replaces the preliminary run of 2026-11-04, which ran under heavy memory pressure and favoured Drift.
- Benchmark scripts: `scripts/bench-full.ps1` (startup, memory, idle CPU and disk, rotating browser order,
  fresh profiles), `scripts/bench-compare.ps1` (the earlier memory-only comparison).
- Diagnostic scripts: `scripts/diag-processes.ps1` (memory by Chromium process type, Drift vs. Edge) and
  `scripts/diag-gpu.ps1` (GPU process with 1 vs. 10 tabs, before and after Drift's tab actions).
- Developer command 5 resumes the automatic resource policy, so benchmarks can measure default behaviour
  after a controlled setup.
- ADR 0007: how internal pages get live data (`Engine::post_json`, sent only to the active, loaded page).
- Dependency `serde_json`, for exact escaping of tab titles and URLs sent to `drift://performance`.
- App icon: the D-Wake logo in Explorer, the taskbar, Alt+Tab and Start, instead of the generic Windows icon.
  `scripts/make-icon.ps1` draws `assets/icons/drift.ico` (8 sizes) from the spec in `docs/design/tokens.md`;
  `build.rs` embeds it without `rc.exe` or a new dependency.
- `scripts/bench-full.ps1`: first-page-painted startup test, Chrome and Edge tabs brought to the front like
  Drift's, an 11-minute idle phase, and Drift's monitor cost; a default run takes about 75 minutes.

### Changed
- A page that is loading protects its tab from the resource policy for 30 seconds only. Before, a page that
  never reported finishing its load kept its tab awake for good, even under high memory pressure.

### Fixed
- A tab stuck "loading" was never put to sleep or discarded: github.com, loaded in a background tab, never
  reported that it had finished loading, so its tab stayed protected for over 100 seconds at High pressure.
- `drift://performance` gave the wrong reason when pressure was held by hysteresis (memory load 83 % at High
  read "Elevated from 70 %"); it now says "stays High until below 80 %".
- Under High pressure only one tab was ever discarded: the tab already discarded, always the longest idle, took
  the one discard per tick again and again. Tabs without a view now get no action. In the 30-tab stress test
  all 30 background tabs are now discarded in 29 s and pressure returns to Normal
  ([docs/benchmarks/stress-2026-11-08.md](docs/benchmarks/stress-2026-11-08.md)).
- "focus view failed (0x80070057)" warnings on every tab switch while Drift was minimized or behind another
  window (seen in scripted tests): WebView2 rejects `MoveFocus` when the window can't have keyboard focus.
  Drift now focuses the page only while its window is in the foreground; on activation the page gets focus
  as before.
- Pages a server answered with an HTTP error (a 404 page, a 403 bot check) were replaced by Drift's
  "Something went wrong" page. WebView2 reports them as failed navigations; Drift now asks for the HTTP status
  and keeps the server's page. This broke Stack Overflow's Cloudflare check ("Just a moment...") before it
  could reload itself: the 2 of 30 failed loads in the stress test.

### Added (diagnostics)
- The log warns once per load when a page is still loading after the 30-second loading protection, and notes
  how long it took if it finishes later, so a stuck load during a benchmark shows up in its log.

### Known issues
- With every tab asleep, the GPU process is about half of Drift's remaining RAM (365 of ~780 MB at 30 tabs).
- 2 of 30 page loads failed in the stress test (`error=Other`); not investigated yet.
- Drift's GPU process grows by about 10–15 MB per hidden tab (each tab is its own WebView2 controller);
  Edge's barely grows. A low memory target, suspending and shrinking hidden views to 0×0 did not release it;
  only closing the view does. Hosting views with a composition controller is deferred until a prototype shows
  it helps.

## [0.3.0] — 2026-11-04 — Tab Management

### Added
- Tab lifecycle (`tabs/lifecycle.rs`): background tabs get a low memory target, then sleep (`TrySuspend`),
  and are discarded only under high memory pressure — the resource policy's decisions are now carried out.
  Measured per background tab: 149 MB running → 43 MB low target → 15 MB sleeping → 0 discarded
  ([docs/benchmarks/0.3.md](docs/benchmarks/0.3.md)).
- Audible tabs are never put to sleep; tabs can be muted.
- Sleeping and discarded tabs are dimmed with a moon badge; a "N sleeping" pill shows in the toolbar.
- Session restore: tabs are saved on every change to `session.toml` and restored at startup (also after a
  crash); only the active tab loads, the rest load when first opened.
- Pinned tabs, drag to reorder, favicons.
- Tab context menu: reload, pin, duplicate, mute, put to sleep, close / close others / close to the right,
  reopen closed tab. Ctrl+Shift+T reopens closed tabs (25 kept).
- `scripts/bench-tabs.ps1` (memory per tab state) and test pages in `tests/pages/`.
- `DRIFT_DEV_COMMANDS=1`: developer commands for benchmarks (pauses the automatic policy).

### Changed
- A command-line URL opens in a new tab after the restored session.

## [0.2.0] — 2026-11-03 — Native Browser UI

### Added
- Custom window frame (ADR 0001): tabs in the title bar over Mica (solid fallback on Windows 10),
  Drift-drawn minimize/maximize/close buttons with Snap Layouts, native resize borders, and the window menu
  on right-click of the title bar and Alt+Space. Follows the Windows light/dark setting.
- Direct2D/DirectWrite chrome renderer; design tokens v2 in `src/ui/theme.rs`.
- Multiple tabs: tab pills with active/hover states, close button, loading spinner, D-Wake logo,
  new-tab (+) button, middle-click to close, overflow shrink that keeps the active tab visible.
  Closing the last tab closes the window. A view is created the first time a tab is shown; only the
  active tab's view is visible.
- Toolbar: back/forward (disabled without history), reload/stop, app menu (⋯) with new tab, close tab,
  full screen and exit. Icons are Direct2D paths from the approved mockups.
- Address pill: shows a lock (or a warning for `http:`), the host in a site chip and the path as secondary
  text; click it (or Ctrl+L) to edit in place.
- Floating page card: web content inset 8 dip with rounded corners, ring and shadow; a 2 dip indigo
  loading bar sweeps along its top edge and fades out when the page has loaded.
- Local new-tab page "Where to next?" (`https://drift.internal/newtab.html`) with a search box and quick
  links; Drift now opens it at startup and for new tabs.
- Shortcuts: Ctrl+T, Ctrl+W / Ctrl+F4, Ctrl+Tab / Ctrl+Shift+Tab (and Ctrl+PgDn / PgUp), Ctrl+1…8,
  Ctrl+9, F11, Alt+F (menu).
- `window.open` and `target=_blank` open as a tab next to the opener and keep `window.opener`.
- Full screen (F11), also entered and left by pages (e.g. video full screen).
- Keyboard focus in the toolbar: Tab / Shift+Tab move between the page, back, forward, reload, the
  address field and the menu (with a focus ring); Enter or Space activates.
- Command/event dispatcher (`browser/dispatcher.rs`) between the UI and the engine, with 15 tests on a
  fake engine.
- Decisions recorded in [ADR 0006](docs/adr/0006-chrome-hosting.md); measurements in
  [docs/benchmarks/0.2.md](docs/benchmarks/0.2.md).

### Fixed
- A superseded navigation finishing late no longer ends the current load or shows an error page over it
  (navigations are matched by WebView2's navigation id).
- The address field no longer keeps a stale horizontal scroll (placeholder and URL appeared right-aligned).

### Changed
- The default start page is the new-tab page instead of Google.
- Startup builds the chrome after the window is shown (the engine still starts first): window shown
  is 13 % sooner than 0.1 under the same conditions. `drift.exe` uses about 10 MB more (Direct2D chrome).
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
[0.9.0]: #090--2026-12-19--beta
[0.5.0]: #050--2026-12-18--services
[0.4.0]: #040--2026-12-12--adaptive-memory--performance
[0.3.0]: #030--2026-11-04--tab-management
[0.2.0]: #020--2026-11-03--native-browser-ui
[0.1.0]: #010--2026-11-02--engine-host
[0.0.0]: #000--2026-11-02--foundations
