# ADR 0019 — Crash handling

- Status: Accepted
- Date: 2026-12-18
- Builds on: ADR 0003 (threading), ADR 0015 (site popup), ADR 0018 (InPrivate windows)

## Context

1.0 needs crash handling (ARCHITECTURE.md §13 and §18): a panic hook, minidumps, a crash marker and a
restore prompt. Before this, Drift already showed an error page when a page's process crashed or hung,
and restarted its engine when the WebView2 browser process died. Tabs were saved on every change, so
with the startup setting "Restore" they came back after a crash, but nothing said what had happened.
With "New tab", the crashed run's tabs were lost.

A Rust panic in a window procedure or a WebView2 callback can't unwind through the system frames, so
the process stops at once. Anything Drift wants to record must happen in the panic hook.

## Decision

- **Run marker.** At startup a normal window writes an empty `crashes\running-<pid>`. It's deleted on a
  clean exit, after a failed start (already reported), and on `WM_ENDSESSION`, when Windows is shutting
  down or signing out and may end Drift without a normal exit. The next start deletes every marker whose
  process is gone. If it deleted any, the last run crashed. A marker whose process still runs and is a
  `drift.exe` belongs to another Drift window and stays.
- **Panic hook.** It logs the message, location, thread and a backtrace, then writes a minidump.
- **Minidumps.** `MiniDumpWriteDump` with `MiniDumpNormal` (thread stacks only, a few hundred KB) is
  written to `crashes\drift-<unix seconds>-<pid>.dmp` by a helper thread while the crashing thread waits.
  An unhandled Windows exception writes one through `SetUnhandledExceptionFilter`. Only the first dump of a
  run is written, because a panic in a window procedure is followed by a second "cannot unwind" panic.
  The newest 5 dumps are kept. Release builds already produce `drift.pdb` (`debug = "line-tables-only"`);
  keep it with each released build to read its dumps.
- **The note after a crash.** It uses the popup under the address pill (ADR 0015). A permission prompt or
  the site info comes first. The choice is a pure function in `browser/crash.rs`:
  - "Restore": the tabs come back as before, and the note says "Your tabs have been restored."
  - "New tab": the window starts with a new tab, and the note asks "Restore the tabs you had open?" with
    Restore, which opens the crashed run's tabs (a lone new tab is replaced).
  - No saved tabs: no note.
- **Engine restart limit.** When the WebView2 browser process dies more than 3 times in 2 minutes, Drift
  stops restarting it, shows the fatal error dialog and exits. The tabs are kept for the next start.
- **InPrivate windows** write no marker and no dumps: a dump holds page addresses and titles, and nothing
  of an InPrivate window's browsing is kept (ADR 0018). Their panics are still logged.
- **Developer commands** 6 (panic) and 7 (Windows exception), with `DRIFT_DEV_COMMANDS=1`, test this.

## Consequences

- A crash is visible in the log, in `crashes\`, and to the user at the next start.
- Dumps stay on the machine. Sending them anywhere (opt-in crash reports) needs a server and a privacy
  decision, and is left for later.
- A hard kill (Task Manager, power loss) counts as a crash. That's intended.
- If a dead run's process id is reused by another `drift.exe` before the next start, that crash goes
  unnoticed. This is rare and costs only the note.
- `panic = "abort"` in the release profile is still open: the hook runs either way, but unwinding lets
  the service worker survive a panicking job.
