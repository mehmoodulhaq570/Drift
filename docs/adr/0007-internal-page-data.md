# ADR 0007 — How internal pages get live data

- Status: Accepted
- Date: 2026-11-07
- Builds on: ADR 0003 (threading model), ADR 0006 (chrome hosting)

## Context

`drift://performance` (MVP 0.4) shows tab states, the process group's memory and memory pressure, updated
with every memory reading (every 5 s, every 1 s above Normal). Internal pages are static files served from
`%LOCALAPPDATA%\Drift\pages` through the `drift.internal` virtual host; the new-tab page only needed values
fixed at write time. The performance page needs data that changes every second, and later pages
(`drift://settings`, history, downloads) will too.

Options considered:
- **Rewrite the page file and reload it** on every reading: disk I/O on the UI thread every second, flicker,
  lost scroll position.
- **Inject script (`ExecuteScript`)** with the data inlined: works, but builds JavaScript from strings.
- **Web messages (`PostWebMessageAsJson`)**: the page listens on `window.chrome.webview`; the data is JSON.

## Decision

- **Web messages, host → page only.** `Engine::post_json(tab, expected_url, json)` sends a JSON message to a
  tab's page. No `WebMessageReceived` handler is added: the page can't send anything back yet.
- **The engine checks the document before sending:** the view's current `Source` must equal the expected
  internal URL, so a site the user has navigated to in that tab never receives the message.
- **Only the active tab is fed**, and only after it finished loading (its listener exists only then). A
  background performance tab receives nothing and can sleep like any other tab. A page that just became
  active or finished loading gets the latest reading at once instead of waiting for the next.
- **The report is built by a pure function** (`ui/performance_page.rs`) from the latest reading, the tabs and
  the policy's decisions, and serialised with `serde_json` (new dependency: tab titles and URLs are arbitrary
  text, so the escaping must be exact).
- **`drift://` names map to served URLs** in `tabs/manager.rs` (`drift://performance` →
  `https://drift.internal/performance.html`); the address bar shows the `drift://` name. Unknown names are
  rejected like a blocked scheme.
- The page builds its DOM with `textContent` only (no `innerHTML`), and keeps the strict CSP of the
  new-tab page.

## Consequences

- Internal pages that need live data follow the same pattern: a static page, a pure report builder, and
  `post_json` while the page is the active tab.
- A website can still link to `https://drift.internal/performance.html`; the page it opens is Drift's own,
  and data is posted only to a top-level document at that exact URL. If an internal page ever accepts input
  from the page side, it needs `WebMessageReceived` with a source check on every message (ARCHITECTURE §14).
- serde_json is now a dependency (with its small `zmij` float formatter).
