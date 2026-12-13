# ADR 0018 — InPrivate windows

- Status: Accepted
- Date: 2026-12-13
- Builds on: ADR 0003 (threading), ADR 0008 (storage), ADR 0017 (privacy settings)

## Context

An InPrivate window must leave no history, cookies or cache on disk after it closes (ARCHITECTURE.md,
0.5 acceptance criteria). Drift's app runs one window with one dispatcher in one process. Supporting
several windows in one process is a large refactor that this feature doesn't need.

## Decision

- **A separate process.** "New InPrivate window" (⋯ menu, Ctrl+Shift+N) starts `drift.exe --inprivate`.
  The new process inherits the environment, so it uses the same data folder and the same engine options
  and joins the same WebView2 browser process. It creates its own `ICoreWebView2Environment` object;
  tabs still never get their own environment.
- **Engine profile.** Its views are created with `ICoreWebView2ControllerOptions`: profile name
  `InPrivate`, InPrivate mode on. WebView2 keeps that profile's cookies, cache and storage in memory and
  drops them when the last view closes. Every InPrivate window shares it, as in other browsers.
- **Drift's own data.** The service worker uses an in-memory SQLite database (`db::open_private`). It
  starts with the site icons and zoom levels of `drift.db`, and with no history, downloads list or site
  permissions. The file's `bookmarks` table is attached in place of the in-memory one, so the bookmarks
  bar works and a bookmark added in an InPrivate window is kept. Nothing else reaches `drift.db`.
- **No session, no settings writes.** The window starts with one new tab and never writes `session.toml`.
  Settings are read from `settings.toml`; changes made in the window apply to it only, and the settings
  page says so.
- **Internal pages** are written to `inprivate-pages`, so the InPrivate new-tab page (with its note)
  doesn't replace the normal one.
- **Look.** The chrome is always dark, an "InPrivate" label sits between the logo and the tabs, and the
  window title starts with "InPrivate - ".
- Downloaded files are kept, with the same dangerous-file handling (ADR 0016); the downloads list lasts
  until the window closes.

## Consequences

- Each InPrivate window costs one more `drift.exe` (its own memory monitor and suspension policy). Both
  processes react to the same system memory pressure; they don't coordinate. Not measured yet.
- A bookmark added in an InPrivate window shows in the normal window after its next bookmark change or
  restart.
- WebView2 creates `EBWebView\WV2Profile_inprivate` with empty databases. Checked after every Drift exited:
  0 history rows, 0 cookies, 0 cached files, and no file mentions the pages visited.
- Both processes append to the same log file; each start logs `in_private` and the process id.
- Opening a link in an InPrivate window from the page menu, and a separate taskbar group, are not done.
