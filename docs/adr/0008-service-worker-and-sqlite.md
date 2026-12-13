# ADR 0008 — Service worker thread and SQLite

- Status: Accepted
- Date: 2026-12-12
- Builds on: ADR 0003 (threading model)

## Context

MVP 0.5 adds history, bookmarks, downloads and permissions, all stored in SQLite (`drift.db`,
ARCHITECTURE.md §12). SQLite calls do disk I/O, and the UI thread must never block (target: no service work
over 16 ms on it). History is the first user: a visit is written on every page load, and from step 3 the
address bar will query it on every keystroke (< 50 ms p95 with 10 000 entries).

## Decision

- **One service worker thread (`drift-services`) owns the only connection.** The UI thread sends typed jobs
  (`services::worker::Job`) over a channel and never waits. The database is opened on that thread, so
  startup doesn't wait for it either. Jobs run in order; one that panics is logged and the next one runs.
  Jobs over 50 ms are logged. On exit the queued jobs run before the thread stops.
- **Write-only for now.** Replies (queries for the history page and suggestions) arrive with their first
  user in step 2: a reply queue plus `PostMessage(WM_APP_SERVICE_REPLY)`, the same pattern as engine events.
  If suggestion queries ever wait behind long writes, a second, read-only connection can serve them (WAL
  allows readers alongside the writer).
- **Settings:** WAL journal, `synchronous = NORMAL` (an app crash loses nothing; a power cut can lose the last
  transactions, acceptable for history), foreign keys on, 1 s busy timeout.
- **Migrations:** numbered SQL files in `src/storage/migrations/`, built into the exe. `PRAGMA user_version`
  counts the ones applied (no `schema_version` table); each runs in its own transaction with its version
  bump. Each feature adds its own tables in its own migration, so `0001` holds only history.
- **Failures never stop the browser:**
  - Damaged file (`SQLITE_CORRUPT` / `SQLITE_NOTADB`): renamed to `drift.db.corrupt-<unix ms>` (with its WAL
    files), and a fresh database is created.
  - Written by a newer Drift (`user_version` above what this build knows), locked, or no access: left
    untouched; this run records no history. Only real damage moves a file, so a lock can't lose data.
- **What history records** is decided by the dispatcher (pure, tested on the fake engine):
  - A visit when a top-level page finishes loading, as typed (address bar) or link (anything else,
    including back/forward and redirects, which keep their navigation's id).
  - Not recorded: reloads, restored session tabs, discarded or crashed tabs loading again, Drift's own
    pages, error pages, and anything that isn't `http`, `https` or `file`. User names and passwords in a URL
    are removed; URLs over 8 KB are skipped.
  - In-page address changes (`history.pushState`) are visits, except when only the `#fragment` changes.
  - The title is stored with the visit and updated up to 5 times afterwards, so "Loading…" becomes the
    real title but a page that animates its title doesn't cause a write every second.
- Logs never contain URLs or titles from history jobs, only the job's name.

## Consequences

- New dependency `rusqlite` with bundled SQLite: no DLL to ship; the release `drift.exe` grows from 1.9 to 3.6 MB.
- InPrivate windows (step 7) must not send history jobs; the decision point is `Dispatcher::page_loaded`.
- No retention limit in step 1. Decided for step 2: visits older than 90 days are deleted, like Chrome.
- Redirect hops aren't stored, only where the navigation ended.
