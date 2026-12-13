# Session notes

## Done (0.5)
- History: SQLite on the service worker (ADR 0008), `drift://history` (ADR 0009), 90-day retention.
- Address bar suggestions from history and open tabs (ADR 0010).
- Bookmarks steps 1–3 (2026-12-12, committed on branch `0.5`):
  1. Migration `0003_bookmarks.sql`, `services/bookmarks.rs`, worker jobs; every change answers with a
     `Reply::Bookmarks(snapshot)` (also once at startup, and when a bar site's icon changes).
  2. Star in the address pill + Ctrl+D (`Command::ToggleBookmark`, dispatcher decides add/remove).
  3. Bookmarks bar (`ui/bookmark_bar.rs` layout, `app/bookmarks.rs` clicks and menus), Ctrl+Shift+B,
     `show_bookmark_bar` saved through `Job::SaveSettings` on the worker. Screenshot-checked.
- Bookmarks steps 4–5 (2026-12-13, not committed):
  4. `drift://bookmarks` manager (ADR 0011): tree, list, search, add, edit/move dialog, drag and drop,
     Alt+Up/Down, delete (confirm for folders/several). Ctrl+Shift+O, ⋯ menu, bar right-click menu.
     Page gets the whole tree on load and after every snapshot; icons via `Job::SiteIcons`.
  5. Bookmarks in address bar suggestions (ADR 0010 addendum): worker query, ≤ 3 star rows above history.
  Checked in the real app through the DevTools port (23 page checks + drag and drop), see Testing tip.

- Find/zoom/print (2026-12-13, not committed, ADR 0012): engine find bar and print preview; zoom per
  site in `zoom_levels` (migration 0004), "125%" chip in the pill, ⋯ menu entries. Checked in the real
  app (menu, chip, find bar, print preview, stored level applied after restart). **Not checked:** Ctrl+wheel
  saving (needs real input; relies on `ZoomFactorChanged`, which didn't fire for Drift's own SetZoomFactor).
- Settings page (2026-12-13, not committed, ADR 0013): `drift://settings` (⋯ → Settings). Startup,
  theme (chrome + engine color scheme), search engine (rewrites newtab.html on the worker), bookmarks bar,
  memory settings. Page sends only changed keys; app applies, saves, posts to all settings pages.
  Real-app check: 16 DevTools checks + restart (new tab only, dark) + screenshot.

- Downloads done (2026-12-13, not committed, ADR 0014): toolbar button + native flyout, `drift://downloads`
  (Ctrl+J), SQLite migration 0005, folder setting with Windows folder picker on drift://settings, closed
  tabs' views parked until their downloads end, downloading tabs never sleep, blank download-only popup
  closes. WebView2's CONNECTION_ABORTED (= ERR_ABORTED: download, 204, blocked) is now Cancelled, not an
  error page; the address goes back. Real app: test_downloads.py 17/17, 1 GB pause/resume 8/8 with a
  byte check. Test profile's `download_folder` points at scratchpad `dl`: never the real Downloads.

## Next: start here
Permissions next, then privacy/InPrivate.
Permissions must handle MULTIPLE_AUTOMATIC_DOWNLOADS: without a prompt, Chromium blocks a page's second
script-started download until it reloads.
Clear browsing data belongs with privacy (a section on the settings page).

Not now (bookmarks): import from Chrome/Edge (first-run, 1.0), drag-and-drop on the bar, undo after delete,
sync, keyboard focus on bar items, icons in bar folder menus.

## Open questions
- Ctrl+click / middle-click on a bookmark opens a new tab **in the foreground** (like popups do now).
  Chrome opens it in the background; that needs a "create view while hidden" lifecycle path. Worth doing?

## Decisions
- Snapshot to the UI thread instead of per-query replies: bookmarks change rarely and the bar and star need
  them on every paint. Measured with 5 000 (release): snapshot 10 ms on the worker, page JSON 0.7 ms on
  the UI thread (was 38 ms with `serde_json::Value`; written directly now). Bar chips measured: first 300.
- Star adds to the bookmarks bar root; removing removes every bookmark of that URL.
- Bar shown by default. Right-click delete only for pages, not folders (no undo yet).

## Testing tip
- Real-app checks use a separate profile: set `LOCALAPPDATA` to a scratch folder before starting
  `drift.exe`, and capture with PrintWindow (make the capturing process DPI-aware). Don't inject keys:
  they go to whatever window is in front.
- Internal pages can be driven without keys: set `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333`
  and use the DevTools protocol (Python `websocket-client`) to click and read the page.
- Chrome menus can be driven without keys: post a click to Drift's window at ⋯, then post VK_DOWN/VK_RETURN
  `WM_KEYDOWN` to the `#32768` menu window (posted mouse clicks on menu items are ignored).
  WebView2's find bar and print preview are separate windows: composite them into the capture.
- Start downloads in tests with a DevTools `Input.dispatchMouseEvent` click (a user gesture); script
  clicks get blocked after the first. Run `cargo build` before real-app tests (`cargo test` doesn't
  rebuild drift.exe).
- The address-bar dropdown can't be tested from the background: Windows won't give a background
  window keyboard focus, and the dropdown only opens while the field has focus. Check it by hand.
