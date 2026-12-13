# ADR 0009 — Messages from internal pages to Drift

- Status: Accepted
- Date: 2026-12-12
- Builds on: ADR 0007 (internal page data), ADR 0008 (service worker)

## Context

`drift://history` (MVP 0.5 step 2) must ask Drift for data (search, next page) and change it (delete). ADR 0007
only allowed host → page messages. Web pages share the same engine, can link to
`https://drift.internal/history.html`, and can frame it (`DENY_CORS` allows cross-origin frames). A web page
must never be able to read or delete history.

## Decision

- **The engine passes on page → host messages only from its own pages.** One `WebMessageReceived` handler
  per view, which sees only top-level documents (frames have their own event, which Drift doesn't
  subscribe to). A message is passed on as `EngineEvent::PageMessage` only if its source is `https://` on
  one of Drift's virtual hosts; others are dropped (debug log).
- **The dispatcher accepts only the history page, still showing in that tab:** the message's source and the
  tab's URL must both be `history.html` (fragment ignored).
- **A closed set of requests with bounded sizes** (`browser/history_page.rs`): `query` (search text ≤ 200
  characters, fixed page size 100, cursor), `delete` (≤ 10 000 visit ids), `open` (only for `file://` rows,
  which web pages may not open; the URL must be one history could contain, so never a script or an
  internal page). Unknown types or fields are ignored.
- **Replies** go back through the service worker's reply queue (`WM_APP_SERVICE_REPLY`) and `post_json`,
  which checks the view still shows the history page. A background history tab can receive them; a
  sleeping one can't (the page asks again when it loads).
- **The page itself** refuses to run inside a frame, uses a strict CSP (`img-src data:` added for site
  icons), and builds its DOM with `textContent`. History rows are ordinary links, so click, Ctrl+click,
  middle-click and the context menu behave as on any page.

## Consequences

- Clickjacking through a frame can't delete history: a framed copy doesn't run, and frames can't send
  messages that Drift reads.
- A web page can still navigate a tab to the history page; the user then sees their own history, which the
  site can't read (another origin).
- Later internal pages that need input (`drift://settings`, downloads) add their own request set and the
  same two checks (engine: own host; dispatcher: exact page in that tab).
