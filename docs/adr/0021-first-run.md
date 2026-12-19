# ADR 0021 — First run and bookmark import

- Status: Accepted
- Date: 2026-12-19
- Builds on: ADR 0011 (bookmarks), ADR 0013 (settings page), ADR 0018 (InPrivate), ADR 0020 (installer)

## Context

After installing, Drift opened a new-tab page with default settings and empty bookmarks. 1.0 needs a
first start that lets people pick the basics, bring their bookmarks from the browser they used before,
and find out how to make Drift the default browser.

## Decision

- **First start = no `settings.toml`.** Checked before the file is created. An InPrivate window never
  writes settings, so it never counts as a first start.
- **`drift://welcome`** (`assets/pages/welcome.html`) opens as the first tab. If Drift was started
  with a link, the link's tab is in front and the welcome tab sits behind it.
- The welcome page uses the **same messages as `drift://settings`** (theme, search engine), plus:
  - `importSources` → `importSources` reply: each browser with a bookmark count, and whether Drift is
    already the default browser (the default-browser row is then hidden).
  - `importBookmarks { browser }` → `imported { count }` (`null` on failure).
  - `openDefaultApps`: opens `ms-settings:defaultapps?registeredAppUser=Drift`. Windows doesn't let a
    program make itself the default, so the user picks Drift there.
  - `done`: the welcome tab goes to the new-tab page. Ignored from any other page.
- **Import from Chrome and Edge only**, from each browser's `Default` profile `Bookmarks` JSON file
  under `%LOCALAPPDATA%`. The page can only name a browser, never a path.
  - Read and written on the service worker. Limits: 64 MB file, 100 000 pages, 32 folder levels.
  - Only URLs that history would record are kept (no `javascript:`, `file:` and so on).
  - Everything goes into one new folder "Imported from <browser>" at the end of the bookmarks bar: the
    bar's items, then "Other bookmarks" and "Mobile bookmarks" as subfolders if not empty. One
    transaction; nothing is added if there are no pages.
  - Importing twice adds a second folder. No merging or de-duplication.
- `drift://settings` gets an "Import bookmarks" section with the same rows, so import works later too.
- InPrivate windows don't import: the pages hide the rows and the app refuses the request.

## Consequences

- Firefox, other Chrome profiles, passwords, history and settings aren't imported.
- Deleting `settings.toml` shows the welcome page again. That's acceptable.
- If reading a browser's file fails, the page shows "Couldn't import" and offers "Try again".
