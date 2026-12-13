# ADR 0011 — The bookmarks manager page

- Status: Accepted
- Date: 2026-12-13
- Builds on: ADR 0007 (internal page data), ADR 0009 (page → host messages)

## Context

MVP 0.5 needs `drift://bookmarks`: a folder tree, search, add, rename/edit, move and delete. Unlike the
history page, the data is small and already on the UI thread: the worker sends the whole tree as a
snapshot after every change, for the star and the bar. Bookmarks also change from outside the page (star,
bar menu), and an open manager should show that.

## Decision

- **The page gets the whole tree, never a part.** It asks once when it loads (`tree`), and the app posts the
  tree to every open bookmarks tab after each new snapshot, whatever caused it. The page draws only from
  the latest tree; it never changes its own copy. Search runs in the page over that tree.
- **Same two checks as the history page** (ADR 0009): the engine passes on messages only from its own host,
  and the dispatcher accepts them only from `bookmarks.html` still shown in that tab. The pages can't send
  each other's requests.
- **A closed set of requests with bounded sizes** (`browser/bookmarks_page.rs`): `tree`, `icons` (≤ 500
  hosts), `add`, `addFolder`, `edit`, `move`, `delete` (≤ 10 000 ids), `open` (only `file://`, as on the
  history page). They map one-to-one onto `BookmarkWrite`; the service still refuses changes that don't make
  sense (moving a root, a folder into itself).
- **Typed addresses are completed like the address bar does** (`example.com` → `https://example.com/`, with
  host lower-cased and `/` for an empty path, so the star finds the page once it loads). Text that isn't a
  web or file address (a search, a script, a `drift://` page) is answered with `rejected`, and nothing is
  written.
- **Site icons are asked for separately** (`icons` → a worker job → `data:` URLs). The snapshot carries icons
  only for sites on the bar; sending every icon with every change would make each change cost
  kilobytes per bookmark.
- **No undo yet**, so deleting a folder with content or several items asks first. A single page is deleted
  at once.
- Moving works by drag and drop (onto a row, into a folder row, a tree folder or a breadcrumb), by
  Alt+Up/Down on a row, and by the folder list in the edit dialog (the keyboard way to move between folders).

## Consequences

- One code path keeps every view of bookmarks in step: star, bar and manager all draw from the snapshot.
- Each change re-sends and re-draws the whole tree. Fine for thousands of bookmarks; if very large
  collections appear (imports), send changes instead.
- A failed write sends nothing back (the worker logs it). The edit dialog waits 4 s for the new tree, then
  says Drift didn't answer.
