# ADR 0006 — Hosting the native chrome around the web views

- Status: Accepted
- Date: 2026-11-03
- Builds on: ADR 0001 (native Direct2D chrome), ADR 0003 (threading model)

## Context

MVP 0.2 builds the approved v2 chrome: tabs in the title bar over Mica, a toolbar with an address pill
and site chip, and the web content in a floating card with rounded corners. Building it exposed four
problems that the spikes didn't cover:

1. With the DWM frame extended over the whole client area (needed for Mica), GDI-drawn controls write
   zero alpha and render see-through. The native address `EDIT` was unreadable.
2. A WebView2 controller is a rectangular child window; the design wants rounded card corners.
3. Minimize/maximize, full screen and popup menus send messages synchronously or run a modal loop.
   Called while the app is borrowed, the re-entrant messages are dropped (`WM_SIZE` lost, `WM_PAINT`
   spinning during a menu).
4. `window.open` / `target=_blank` must open as Drift tabs without breaking `window.opener`.

## Decision

1. **The address field is a layered child window** (`WS_EX_LAYERED`, opaque): it gets its own surface,
   which DWM composites correctly over Mica. It is borderless, shown only while editing, and sits inside
   the Direct2D pill; when not editing, the pill draws the security icon, site chip and path itself.
2. **Web views live in a page-host child window** whose rounded window region (`SetWindowRgn`) clips
   them. The engine's parent window is the page host, not the main window; view bounds are relative to it.
   The ring and shadow are drawn by the chrome around it. In full screen the region is removed.
3. **Window actions are queued.** The app pushes a `WindowAction` (caption button, app menu, full screen)
   and posts `WM_APP_WINDOW_ACTIONS`; the window procedure runs it after the app borrow ends. Address-field
   focus changes (`EN_SETFOCUS` / `EN_KILLFOCUS`, sent from inside `SetFocus`) are likewise re-posted.
4. **Popups are adopted, not re-navigated.** `NewWindowRequested` is deferred; the app creates a tab next
   to the opener and the engine creates its controller and calls `SetNewWindow` before completing the
   deferral. If that fails, the request is marked handled and the tab loads the URL in a normal view.

## Consequences

- Window regions are aliased; the anti-aliased ring drawn around the card hides most of the stair-step.
  Visual hosting (DirectComposition) would give smooth corners but is a larger change; revisit only if
  the aliasing is noticeable.
- The progress bar cannot be drawn over a child window, so it sits on the 2 dip just above the card edge.
- Measured cost (`docs/benchmarks/0.2.md`): `drift.exe` +10 MB private working set. Startup is not slower
  than 0.1 once the chrome is built after `ShowWindow` (engine first, then show, then chrome).
- Verified: a page writing into its `window.open('')` window works, and `w.opener === window` is true.
