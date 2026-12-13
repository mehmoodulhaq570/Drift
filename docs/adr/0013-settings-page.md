# ADR 0013 — Settings page

- Status: Accepted
- Date: 2026-12-13
- Builds on: ADR 0005 (resource modes), ADR 0009 (internal page messages)

## Context

MVP 0.5 needs `drift://settings`. Until now `settings.toml` could only be edited by hand while Drift was
closed (except the bookmarks bar, Ctrl+Shift+B). New settings for this step: what opens on startup, the
theme and the search engine.

## Decision

- **A static internal page** (`assets/pages/settings.html`), like history and bookmarks. Messages are
  checked as in ADR 0009: own host in the engine, exact page shown in that tab in the dispatcher.
- **Requests:** `get`, and `change` with only the settings that changed (`theme`, `searchEngine`,
  `neverSleepSites`, ...). Unknown settings, unknown values and wrong types are refused as a whole and
  the page is told so. The never-sleep list is trimmed, de-duplicated (case ignored) and bounded
  (500 entries of up to 2 KB). Naming only changed settings means two settings tabs can't undo each
  other's changes.
- **The app owns `Settings`.** A change is applied at once, saved by the service worker
  (`Job::SaveSettings`), and the full settings are posted to every open settings page. Ctrl+Shift+B goes
  the same way, so an open settings page follows it.
- **What each setting does when changed:**
  - Theme (system, light, dark): the window chrome, and the engine profile's preferred color scheme, so
    pages that support `prefers-color-scheme` (all of Drift's) follow. A restarted engine gets it again.
  - Search engine (Google, Bing, DuckDuckGo): used for addresses typed from then on. The new-tab page has
    the search URL built in, so the worker rewrites `newtab.html`; new-tab pages already open keep the old
    engine until reloaded.
  - Memory mode, automatic sleep, protected tabs and never-sleep sites: the resource manager uses them
    from its next reading.
  - Startup (restore tabs, or a new tab): read at the next start. With "new tab" the saved tabs are not
    opened and are replaced on the first session save.
- Settings are read before the window is shown, because the theme decides the window backdrop.

## Consequences

- `settings.toml` stays hand-editable; a value Drift doesn't know makes the file invalid, and it is kept
  as `settings.toml.bad` and replaced with defaults (as before).
- With "new tab" on startup, tabs from a crash are not restored either.
- Adding a setting means: the field in `Settings`, the `Changes` field, the page control, and a test that
  what the page is sent reads back as a change of nothing (`ui/settings_page.rs`).
