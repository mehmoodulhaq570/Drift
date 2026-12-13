# ADR 0016 — Ask where to save, and dangerous downloads

- Status: Accepted
- Date: 2026-12-13
- Builds on: ADR 0003 (threading), ADR 0013 (settings page), ADR 0014 (downloads)

## Context

ADR 0014 saved every download straight to the download folder. Users need to choose a place for some
files, and a downloaded program shouldn't be one click away from running before the user has seen that it
is one.

## Decision

- **Ask where to save** is a setting (`ask_where_to_save`, off by default, a switch on `drift://settings`).
  When it is on, the engine takes a deferral on `DownloadStarting` and reports `SaveAsRequested` with the
  suggested path. The app shows the Windows Save dialog as a queued window action, after the engine
  callback has returned and with no app state borrowed (a modal loop must not run inside an engine
  callback, ADR 0003). The engine then sets the chosen path and completes the deferral, or cancels the
  download if the dialog was cancelled. WebView2 starts fetching while the dialog is open; a cancelled
  download leaves no file.
- **Dangerous file types** are those that can run code when opened (`.exe`, `.msi`, `.bat`, `.ps1`,
  `.vbs`, `.scr`, `.lnk`, … in `models/download.rs`). The engine saves them as
  `Unconfirmed NNNNNN.download` in the same folder and reports the real path as `keep_as`. A name that
  Windows can't run keeps a double-click from starting the program.
- **Keep or Discard.** A finished dangerous download shows "Can harm your computer" with Keep and Discard in
  the flyout and on `drift://downloads`. It can't be opened before that. Keep renames the file to its real
  name, or `name (1).ext` if that name is taken by then; Discard deletes it. Both run on the service worker
  (file work stays off the UI thread). The row stays in the list until the user decides, even through
  "Clear list".
- **Not decided before Drift closes:** at the next start the temporary file is deleted and the row is shown
  as cancelled, as in other browsers.

## Consequences

- The danger check is by file extension only. SmartScreen in WebView2 still checks files as before.
- Keep and Discard are offered once the download has finished, not while it runs.
- A dangerous download saved through the Save dialog is still saved under a temporary name first.
- Checked in the real app: keep from the page, discard from the flyout, the Save dialog with a typed name,
  and cancelling it.
