# ADR 0010 — Address bar suggestions

- Status: Accepted
- Date: 2026-12-12
- Builds on: ADR 0001 (native chrome), ADR 0006 (chrome hosting), ADR 0008 (service worker)

## Context

MVP 0.5 step 3: suggestions while typing in the address bar, from history (bookmarks in step 4), with
< 50 ms p95 latency at 10 000 history entries and no service work on the UI thread. The dropdown has to
cover the top of the page, but the web views are child windows: the Direct2D chrome can't draw over them.

## Decision

- **The dropdown is its own popup window** (`WS_POPUP`, owned by the main window, `WS_EX_NOACTIVATE`,
  `CS_DROPSHADOW`, DWM rounded corners), drawn with Direct2D like the chrome. It never takes activation
  (`MA_NOACTIVATE`), so the address field keeps the keyboard while a row is clicked. It closes when the
  field loses focus, the window moves, resizes or deactivates, or the text is emptied.
- **Each change of the text is a numbered request to the service worker.** The worker skips requests a
  newer one has replaced, so fast typing doesn't queue work. It finds pages whose address or title
  contains every word (`LIKE`, up to 200), ranks them (`services::history::rank`) and sends back the best
  12 with their sites' icons. The UI thread only builds the rows (`browser::suggest`, pure) and paints.
- **Ranking:** how the text matches × how much the page is used. A site that starts with the first word
  (4000, or 3000 if the rest of the text doesn't follow on) beats a word in a title (600) beats any other
  match (300). Use is `1 + ln(1 + visits + 3 × typed)`, times recency (≤ 4 days 1.0, ≤ 14 0.7, ≤ 31 0.5,
  older 0.3), times a small preference for short addresses.
- **Rows:** the first is what Enter does with the text (open it, or search). If that opens an address, the
  second searches for the text. Then up to 2 matching open tabs and history, 7 rows at most; a page
  already open in a tab is offered as "Switch to tab". Up/Down select a row and show its address in the
  field; Esc closes the dropdown and drops the completion, a second Esc leaves the field.
- **Inline completion** only for sites used on purpose (typed before, or visited at least twice), only
  when the text grew at its end, and never after Backspace/Delete. A prefix of a site completes to the
  site, not to a deep link; the completed part is selected, so typing replaces it.
- **No suggestions from the search engine yet:** they would send every keystroke to Google. To be offered
  as an opt-in setting with `drift://settings` (step 8).

## Consequences

- Measured (release, 10 008 addresses / 14 959 visits): keystroke to updated dropdown median 8.9 ms,
  p95 15.4 ms, max 23.4 ms (47 keystrokes).
- Screen readers don't announce the rows yet (UI Automation for the chrome is 1.0 work).
- Matching is `LIKE` (ASCII case-insensitive) plus a Unicode-aware check in Rust; a full-text index can
  replace it if history grows well past 10 000 pages.

## Addendum — bookmarks (2026-12-13)

- The worker also matches bookmarks (`bookmarks::suggest_candidates`: every word in the address or the
  bookmark's own title), joins their history counts and ranks them with the same `history::rank`. The
  reply carries them separately, with their icons.
- Rows: the first row, matching open tabs, then up to 3 bookmarks (marked with a filled star), then history.
  A page shows once; an open bookmark is offered as "Switch to tab".
- A bookmarked site completes inline even if never visited, after history sites used on purpose.
- Measured (release, 5 000 bookmarks, in memory): bookmark query and ranking median 2–6 ms, p95 ≤ 9.4 ms
  per keystroke, on the worker.
