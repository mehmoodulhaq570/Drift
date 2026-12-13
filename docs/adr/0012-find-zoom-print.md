# ADR 0012 — Find in page, zoom and print

- Status: Accepted
- Date: 2026-12-13
- Builds on: ADR 0002 (WebView2 binding), ADR 0008 (service worker)

## Context

MVP 0.5 needs find in page (Ctrl+F), zoom (Ctrl +/−/0) remembered per site, and print (Ctrl+P). WebView2
handles some of these keys itself while the page has focus, but not while Drift's chrome has focus, not
from Drift's menu, and its zoom is per view, not per site: it stays the same when the tab moves to
another site, and a new view always starts at 100 %.

## Decision

- **Find and print use the engine's own UI.** `Engine::find` starts WebView2's Find API with its default
  find bar (it takes the text and handles Enter, F3, Esc and the match count). `Engine::print` opens the
  engine's print preview (`ShowPrintUI`, browser dialog). A native find bar can replace the default one
  later without changing the command path. Needs WebView2 Runtime with `ICoreWebView2_28` (Find) and
  `ICoreWebView2_16` (print); on older runtimes the command logs a warning and does nothing.
- **Ctrl +/−/0 are Drift's everywhere** (consumed in the page too), so zoom always goes through Drift and is
  saved. **Ctrl+F and Ctrl+P go to the page first**, as in Chrome: web apps such as online editors have
  their own find and print. If the page doesn't use them, WebView2 opens the same find bar and print
  preview. Drift runs them itself when its chrome has focus and from the ⋯ menu. Ctrl+wheel and pinch stay
  with WebView2.
- **Zoom is whole percents** with Chrome's steps (25 … 500). Each tab records its view's zoom and the site
  (host) it belongs to.
  - When a tab's page changes to another site (`SourceChanged`), it gets that site's saved zoom, or 100 %.
  - Ctrl +/−/0 set the zoom and save it for the site at once; other tabs on that site follow.
  - Zoom changed in the page (Ctrl+wheel) arrives as `EngineEvent::ZoomChanged` and is saved the same way.
    The engine doesn't reliably report zoom that Drift set itself, so Drift never waits for that.
- **Saved in `drift.db`** (`zoom_levels`, migration 0004), written by the service worker. 100 % removes the
  row. The worker sends all levels once at startup; the dispatcher keeps them in a map.
- **The address pill shows "125%"** left of the star while the page isn't at 100 %; clicking it resets.
  The ⋯ menu has Zoom in/out, Reset zoom (with the current level), Find on page and Print.

## Consequences

- Zoom is per host, not per origin: `http` and `https` of a site share it, and all of Drift's internal pages
  share one level.
- A tab opened before the saved levels arrive (first fraction of a second) gets its site's zoom when they do.
- The default find bar looks like Edge's, not like Drift's chrome.
