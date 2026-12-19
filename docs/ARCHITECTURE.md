# Drift Browser — Architecture & MVP Plan

> Status: **Draft v1** · Last updated: 2026-11-02 · Current milestone: **MVP 0.1 — Engine Host**
>
> This is the source of truth for how Drift is structured and what each MVP delivers.
> Changes to architecture decisions are recorded as ADRs in `docs/adr/` and reflected here.

---

## Table of contents

1. [Vision & principles](#1-vision--principles)
2. [System overview](#2-system-overview)
3. [Layer architecture](#3-layer-architecture)
4. [Module map & folder structure](#4-module-map--folder-structure)
5. [Threading & process model](#5-threading--process-model)
6. [Core: commands, events, state](#6-core-commands-events-state)
7. [Engine integration (WebView2)](#7-engine-integration-webview2)
8. [Tab model & lifecycle](#8-tab-model--lifecycle)
9. [Adaptive resource management](#9-adaptive-resource-management)
10. [UI architecture & design system](#10-ui-architecture--design-system)
11. [Browser services](#11-browser-services)
12. [Storage](#12-storage)
13. [Error handling, logging & crash recovery](#13-error-handling-logging--crash-recovery)
14. [Security & privacy](#14-security--privacy)
15. [Testing strategy](#15-testing-strategy)
16. [Performance measurement](#16-performance-measurement)
17. [Build, tooling & distribution](#17-build-tooling--distribution)
18. [MVP roadmap](#18-mvp-roadmap)
19. [Risks & open questions](#19-risks--open-questions)
20. [Glossary](#20-glossary)

---

## 1. Vision & principles

**Drift** is a Windows 10/11 browser written in Rust. Microsoft WebView2 (Chromium) renders web pages;
everything else — window, interface, tabs, navigation, storage, privacy and resource management — is ours.

### Philosophy: "Balanced+"

| Priority | Meaning |
|---|---|
| **Performance first** | The active tab is always as responsive as in Chrome or Edge. |
| **Memory efficiency second** | Background tabs cost as little as possible, adapted to the machine. |
| **Stability always** | We never trade correctness or crash-safety for saved megabytes. |
| **Adaptive, not fixed** | React to real memory pressure; an 8 GB laptop and a 32 GB desktop behave differently. |
| **Measured, not claimed** | No optimization or marketing claim without a benchmark behind it. |

### Engineering principles

- **Engine isolation** — only `engine/` knows WebView2 exists.
- **Commands in, events out** — UI never mutates state or touches engines directly.
- **Pure logic is testable logic** — URL resolution, tab lifecycle and resource policy are plain Rust, no Windows APIs.
- **Native chrome** — the browser interface is drawn with Direct2D/DirectWrite, not an HTML page in a second WebView.
- **Grow modules with features** — no empty placeholder files; split into crates only when compile times or boundaries demand it.

---

## 2. System overview

```mermaid
flowchart TB
    User((User))
    subgraph Drift["drift.exe (Rust, UI thread = STA + message loop)"]
        UI["Presentation<br/>ui/"]
        Core["Application core<br/>browser/ + tabs/"]
        Perf["Resource management<br/>performance/"]
        Svc["Browser services<br/>services/"]
        Eng["Engine adapter<br/>engine/"]
        Plat["Platform<br/>platform/ + storage/"]
    end
    subgraph WV2["WebView2 process group (msedgewebview2.exe)"]
        BP[Browser process]
        RP[Renderer processes]
        GPU[GPU process]
        UP[Utility processes]
    end
    DB[(SQLite<br/>drift.db)]
    CFG[(settings.toml)]
    Win[Windows APIs<br/>Win32 · DWM · D2D · DirectWrite]

    User --> UI
    UI -- Command --> Core
    Core -- Event --> UI
    Core --> Eng
    Core --> Svc
    Perf -- Policy decisions --> Core
    Eng -- Engine events --> Core
    Eng <--> BP
    BP --- RP & GPU & UP
    Svc --> Plat
    Plat --> DB & CFG & Win
    Perf --> Plat
```

---

## 3. Layer architecture

Dependencies point **downward only**. A lower layer never imports a higher one.

| # | Layer | Folder(s) | Responsibility | May depend on |
|---|---|---|---|---|
| 1 | Presentation | `ui/` | Draw chrome, capture input, render state | core, models, platform |
| 2 | Application core | `browser/`, `tabs/` | Commands, events, state, navigation, tab records, session | services, performance, engine (via trait), models |
| 3 | Browser services | `services/` | History, bookmarks, downloads, permissions, privacy, search, settings | storage, models |
| 4 | Resource management | `performance/` | Memory monitoring, policy decisions | platform, models |
| 5 | Engine integration | `engine/` | WebView2 environment, controllers, events, lifecycle | platform, models |
| 6 | Platform | `platform/`, `storage/` | Win32, DPI, paths, SQLite, config files | models |
| — | Shared types | `models/` | Plain data types: `TabId`, `Url`, `TabLifecycle`, … | nothing |

**Key rule:** `browser/` and `tabs/` talk to the engine through the `Engine` trait (§7.2), never through WebView2 types.
This lets us unit-test the core with a `FakeEngine` and keeps the door open for a different engine binding.

---

## 4. Module map & folder structure

```
drift-browser/
├─ .claude/CLAUDE.md            AI assistant project guide
├─ Cargo.toml / Cargo.lock
├─ build.rs                     Embeds app manifest + icon (DPI awareness, Common Controls v6)
├─ assets/
│  ├─ icons/                    App icon (.ico), toolbar glyphs (.svg source)
│  └─ manifest/drift.exe.manifest
├─ docs/
│  ├─ ARCHITECTURE.md           ← this file
│  ├─ adr/                      Architecture Decision Records
│  ├─ design/                   tokens.md, component specs, mockups (SVG/HTML)
│  └─ benchmarks/               Methodology + results per release
├─ scripts/                     bench.ps1, check-orphans.ps1, package.ps1
├─ tests/                       Integration tests
└─ src/
   ├─ main.rs                   Entry: logging, COM init, App::run()
   ├─ app/
   │  ├─ mod.rs                 App struct: owns state, engine, services, window
   │  └─ message_loop.rs        Win32 loop + custom WM_APP messages
   ├─ models/
   │  ├─ ids.rs                 TabId, WindowId, DownloadId (newtype u64)
   │  ├─ tab.rs                 BrowserTab, TabLifecycle
   │  └─ url.rs                 Validated URL wrapper
   ├─ browser/                  (named browser, not core: `core` clashes with the Rust core library)
   │  ├─ commands.rs            Command enum
   │  ├─ events.rs              AppEvent enum
   │  ├─ state.rs               BrowserState (windows, tabs, active tab)
   │  ├─ dispatcher.rs          Command → state change + side effects
   │  ├─ navigation.rs          Omnibox input → URL or search
   │  ├─ shortcuts.rs           Key bindings → Command
   │  └─ session.rs             Save/restore session snapshot
   ├─ tabs/
   │  ├─ manager.rs             Create/close/switch/reorder tab records
   │  ├─ lifecycle.rs           State machine (pure)
   │  └─ restoration.rs         Recreate WebView for discarded tabs
   ├─ engine/
   │  ├─ mod.rs                 Engine trait + EngineEvent
   │  ├─ webview2/
   │  │  ├─ environment.rs      Shared ICoreWebView2Environment
   │  │  ├─ tab_view.rs         Controller + CoreWebView2 per tab
   │  │  ├─ events.rs           Event handler registration → EngineEvent
   │  │  ├─ lifecycle.rs        TrySuspend / Resume / Close
   │  │  ├─ permissions.rs      PermissionRequested bridging
   │  │  └─ processes.rs        Process infos for memory measurement
   │  └─ fake.rs                FakeEngine for tests (cfg(test) / feature)
   ├─ performance/
   │  ├─ memory_monitor.rs      System memory sampling (load, commit, low-memory signal)
   │  ├─ pressure.rs            Normal / Elevated / High with hysteresis
   │  ├─ policy.rs              Pure policy: preferences + pressure + tab facts → TabAction
   │  └─ resource_manager.rs    One tick: classify pressure, plan actions
   ├─ services/
   │  ├─ history.rs  bookmarks.rs  downloads.rs  search.rs
   │  ├─ permissions.rs  privacy.rs  settings.rs
   │  └─ worker.rs              Background thread + job channel
   ├─ storage/
   │  ├─ db.rs                  SQLite connection + migrations
   │  ├─ migrations/            0001_init.sql, …
   │  └─ settings.rs            settings.toml load/save (resource preferences, ADR 0005)
   ├─ platform/
   │  ├─ window.rs              Top-level window, WM_NCCALCSIZE custom frame
   │  ├─ dpi.rs  paths.rs  dwm.rs (Mica, dark mode)
   │  └─ runtime_check.rs       WebView2 runtime availability
   └─ ui/
      ├─ theme.rs               Design tokens (matches docs/design/tokens.md)
      ├─ renderer.rs            Direct2D/DirectWrite device + resources
      ├─ layout.rs              Chrome layout (title bar, toolbar, content rect)
      ├─ titlebar.rs  tab_strip.rs  toolbar.rs
      ├─ address_bar.rs         Subclassed native EDIT control
      ├─ progress.rs            Loading indicator
      ├─ menus.rs  context_menu.rs
      ├─ new_tab_page.rs        Local new-tab page (served via virtual host)
      ├─ performance_page.rs    drift://performance: page file + pure report builder (ADR 0007)
      └─ settings_ui.rs
```

---

## 5. Threading & process model

### 5.1 Threads in `drift.exe`

| Thread | Apartment | Owns | Rules |
|---|---|---|---|
| **UI thread** (main) | STA | Win32 window, message loop, D2D renderer, **all WebView2 objects**, `BrowserState` | Never blocks. No disk or network I/O. |
| **Service worker** | MTA / none | SQLite connection, file I/O | Receives jobs over a channel; replies via `PostMessage(WM_APP_SERVICE_REPLY)`. |
| **Monitor thread** | none | Memory sampling timer | Samples every N seconds; posts `WM_APP_MEMORY_SAMPLE`. |

WebView2 requires its objects to be created and used on the thread that created the environment, and that thread
must pump messages. Tokio is **not** used on the UI thread; if a service needs async, it runs its own runtime on its own thread.

### 5.2 Cross-thread messaging

```mermaid
sequenceDiagram
    participant UI as UI thread
    participant W as Service worker
    UI->>W: Job::RecordVisit { url, title, time } (mpsc)
    W->>W: INSERT INTO visits …
    W-->>UI: PostMessage(WM_APP_SERVICE_REPLY) + reply queue
    UI->>UI: Drain reply queue in message loop
```

### 5.3 WebView2 process group

One shared **environment** → one **browser process** (`msedgewebview2.exe`) plus renderer, GPU and utility processes.
Renderers are shared or split depending on site isolation. Memory accounting must sum the whole group (§16).

---

## 6. Core: commands, events, state

### 6.1 Commands (input → intent)

All user and system intents become a `Command`. UI widgets, keyboard shortcuts, menus and the policy engine all emit commands.

```rust
pub enum Command {
    // Tabs
    NewTab { url: Option<String>, background: bool },
    CloseTab(TabId),
    ActivateTab(TabId),
    MoveTab { id: TabId, to_index: usize },
    PinTab(TabId, bool),
    ReopenClosedTab,
    // Navigation
    Navigate { tab: TabId, input: String },   // raw omnibox text
    GoBack(TabId),
    GoForward(TabId),
    Reload { tab: TabId, bypass_cache: bool },
    Stop(TabId),
    // Lifecycle (usually issued by performance/policy)
    SuspendTab(TabId),
    DiscardTab(TabId),
    // App
    OpenSettings,
    Quit,
}
```

### 6.2 Events (state changes → observers)

```rust
pub enum AppEvent {
    TabCreated(TabId),
    TabClosed(TabId),
    TabActivated(TabId),
    TabUpdated { id: TabId, changes: TabChanges }, // title, url, favicon, loading, can_go_back…
    TabLifecycleChanged { id: TabId, from: TabLifecycle, to: TabLifecycle },
    NavigationFailed { id: TabId, error: NavError },
    EngineCrashed { id: Option<TabId>, kind: CrashKind },
    MemoryPressureChanged(PressureLevel),
}
```

### 6.3 Dispatch flow (example: New Tab)

```mermaid
sequenceDiagram
    participant UI as ui/tab_strip
    participant D as browser/dispatcher
    participant TM as tabs/manager
    participant E as engine (trait)
    participant S as browser/state
    UI->>D: Command::NewTab { url: None }
    D->>TM: create_record()
    TM->>S: insert BrowserTab (NotCreated)
    D->>E: create_view(tab_id, bounds)
    E-->>D: EngineEvent::ViewReady(tab_id)  (async callback)
    D->>S: lifecycle = Active, active_tab = tab_id
    D->>E: navigate(tab_id, new-tab page)
    D-->>UI: AppEvent::TabCreated + TabActivated
    UI->>UI: invalidate tab strip → repaint
```

### 6.4 State

`BrowserState` is the single owner of application state, lives on the UI thread, and is only mutated by the dispatcher.

```rust
pub struct BrowserState {
    pub tabs: Vec<BrowserTab>,          // ordered as shown
    pub active_tab: Option<TabId>,
    pub closed_tabs: VecDeque<ClosedTab>, // for Ctrl+Shift+T (bounded, e.g. 25)
    pub pressure: PressureLevel,
    pub window: WindowState,            // bounds, maximized, dpi
}
```

### 6.5 Omnibox resolution (`browser/navigation.rs`)

Pure function: `resolve(input: &str, search: &SearchEngine) -> Resolved`.

| Input | Result |
|---|---|
| `https://example.com` | URL as-is |
| `example.com`, `localhost:3000`, `192.168.1.1` | Prefix `https://` (`http://` for localhost/IP) |
| `drift://performance` | Internal page, served as `https://drift.internal/performance.html` (the address bar shows the `drift://` name); unknown `drift://` names are rejected |
| `rust ownership`, `what is rust?` | Search URL |
| `file:///C:/…` | Allowed, local file |
| `javascript:…` | Rejected from omnibox |

---

## 7. Engine integration (WebView2)

### 7.1 Binding

- Default: **`webview2-com`** (COM bindings, full API surface) + **`windows`** crate.
- Spike: evaluate `windows-webview`; adopt only if it supports everything in §7.3 (especially `TrySuspend`, process infos and memory target level).
- Decision recorded in `docs/adr/0002-webview2-binding.md`.

### 7.2 Engine trait (boundary)

```rust
pub trait Engine {
    fn create_view(&mut self, tab: TabId, bounds: Rect) -> Result<(), EngineError>; // async; completes via ViewReady
    fn destroy_view(&mut self, tab: TabId);
    fn navigate(&mut self, tab: TabId, url: &Url) -> Result<(), EngineError>;
    fn go_back(&mut self, tab: TabId);
    fn go_forward(&mut self, tab: TabId);
    fn reload(&mut self, tab: TabId, bypass_cache: bool);
    fn stop(&mut self, tab: TabId);
    fn set_visible(&mut self, tab: TabId, visible: bool);
    fn set_bounds(&mut self, tab: TabId, bounds: Rect);
    fn focus(&mut self, tab: TabId);
    fn suspend(&mut self, tab: TabId);  // best-effort, async; result via EngineEvent
    fn resume(&mut self, tab: TabId);
    fn set_low_memory_target(&mut self, tab: TabId, low: bool);
    fn process_group_memory(&self) -> Result<ProcessGroupMemory, EngineError>;
}

pub enum EngineEvent {
    ViewReady(TabId),
    NavigationStarting { tab: TabId, url: String },
    NavigationCompleted { tab: TabId, success: bool, error: Option<NavError> },
    SourceChanged { tab: TabId, url: String },
    TitleChanged { tab: TabId, title: String },
    FaviconChanged { tab: TabId, data: Vec<u8> },
    HistoryChanged { tab: TabId, can_go_back: bool, can_go_forward: bool },
    NewWindowRequested { opener: TabId, url: String },
    PermissionRequested { tab: TabId, origin: String, kind: PermissionKind, reply: PermissionReply },
    DownloadStarting { tab: TabId, info: DownloadInfo },
    Suspended { tab: TabId, ok: bool },
    ProcessFailed { tab: Option<TabId>, kind: CrashKind },
}
```

### 7.3 WebView2 objects & features used

| Object / API | Use in Drift | MVP |
|---|---|---|
| `CreateCoreWebView2EnvironmentWithOptions` | One shared environment, user data in `%LOCALAPPDATA%\Drift\User Data` | 0.1 |
| `ICoreWebView2Controller` | One per live tab; bounds, visibility, focus, `Close()` | 0.1 |
| `ICoreWebView2` navigation + `NavigationStarting/Completed`, `SourceChanged`, `HistoryChanged`, `DocumentTitleChanged` | Navigation and tab metadata | 0.1 |
| `ProcessFailed` | Crash handling ("Aw, snap" page, reload) | 0.1 |
| `NewWindowRequested` | Open popups / `target=_blank` as Drift tabs | 0.2 |
| `FaviconChanged` / `GetFavicon` (ICoreWebView2_15) | Tab icons | 0.2 |
| `SetVirtualHostNameToFolderMapping` | Serve local new-tab and settings pages | 0.2 |
| `TrySuspend` / `Resume` / `IsSuspended` (ICoreWebView2_3) | Sleeping tabs (view must be hidden) | 0.3 |
| `MemoryUsageTargetLevel` (ICoreWebView2_19) | Hint `Low` for background tabs | 0.4 |
| `GetProcessInfos` (ICoreWebView2Environment8) | Process-group memory accounting | 0.4 |
| `DownloadStarting` | Custom download handling | 0.5 |
| `PermissionRequested` | Drift permission prompts | 0.5 |
| `CookieManager`, `ClearBrowsingData` (Profile2) | Privacy controls | 0.5 |
| `AddWebResourceRequestedFilter` | Tracker blocking (evaluate cost) | 0.5 |

### 7.4 Environment options

- Single user-data folder, set explicitly (never default to next to the exe).
- Browser arguments kept minimal; each flag needs a measured reason and an ADR.
- Default context menus and default dev tools kept in 0.1; replaced/gated by settings later.

### 7.5 Shutdown

1. Save session (synchronous, small).
2. `Close()` every controller.
3. Release environment references.
4. Exit the message loop.
5. `scripts/check-orphans.ps1` in CI/manual test asserts no `msedgewebview2.exe` whose parent was Drift remains.

---

## 8. Tab model & lifecycle

### 8.1 Tab record vs. live view

A **tab record** is cheap application data that always exists while the tab is open.
A **live view** (controller + core webview) exists only in `Active`, `Background` and `Sleeping`.

```rust
pub struct BrowserTab {
    pub id: TabId,
    pub title: String,
    pub url: String,
    pub favicon: Option<FaviconRef>,
    pub is_pinned: bool,
    pub is_loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub is_audible: bool,           // never suspend while playing audio
    pub has_unsaved_input: bool,    // best-effort hint, never discard if true
    pub lifecycle: TabLifecycle,
    pub last_active: Instant,
    pub opener: Option<TabId>,
}

pub enum TabLifecycle { NotCreated, Active, Background, Sleeping, Discarded }
```

### 8.2 State machine

```mermaid
stateDiagram-v2
    [*] --> NotCreated: tab opened in background / restored from session
    NotCreated --> Active: user activates → create view
    [*] --> Active: new foreground tab
    Active --> Background: user switches away (hide view)
    Background --> Active: user switches back
    Background --> Sleeping: policy → TrySuspend ok
    Sleeping --> Active: user switches back → Resume
    Background --> Discarded: policy (Protect) → Close controller
    Sleeping --> Discarded: policy (Protect) → Close controller
    Discarded --> Active: user switches back → recreate view + reload URL
    Active --> [*]: close
    Background --> [*]: close
    Sleeping --> [*]: close
    Discarded --> [*]: close
    NotCreated --> [*]: close
```

`tabs/lifecycle.rs` implements this as a pure `fn transition(state, trigger) -> Result<(TabLifecycle, Vec<EngineAction>), InvalidTransition>`, fully unit-tested.

### 8.3 Eligibility rules (never suspend/discard)

- The active tab.
- Tabs playing audio or capturing camera/mic/screen.
- Pinned tabs (configurable).
- Tabs with a pending download or unsaved form input (best-effort).
- Tabs active within the grace period.

### 8.4 Restoration

| From | Action | User sees |
|---|---|---|
| Background | `set_visible(true)` | Instant |
| Sleeping | `Resume()` + `set_visible(true)` | Near-instant, page state intact |
| Discarded | Create controller → navigate to saved URL | Reload; scroll position restored where possible |
| NotCreated (session restore) | Create on first activation | Lazy load |

---

## 9. Adaptive resource management

### 9.1 Inputs (`performance/memory_monitor.rs`)

- System: `GlobalMemoryStatusEx` (load %, available physical), `GetPerformanceInfo` (commit charge vs. commit limit), `CreateMemoryResourceNotification(LowMemoryResourceNotification)`.
- Process group: sum of working set / private bytes over `GetProcessInfos` PIDs (via `K32GetProcessMemoryInfo`).
- Tab activity: last active time, audible, pinned, loading.

Sampling: every 5 s normally, every 1 s under elevated pressure. Sampling itself must cost < 0.1 % CPU.

### 9.2 Tiers and pressure levels (ADR 0004, measured in Spike B)

Measured per idle background tab: ~165 MB hidden · ~50 MB at `MemoryUsageTargetLevel::Low` · ~15 MB suspended · 0 MB discarded
(`docs/benchmarks/spike-b.md`).

| Tier | Action | Undo cost |
|---|---|---|
| T1 | Hide + `MemoryUsageTargetLevel::Low` (~30 s after leaving the tab) | none |
| T2 | `TrySuspend` → Sleeping | milliseconds |
| T3 | Close controller → Discarded | 2–3 s reload, page state lost |

| Level | Trigger (initial values, tuned by benchmarks in 0.4) | Behaviour |
|---|---|---|
| **Normal** | Memory load < 70 % | T1 always; T2 after `sleep_after` (default 10 min; 5 min on ≤ 8 GB) |
| **Optimize** | 70–85 %, or Drift group > soft budget | T2 after 1 min |
| **Protect** | > 85 %, Windows low-memory notification, or commit ≥ 90 % of commit limit | T3 on least-recently-used eligible tabs until back under threshold; never the active tab |

Low and Suspend reduce RAM but **not commit charge**; only T3 releases commit, which is why Protect also watches commit.

Budget scales with installed RAM (e.g. 25 % of physical as a soft group budget). Hysteresis (5 %) prevents flapping.

### 9.3 Policy engine (pure)

Implemented in `src/performance/` (ADR 0005):

```rust
// policy.rs — strongest allowed action for one tab, and the per-tick plan (discard budget, LRU first)
pub fn decide(prefs: &ResourcePreferences, timings: &ModeTimings, pressure: MemoryPressure, tab: &TabResourceInfo) -> TabAction;
pub fn plan(prefs: &ResourcePreferences, timings: &ModeTimings, pressure: MemoryPressure, tabs: &[TabResourceInfo]) -> Vec<(TabId, TabAction)>;
// pressure.rs — hysteresis + 2-sample confirmation;  resource_manager.rs — one tick = classify + plan
```

`TabAction` = `KeepAlive | ReduceMemory | Suspend | Discard`. The policy only **proposes**; the app validates
against the tab lifecycle and executes through the `Engine` trait. Sampling runs on the **monitor thread**
(`performance/sampler.rs`): every 5 s at Normal pressure, every 1 s above it, it reads system memory and the private
working set / private bytes of `drift.exe` and every engine process, then posts `WM_APP_MEMORY_SAMPLE`. The UI
thread hands it the engine's process list (`Engine::processes`, from `GetProcessInfos`, which must be called on the
UI thread) whenever that list changes, and runs the policy on each reading.

### 9.4 User controls — resource modes (ADR 0005)

**Performance · Balanced (default) · Memory Saver**, stored in `settings.toml` under `[resource_preferences]`
with `automatic_tab_suspension`, `protect_pinned_tabs`, `protect_audio_tabs` and `never_sleep_sites` (MVP 0.4: a list
of sites whose tabs are never suspended or discarded; subdomains included). Edited by hand until the
`drift://settings` page (MVP 0.5); later addition: sleeping indicator toggle.

---

## 10. UI architecture & design system

### 10.1 Rendering approach

- **Top-level window:** Win32, custom frame via `WM_NCCALCSIZE`; `WM_NCHITTEST` for drag regions, caption buttons and resize borders; Snap Layouts support on the maximize button.
- **Backdrop:** Windows 11 Mica via `DwmSetWindowAttribute(DWMWA_SYSTEMBACKDROP_TYPE)`; solid fallback on Windows 10.
- **Chrome drawing:** Direct2D + DirectWrite into the top band (title bar + tab strip + toolbar). Retained-mode widget tree with dirty-rect invalidation; no continuous redraw loop.
- **Address bar:** native `EDIT` control, subclassed and restyled — gives IME, selection, clipboard, accessibility for free.
- **Content area:** WebView2 controller bounds = window client rect minus chrome height.
- **Internal pages** (new tab, settings, history, downloads): local HTML served through a virtual host mapping inside the tab's own WebView — not a second runtime.
- **DPI:** Per-Monitor V2 manifest; all layout in DIPs, scaled on `WM_DPICHANGED`.
- **Accessibility:** UI Automation providers for tab strip and toolbar buttons (MVP 0.5+); keyboard reachable from 0.2.

### 10.2 Layout (design v2, approved)

```
┌──────────────────────────────────────────────────────────────────────┐
│ [D] (Tab 1 ×)( Tab 2 ×)( Tab 3 ☾) +          (drag area)    ─  ▢  ✕ │  Title bar + tab pills  44 dip
│ ←  →  ⟳        ( [🔒 example.com] /path                ☆ )  (☾ 2) ⬇ ⋯ │  Toolbar                48 dip
│ ╭──────────────────────────────────────────────────────────────────╮ │  ← progress bar on card top edge
│ │                                                                  │ │
│ │                 WebView2 content (floating page card)            │ │
│ │                                                                  │ │
│ ╰──────────────────────────────────────────────────────────────────╯ │  8 dip inset left/right/bottom
└──────────────────────────────────────────────────────────────────────┘
```

### 10.3 Design tokens (summary — full spec in `docs/design/tokens.md`)

| Token group | Values |
|---|---|
| Brand | D-Wake monogram · Drift Indigo `#5B5BF0` (dark `#8E8EFF`) |
| Typeface | Segoe UI Variable (Text for UI, Display for headings); fallback Segoe UI |
| Type scale | 11 caption · 12 tab · 13 chip · 14 address · 30 display |
| Spacing | 4-dip grid: 4, 8, 12, 16, 20, 24, 32, 40 |
| Radius | 10 (tabs, buttons) · 12 (page card, flyouts) · 18 (address pill) |
| Motion | 83 ms hover/press · 167 ms tab open/close · 250 ms reorder; respects "Animation effects off" |
| Signature | Floating page card on Mica · site chip in address bar · "N sleeping" memory pill |
| Icons | 16 dip outline glyphs, 1.6 dip stroke, authored as SVG, rendered as D2D geometry |

### 10.4 Components

| Component | States | MVP |
|---|---|---|
| Caption buttons | rest, hover, pressed, inactive window | 0.2 |
| Tab | active, inactive, hover, loading, sleeping (dimmed + moon badge), discarded, pinned, audible, crashed | 0.2–0.3 |
| New tab button | rest, hover, pressed | 0.2 |
| Toolbar button | rest, hover, pressed, disabled | 0.2 |
| Address bar | idle, focused, editing, secure/insecure/internal indicator | 0.2 |
| Progress bar | indeterminate start, determinate, complete fade | 0.2 |
| Menu / flyout | items, separators, shortcuts, submenus | 0.2 |
| Permission prompt | anchored flyout under address bar | 0.5 |
| Download shelf / flyout | in progress, done, failed | 0.5 |

### 10.5 Design deliverables

- `docs/design/tokens.md` — authoritative tokens (mirrored by `src/ui/theme.rs`).
- `docs/design/mockups/` — SVG/HTML mockups for each component state, light and dark.
- `assets/icons/` — app icon (16→256 px .ico) and toolbar glyph SVG sources.
- Figma file (maintained by design) built from the same tokens.

---

## 11. Browser services

| Service | Responsibility | Storage | MVP |
|---|---|---|---|
| `settings` | Load/save/validate user preferences, change notifications | `settings.toml` | 0.2 |
| `search` | Search engine list, default engine, URL templates | settings | 0.2 |
| `session` (core) | Snapshot open tabs; crash-safe restore | `session.toml` (atomic write) | 0.3 |
| `history` | Record visits, query for omnibox suggestions and history page | SQLite | 0.5 |
| `bookmarks` | Folders, bookmark bar, import from Chrome/Edge (later) | SQLite | 0.5 |
| `downloads` | Track, pause/resume/cancel, open folder | SQLite + WebView2 download ops | 0.5 |
| `permissions` | Per-origin decisions (camera, mic, location, notifications, clipboard) | SQLite | 0.5 |
| `privacy` | Clear browsing data, tracking-prevention level, cookie rules | SQLite + WebView2 profile APIs | 0.5 |

All services run on the service worker thread (§5) and expose a typed request/response API to the core.

---

## 12. Storage

### 12.1 Locations

```
%LOCALAPPDATA%\Drift\
├─ User Data\          WebView2 user data folder (cookies, cache, site storage — managed by WebView2)
├─ drift.db            SQLite (WAL mode)
├─ settings.toml
├─ session.toml
└─ logs\drift-YYYY-MM-DD.log  (rotated, keep 7)
```

### 12.2 SQLite schema (initial)

Each feature adds its tables in its own migration; history (`urls`, `visits`) is `0001_history.sql`, site icons for
the history page (`favicons`: host, PNG ≤ 16 KB, last seen) are `0002_favicons.sql`, bookmarks are
`0003_bookmarks.sql` (two fixed roots: 1 = bookmarks bar, 2 = other bookmarks; positions 0..n per folder).
History and icons are kept 90 days, except icons of bookmarked sites.
The tables for downloads and permissions below are the plan until their migrations land.

```sql
CREATE TABLE urls (
  id INTEGER PRIMARY KEY,
  url TEXT NOT NULL UNIQUE,
  title TEXT NOT NULL DEFAULT '',
  visit_count INTEGER NOT NULL DEFAULT 0,
  typed_count INTEGER NOT NULL DEFAULT 0,
  last_visit INTEGER NOT NULL           -- unix ms
);
CREATE TABLE visits (
  id INTEGER PRIMARY KEY,
  url_id INTEGER NOT NULL REFERENCES urls(id) ON DELETE CASCADE,
  visit_time INTEGER NOT NULL,
  transition INTEGER NOT NULL           -- 0 = link, 1 = typed (reloads aren't recorded)
);
CREATE INDEX visits_time ON visits(visit_time);
CREATE INDEX visits_url ON visits(url_id);

CREATE TABLE bookmarks (
  id INTEGER PRIMARY KEY,
  parent_id INTEGER REFERENCES bookmarks(id) ON DELETE CASCADE,
  kind INTEGER NOT NULL,                -- 0 = folder, 1 = url
  title TEXT NOT NULL,
  url TEXT,
  position INTEGER NOT NULL,
  created INTEGER NOT NULL
);

CREATE TABLE downloads (
  id INTEGER PRIMARY KEY,
  url TEXT NOT NULL,
  path TEXT NOT NULL,
  mime TEXT,
  total_bytes INTEGER,
  received_bytes INTEGER NOT NULL DEFAULT 0,
  state INTEGER NOT NULL,               -- in_progress, complete, failed, cancelled
  started INTEGER NOT NULL,
  ended INTEGER
);

CREATE TABLE site_permissions (
  origin TEXT NOT NULL,
  kind INTEGER NOT NULL,
  decision INTEGER NOT NULL,            -- allow, block, ask
  updated INTEGER NOT NULL,
  PRIMARY KEY (origin, kind)
);
```

Migrations are numbered SQL files built into the exe (`src/storage/migrations/`), applied on the service
worker thread when it opens the database, each in its own transaction. `PRAGMA user_version` records how
many have run (ADR 0008).

### 12.3 Session file

`session.toml` (TOML, like settings — no extra dependency). Written atomically (temp file → rename) by the
session writer thread (`services/session_writer.rs`) on every tab change, coalesced over 250 ms, and flushed
on exit. Contains the active index and per-tab `{ url, title, pinned, muted }`; an unreadable file is kept as
`.bad`. Restored tabs start `NotCreated` except the active one. Window bounds are not saved yet.

---

## 13. Error handling, logging & crash recovery

- **Errors:** `thiserror` enums per module (`EngineError`, `StorageError`, …); `anyhow` only in `main.rs`.
- **No panics in normal flow.** A panic hook logs the panic with a backtrace and writes a minidump; a run marker
  tells the next start that Drift crashed, and the window says so and offers the tabs (ADR 0019).
- **Logging:** `tracing` with file + debug-console sinks; `RUST_LOG`-style filter in settings; no URLs logged at `info` level in release (privacy).
- **WebView2 failures:**

| Failure | Response |
|---|---|
| Runtime missing | Setup installs it with Microsoft's bootstrapper; if it is removed later, a dialog offers the download page (ADR 0020) |
| Environment creation fails | Dialog + log; exit cleanly |
| Renderer crash (`ProcessFailed`, render process exited) | Mark tab crashed, show internal error page with Reload |
| Browser process exited | Recreate environment, recreate live tabs from records; more than 3 times in 2 minutes: dialog and exit (ADR 0019) |
| Unhandled Windows exception | Minidump in `crashes\`, then Windows ends Drift (ADR 0019) |
| Navigation error | Internal error page (offline, DNS, cert) with retry |

---

## 14. Security & privacy

- WebView2 sandbox and site isolation stay on; no flags weakening them.
- Host → page messaging (`Engine::post_json`, ADR 0007) only to internal pages, and only after the engine checked the view's
  current URL is that page. Page → host messaging (`WebMessageReceived`, ADR 0009) only from the top-level document of
  an internal page: the engine checks the host, the dispatcher checks the exact page in that tab, and each page has a
  closed set of requests with bounded sizes.
- No host objects injected into arbitrary websites.
- Omnibox rejects `javascript:` URLs. Web content can navigate to an internal page (it can't read it); internal pages
  that accept input refuse to run inside a frame.
- Default tracking prevention: **Balanced** (WebView2 `PreferredTrackingPreventionLevel`).
- No telemetry by default. Any future telemetry is opt-in and documented.
- Release builds are code-signed (1.0).

---

## 15. Testing strategy

| Level | What | How |
|---|---|---|
| Unit | Omnibox resolution, lifecycle state machine, resource policy, session (de)serialization, settings validation, SQL queries | `cargo test`, in-memory SQLite |
| Core integration | Dispatcher + tab manager + policy against `FakeEngine` | `tests/core_*.rs` |
| Engine integration | Real WebView2: create view, navigate to local test pages, suspend/resume, close → no orphans | `tests/engine_*.rs`, `#[ignore]` by default, run on Windows CI |
| Manual / exploratory | DPI changes, multi-monitor, dark mode, Snap Layouts, keyboard-only use | Checklist in `docs/testing/manual.md` |
| Performance | Benchmarks in §16 | `scripts/bench.ps1`, results in `docs/benchmarks/` |

Quality gate on every change: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.

---

## 16. Performance measurement

### 16.1 Metrics

| Metric | Definition |
|---|---|
| Cold startup | Process start → first page `NavigationCompleted`, after reboot / cache flush |
| Warm startup | Same, second launch |
| Time to chrome | Process start → first chrome paint |
| Idle RAM | Whole process group, one `about:blank` tab, after 60 s idle |
| RAM per tab | Δ group private bytes per additional tab from the site set |
| Sleeping-tab RAM | Group memory after N tabs suspended (vs. background) |
| Discarded-tab RAM | Group memory after N tabs discarded |
| Idle CPU | Average CPU over 5 min with 10 background tabs |
| Navigation time | `NavigationStarting` → `NavigationCompleted` for the site set |
| Restore time | Activation → first paint for sleeping and discarded tabs |

### 16.2 Method

- Same machine, Windows build, network, window size and site set (`docs/benchmarks/sites.md`: ~20 popular sites — news, video, docs, webmail, SPA).
- Drift vs. Chrome vs. Edge, default settings, fresh profiles, 5 runs each, report median and p90.
- Whole process group memory; private working set as primary number, commit as secondary.
- **No targets are set before the 0.1/0.3 baselines exist.** Targets are added to this section after baselines.

### 16.3 Targets for 1.0

Set from the 0.4 baseline (`docs/benchmarks/0.4.md`, 2026-12-12). Measured with `scripts/bench-full.ps1` on the same
machine as Chrome and Edge, Normal pressure, median of 3 clean rounds. Each target leaves room for run-to-run noise.

| Metric | 0.4 baseline | 1.0 target |
|---|---|---|
| Window responds, warm | 89 ms | ≤ 150 ms |
| First page painted, warm | 620 ms (Chrome 664, Edge 813) | no slower than Chrome or Edge |
| RAM, all 10 tabs running | 1827 MB (Edge 1840) | ≤ Edge + 5 % |
| RAM after 180 s idle | 33 % below Edge | ≥ 25 % below Edge |
| RAM after 660 s idle (tabs asleep) | 73 % below Edge | ≥ 60 % below Edge |
| Commit, all phases | −3 to +2 % vs. Edge | ≤ Edge + 5 % |
| Idle CPU, 180 s idle | 26 % of a core (Edge 28) | not above Edge's median |
| Monitor cost | 0.012 % of a core (Normal), 0.09 % (30 tabs, under pressure) | < 0.1 % of a core |
| `drift.exe` size | 1.8 MB | < 5 MB |

---

## 17. Build, tooling & distribution

- **Toolchain:** stable Rust, `x86_64-pc-windows-msvc`; `aarch64-pc-windows-msvc` evaluated for 1.0.
- **Manifest** (via `build.rs`): Per-Monitor V2 DPI awareness, Common Controls v6, supported OS GUIDs, `asInvoker`.
- **Release profile:** `lto = "thin"`, `codegen-units = 1`, `panic = "abort"` considered after crash handling lands, `strip = "symbols"` with PDBs kept for crash analysis.
- **CI** (GitHub Actions, `windows-latest`): fmt, clippy, unit tests, build release; engine tests on a schedule.
- **Installer (1.0):** per-user WiX MSI inside a bundle that installs the WebView2 Runtime when missing; file/URL associations, default-browser registration, one Drift process per profile (ADR 0020). Build: `scripts/build-installer.ps1`.
- **Updates:** post-1.0 decision.

---

## 18. MVP roadmap

Each MVP is a usable, demoable build. An MVP is **done** only when every acceptance criterion passes and the quality gate is green.

### MVP 0 — Foundations & spikes

**Goal:** remove the two biggest technical unknowns before writing product code.

| Scope | Deliverable |
|---|---|
| Repo setup | `git init`, Cargo project, `.gitignore`, `rustfmt.toml`, clippy config, CI workflow |
| Spike A — custom frame | Win32 window with custom title bar, Mica backdrop, caption buttons, Snap Layouts, WebView2 below it |
| Spike B — memory | 10 tabs on the site set: measure group memory in background vs. suspended vs. discarded |
| Spike C — binding | `windows-webview` vs. `webview2-com` checklist against §7.3 |
| ADRs | 0001 UI rendering approach · 0002 WebView2 binding · 0003 threading model |
| Design | Brand direction, app icon v1, `tokens.md` v1, mockups for title bar + tab strip + toolbar (light & dark) |

**Acceptance:** spike results written in `docs/benchmarks/spike-b.md`; ADRs accepted; design direction approved by product owner.

---

### MVP 0.1 — Engine Host

**Goal:** a native window that browses the web reliably.

**Features**
- Win32 main window (standard frame is fine here), Per-Monitor V2 DPI aware.
- WebView2 runtime check with a helpful error dialog.
- Shared environment with explicit user-data folder.
- One WebView filling the client area; resizes with the window.
- Minimal temporary input: Ctrl+L prompt or simple native edit for URL entry.
- Back (Alt+←), Forward (Alt+→), Reload (F5 / Ctrl+R), Hard reload (Ctrl+F5), Stop (Esc).
- Window title shows page title.
- Navigation errors and renderer crashes show a simple error page with retry.
- Logging to file.
- Clean shutdown.

**Modules introduced:** `main`, `app/`, `platform/{window,dpi,paths,runtime_check}`, `engine/` (trait + webview2 impl), `core/{commands,navigation}`, `models/`.

**Acceptance criteria**
- [x] Loads https://example.com, a YouTube video, Google Docs and a heavy news site correctly.
- [x] Back/forward/reload/stop work via shortcuts.
- [ ] Moving the window between 100 % and 200 % DPI monitors keeps content crisp and correctly sized. *(not yet tested — single monitor)*
- [x] Killing a renderer from Task Manager shows the error page; Reload recovers.
- [x] After closing Drift, `scripts/check-orphans.ps1` reports zero leftover WebView2 processes (10 consecutive runs).
- [x] Baseline numbers recorded: warm startup, idle RAM (`docs/benchmarks/0.1.md`; true cold start pending).
- [x] Omnibox resolver unit tests pass.

**Out of scope:** tabs, custom chrome, settings, persistence.

---

### MVP 0.2 — Native Browser Interface

**Goal:** Drift looks and feels like a real, modern Windows browser.

**Features**
- Custom frame: title bar merged with tab strip, Mica, caption buttons, Snap Layouts, correct drag/resize hit-testing.
- Direct2D/DirectWrite renderer with tokens from `ui/theme.rs`; light/dark follows Windows; accent colour follows Windows.
- Tab strip: multiple tabs, new tab (+), close (×), click to switch, middle-click close, title + favicon + loading spinner, overflow shrink.
- Toolbar: back, forward, reload/stop toggle, address bar, app menu (⋯).
- Address bar: focus with Ctrl+L / F6, select-all on focus, Enter navigates, Esc reverts, security indicator (https / http / internal).
- Search engine resolution (default configurable in settings.toml).
- Loading progress bar.
- `target=_blank` and `window.open` open as new Drift tabs.
- Local new-tab page (clock-free, minimal: search box + top sites placeholder).
- Keyboard shortcuts: Ctrl+T, Ctrl+W, Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+1…9, Ctrl+L, F11 fullscreen.
- Settings file (`settings.toml`) with defaults: search engine, theme override, homepage.
- Command/event dispatcher in `browser/` — UI is fully command-driven.

**Acceptance criteria**
- [x] Visual review against approved mockups in light and dark mode *(by eye from captures; layout metrics are unit-tested against tokens.md, pixel deviation not measured with a tool)*.
- [x] Chrome repaints only on change; idle CPU of chrome ≈ 0 % *(0 ms CPU in 30 s idle)*.
- [x] 20 tabs open/close/switch with no visible flicker and no leaked controllers (verified in logs) *(18 tabs)*.
- [x] Snap Layouts flyout appears on maximize-button hover (Windows 11).
- [x] Full keyboard operation of toolbar and tabs.
- [x] Startup time not regressed by > 10 % vs. 0.1 baseline *(same-conditions A/B, `docs/benchmarks/0.2.md`)*.
- [x] Dispatcher tests with `FakeEngine` cover new/close/activate/navigate.

**Out of scope:** sleeping tabs, session restore, history, bookmarks.

---

### MVP 0.3 — Tab Management

**Goal:** many tabs feel effortless; nothing is lost on restart.

**Features**
- Full lifecycle state machine (§8) with `Background`, `Sleeping` (`TrySuspend`), `Discarded`, `NotCreated`.
- Time-based sleeping of background tabs (fixed timer in this MVP).
- Eligibility rules: audio, capture, pinned, recent activity.
- Sleeping/discarded visual indicators on tabs.
- Session persistence: atomic `session.toml`; restore on startup with lazy tab creation.
- Crash recovery: restore last session after an unclean exit.
- Pinned tabs; drag to reorder; drag-out deferred.
- Reopen closed tab (Ctrl+Shift+T), bounded stack.
- Tab context menu: reload, duplicate, pin, mute, close others, close to the right.

**Acceptance criteria**
- [x] Lifecycle state machine: every valid/invalid transition unit-tested.
- [x] A tab playing audio is never suspended; verified by test page *(`tests/pages/audio.html`)*.
- [x] Restarting Drift with 30 tabs restores all of them; only the active tab loads at startup.
- [x] Killing Drift via Task Manager → next start restores the session.
- [x] Sleeping tab resumes with page state intact (form text, scroll) on the test page *(`tests/pages/state.html`)*.
- [x] Discarded tab reloads to the same URL.
- [x] Memory measured: background vs. sleeping vs. discarded per tab, recorded in `docs/benchmarks/0.3.md`.

**Out of scope:** pressure-adaptive policy, settings UI.

---

### MVP 0.4 — Adaptive Memory & Performance

**Goal:** Drift adapts to the machine and proves it with numbers.

**Features**
- Memory monitor (system + process group) on its own thread.
- Pressure levels Normal / Optimize / Protect with hysteresis and RAM-scaled thresholds (§9).
- Pure policy engine issuing `SuspendTab` / `DiscardTab` commands.
- `MemoryUsageTargetLevel::Low` for background tabs under Optimize.
- Windows low-memory notification handling.
- Performance settings: memory saver mode, sleep timer, never-sleep site list.
- Internal `drift://performance` page: per-tab state, group memory, current pressure level. ✅ (ADR 0007: static page,
  pure report, JSON web message on every reading while it is the active tab)
- Benchmark harness `scripts/bench.ps1` + report.
- Profiling pass on startup and tab switching.

**Acceptance criteria**
- [x] Policy unit tests with synthetic snapshots cover all three levels and hysteresis.
- [x] Stress test (open site set ×3 on an 8 GB machine or with a memory-hog tool): Drift moves through Optimize → Protect and back to Normal without crashing or discarding the active tab.
- [x] Monitor overhead < 0.1 % CPU average.
- [x] Full benchmark (§16) vs. Chrome and Edge published in `docs/benchmarks/0.4.md`.
- [x] Targets for 1.0 set in §16 based on these baselines.

---

### MVP 0.5 — Browser Services

**Goal:** Drift is usable as a daily browser.

**Features**
- SQLite storage with migrations on the service worker thread.
- History: recording, `drift://history` page with search and delete.
- Omnibox suggestions from history + bookmarks + search engine (debounced, off UI thread).
- Bookmarks: star button, bookmark bar (toggle), `drift://bookmarks` manager, folders.
- Downloads: custom flyout, progress, pause/resume/cancel, open/show in folder, `drift://downloads`.
- Permissions: Drift-styled prompt for camera, mic, location, notifications, clipboard; per-site memory; site info flyout from the lock icon.
- Privacy: clear browsing data (time ranges), tracking-prevention level, cookie controls (block third-party option), InPrivate window (separate in-memory profile).
- Settings UI: `drift://settings` (general, search, appearance, privacy, performance, downloads).
- Find in page (Ctrl+F), zoom (Ctrl +/−/0) with per-site memory, print (Ctrl+P).

**Acceptance criteria**
- [ ] 10 000 history entries: suggestion latency < 50 ms p95, UI thread never blocked > 16 ms by services.
  Latency met 2026-12-12 (p95 15.4 ms keystroke → dropdown, ADR 0010); UI-thread blocking not measured yet.
- [ ] Permission decisions persist and can be revoked from settings and site info.
- [ ] Clearing data actually removes cookies/cache (verified on a test site).
- [x] InPrivate window leaves no history, cookies or cache on disk after close.
  Verified 2026-12-13 (ADR 0018): drift.db, session.toml, settings.toml unchanged; WebView2's InPrivate
  profile folder holds only empty databases.
- [ ] Download of a 1 GB file survives pause/resume.
- [ ] Settings changes apply live without restart where possible.

---

### MVP 1.0 — Production Release

**Goal:** a signed, installable, stable browser for public users.

**Features**
- Installer (MSIX or WiX MSI per ADR) with WebView2 Evergreen bootstrapper.
- Default-browser registration, URL/file associations, jump list, taskbar pinning.
- First-run experience: welcome, theme, search engine, import bookmarks (Chrome/Edge).
- Crash handling: panic hook, minidumps, crash marker, restore prompt; optional opt-in crash reporting.
- Accessibility: moved after 1.0 (decided 2026-12-19). UI Automation for the chrome, a Narrator
  pass and a high-contrast theme are not in 1.0.
- Localization scaffolding: moved after 1.0 (decided 2026-12-19). Drift is English only until a
  translation is wanted; string tables come with the first one.
- Code signing, versioning, release notes, update strategy ADR.
- Published benchmarks vs. Chrome and Edge.

**Acceptance criteria**
- [ ] Clean install/uninstall on fresh Windows 10 22H2 and Windows 11 machines (with and without WebView2 preinstalled).
- [ ] 8-hour soak test with 50 tabs: no crash, no unbounded memory growth.
- [ ] ~~Narrator can operate tabs, toolbar and address bar.~~ Waived for 1.0: accessibility moved after 1.0.
- [ ] All targets set in §16 met or explicitly waived in release notes.
- [ ] Zero known P0/P1 bugs.

---

### Post-1.0 candidates (not committed)

Accessibility (UI Automation for the chrome, Narrator pass, high contrast) · localization (string tables) · vertical tabs · tab groups · split view · reading mode · sync · extensions (WebView2 browser extensions API) · profiles · ARM64 build · auto-update.

### Timeline summary

```mermaid
gantt
    title Drift MVP timeline (estimates, single developer)
    dateFormat YYYY-MM-DD
    axisFormat %b %d
    section Build
    MVP 0 Foundations      :m0, 2026-11-03, 7d
    MVP 0.1 Engine Host    :m1, after m0, 12d
    MVP 0.2 Native UI      :m2, after m1, 20d
    MVP 0.3 Tabs           :m3, after m2, 14d
    MVP 0.4 Memory         :m4, after m3, 14d
    MVP 0.5 Services       :m5, after m4, 28d
    MVP 1.0 Release        :m6, after m5, 28d
```

---

## 19. Risks & open questions

| Risk / question | Impact | Mitigation |
|---|---|---|
| Custom frame + WebView2 hit-testing and Snap Layouts edge cases | High | Spike A in MVP 0 before committing |
| `TrySuspend` saves less memory than hoped | Medium | Spike B measures it; Discard path is the fallback |
| Rust binding missing an API we need | Medium | `webview2-com` covers full COM surface; raw COM as last resort |
| Owner-drawn UI effort (accessibility, text, animations) | High | Native EDIT for text input; UIA work scheduled explicitly in 1.0 |
| WebView2 Evergreen runtime updates change behaviour | Medium | Engine integration tests on schedule; pin minimum runtime version |
| Shared environment means one browser-process crash affects all tabs | Medium | Recreate environment and live tabs from records (§13) |
| Extensions support expectations | Low (post-1.0) | Explicitly out of scope until 1.0 |
| Open: MSIX vs. WiX MSI | — | ADR during 1.0 |
| Open: drag tab out into new window (multi-window) | — | Decide in 0.3; architecture already keys state by `WindowId` |

---

## 20. Glossary

| Term | Meaning |
|---|---|
| **Chrome** | The browser's own interface (title bar, tabs, toolbar) — not Google Chrome |
| **Environment** | `ICoreWebView2Environment`: shared WebView2 browser process + user-data folder |
| **Controller** | `ICoreWebView2Controller`: hosts one WebView in our window (bounds, visibility, focus) |
| **Live view** | A tab that currently has a controller |
| **Sleeping** | Live view suspended via `TrySuspend`; page state kept, timers paused |
| **Discarded** | Controller closed; only the tab record remains; reload on activation |
| **Process group** | All `msedgewebview2.exe` processes belonging to Drift's environment |
| **Pressure level** | Normal / Optimize / Protect, from the memory monitor |
| **ADR** | Architecture Decision Record in `docs/adr/` |
| **DIP** | Device-independent pixel (1/96 inch) |
