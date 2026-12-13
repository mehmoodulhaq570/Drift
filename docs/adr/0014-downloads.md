# ADR 0014 — Downloads

- Status: Accepted
- Date: 2026-12-13
- Builds on: ADR 0004 (discard), ADR 0009 (internal page messages), ADR 0013 (settings page)

## Context

MVP 0.5 needs downloads. WebView2 shows its own download dialog unless the host handles
`DownloadStarting`. That dialog is an HTML popup over the page and can't follow Drift's chrome, so Drift
replaces it.

## Decision

- **The engine handles `DownloadStarting`** (sets `Handled`), lets WebView2 save to its default folder,
  and reports `DownloadStarted`, `DownloadProgress` (at most every 250 ms) and `DownloadChanged`. Pause,
  resume and cancel go through the `Engine` trait by `DownloadId`; operation objects stay in `engine/`.
- **The folder** is the `download_folder` setting, or the Windows Downloads folder
  (`SHGetKnownFolderPath`). It is set on the shared profile. The settings page shows it; "Change…" opens
  the Windows folder picker from Drift, so a page never sends a path.
- **A tab's downloads outlive the tab.** Closing a tab with running downloads parks its web view in the
  engine (hidden, no tab) until they end. The resource policy keeps a downloading tab awake: a hard
  `KeepAlive`, because suspending or discarding it would stop the download.
- **A blank tab that only downloads closes**, as in other browsers (a `target=_blank` link to a file).
- **A navigation that becomes a download leaves the page as it was.** WebView2 ends that navigation with
  `CONNECTION_ABORTED` (Chromium's `ERR_ABORTED`), before reporting the download. Drift treats it as
  cancelled, like Chrome: no error page, and the address goes back to the page that stayed. The same
  covers 204 responses and downloads Chromium blocks. A real "connection aborted" error is shown as a
  stop, not an error page.
- **Storage.** The service worker keeps a `downloads` table (migration 0005). Rows of this run carry the
  engine's id (`key`); rows of earlier runs that were still running are marked failed ("Drift closed") at
  startup. Finished rows are kept 90 days. Removing a row never deletes the file.
- **UI.**
  - A toolbar button, shown once there is a download this run. A ring shows progress (a quarter arc when
    the size is unknown); a dot shows a download finished since the flyout was last open.
  - A native flyout under the button (Direct2D, no activation, like the address bar dropdown) with the
    last 6 downloads: pause, resume, cancel, show in folder; click a finished one to open it. It opens by
    itself when a download starts, only if Drift is the active window and not in full screen.
  - `drift://downloads` (Ctrl+J): the full list by day, search, open, show in folder, remove, clear.
    Messages are checked as in ADR 0009. The page opens files by row id; Drift reads the path from the
    database. Files open with the shell (`ShellExecuteW` on a background thread, so a slow handler can't
    block the UI thread).

## Consequences

- No "ask where to save" and no dangerous-file warnings yet. SmartScreen in WebView2 still checks files.
- Chromium asks before a page starts a second download without a click. Drift shows no such prompt yet,
  so those downloads are blocked until the page reloads. The permissions step will add the prompt.
- Resuming after a restart isn't possible: WebView2 can't resume an operation from an earlier run.
- Measured in the real app: pause and resume of a 1 GB download produced a correct file; cancel removes
  the partial file; a tab closed during a download still finishes it.
