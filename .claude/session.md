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

## Next: start here
Step 4 below (bookmarks manager page). Then step 5. Then the rest of 0.5: downloads, permissions,
privacy/InPrivate, `drift://settings`, find/zoom/print (ARCHITECTURE.md §MVP 0.5).

## Left to do (bookmarks)
4. **`drift://bookmarks` manager** (Ctrl+Shift+O): folder tree, list, search, new folder, rename/edit,
   move, delete. Same message checks as history (ADR 0009). New ADR 0011. Remove the
   `#[allow(dead_code)]` on `BookmarkWrite` then. Add "Bookmark manager" to the ⋯ menu and the bar's
   right-click menu.
5. **Address bar**: bookmarks in suggestions, ranked above history-only matches.

Not now: import from Chrome/Edge (first-run, 1.0), drag-and-drop on the bar, undo after delete, sync,
keyboard focus on bar items, icons in bar folder menus.

## Open questions
- Ctrl+click / middle-click on a bookmark opens a new tab **in the foreground** (like popups do now).
  Chrome opens it in the background; that needs a "create view while hidden" lifecycle path. Worth doing?

## Decisions
- Snapshot to the UI thread instead of per-query replies: bookmarks change rarely and the bar and star need
  them on every paint. Check the cost with 5 000 bookmarks (not measured yet).
- Star adds to the bookmarks bar root; removing removes every bookmark of that URL.
- Bar shown by default. Right-click delete only for pages, not folders (no undo yet).

## Testing tip
- Real-app checks use a separate profile: set `LOCALAPPDATA` to a scratch folder before starting
  `drift.exe`, and capture with PrintWindow. Don't inject keys: they go to whatever window is in front.
