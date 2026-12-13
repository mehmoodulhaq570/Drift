# ADR 0017 — Clear browsing data and tracking prevention

- Status: Accepted
- Date: 2026-12-13
- Builds on: ADR 0010 (history), ADR 0013 (settings page), ADR 0014 (downloads)

## Context

Users need a way to remove what Drift and the engine keep about their browsing, and to choose how strictly
trackers are blocked. WebView2 has both: `ICoreWebView2Profile2::ClearBrowsingData*` and
`ICoreWebView2Profile3::PreferredTrackingPreventionLevel`.

## Decision

- **Clear browsing data** is a section on `drift://settings` with four choices and a time range (last hour,
  24 hours, 7 days, 4 weeks, all time):
  - Browsing history: Drift's visits in the range, pages left without visits, and the site icons stored
    in the range (bookmarked sites keep theirs). The engine's own history goes too.
  - Cookies and site data: the engine's cookies, storage, IndexedDB, service workers and similar
    (`ALL_SITE`).
  - Cached images and files: the engine's disk cache.
  - Downloads list: finished downloads started in the range, as "Clear list" does. Files stay. Running
    downloads and dangerous files waiting for Keep or Discard (ADR 0016) stay.
- Drift's own data is cleared on the service worker. The engine call completes asynchronously; the page
  shows "Clearing…" and hears when the engine is done.
- Site permissions (ADR 0015), bookmarks and settings are never cleared here.
- **Tracking prevention** is a setting (`tracking_prevention`: off, basic, balanced, strict; default
  balanced, the engine's own default) applied to the shared profile at startup and when it changes.
  Runtimes without `ICoreWebView2Profile3` keep the engine's default and log a warning.

## Consequences

- The level applies to the whole profile at once, as with the other profile settings.
- Clearing is not undoable. The page has no extra confirmation step; the default choices leave the
  downloads list alone.
- Checked in the real app: cookies and history cleared for "all time", tracking level saved and applied
  without errors.
- InPrivate windows are a separate plan (they need a second, non-persistent profile and a second window).
