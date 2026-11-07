# ADR 0005 — Resource modes (Performance / Balanced / Memory Saver)

- Status: Accepted
- Date: 2026-11-02
- Builds on: ADR 0004 (tiered tab memory policy), Spike B measurements

## Context

Users differ: some want every background tab running, others want the smallest footprint. ADR 0004 defined
the tiers (ReduceMemory → Suspend → Discard) and pressure levels; this ADR adds a user preference that
selects how quickly Drift moves through those tiers. The default must suit everyday browsing.

## Decision

Three modes, **Balanced is the default**, stored in `%LOCALAPPDATA%\Drift\settings.toml`
(`[resource_preferences] mode = "balanced"`).

The policy (`src/performance/policy.rs`) is pure: it maps *(preferences, pressure, tab facts)* to the strongest
allowed action. The engine never decides; the app executes decisions through the `Engine` trait.

### Timings (initial values, tuned in MVP 0.4)

Unchanged so far in 0.4: there are no new measurements to tune them with yet. They are revisited after the
0.4 stress test (Normal → Optimize → Protect and back, ARCHITECTURE.md §18), not before.

| | Performance | **Balanced** | Memory Saver |
|---|---|---|---|
| ReduceMemory (Low target) after | 10 min | **30 s** | 10 s |
| Suspend after — Normal pressure | never | **10 min** (5 min on ≤ 8 GB) | 2 min |
| Suspend after — Elevated / High | 5 min | **1 min** | 30 s |
| Discard under High — tab idle at least | 30 min | **1 min** | 30 s |
| Max discards per 5 s tick | 1 | **1** | 2 |

### Protections (apply in every mode)

- **Never touched:** the active tab, loading tabs, tabs capturing camera/mic/screen.
- **Protected by preference (on by default):** pinned tabs, audible tabs.
- **Never-sleep sites** (`never_sleep_sites`, empty by default, MVP 0.4): tabs whose page is on a listed site are
  never suspended or discarded, at any pressure; the free low memory target still applies. An entry covers the
  site and its subdomains (`youtube.com` matches `www.youtube.com`, not `notyoutube.com`), case-insensitively;
  full URLs and `*.` prefixes are accepted. Matched on the tab's current URL each tick.
- **Capped at Suspend (never discarded):** tabs with unsaved input, tabs without restore data.
- `automatic_tab_suspension = false` caps every tab at ReduceMemory (the free, invisible tier).

### Pressure (objective, independent of mode)

`src/performance/pressure.rs` — samples every 5 s (every 1 s above Normal, since MVP 0.4); a level changes only after 2 agreeing samples;
exit thresholds sit below entry thresholds (hysteresis); Windows' low-memory notification escalates immediately.

| Level | Enter | Exit |
|---|---|---|
| Elevated | memory load ≥ 70 %, or Drift's process group (RAM) ≥ its soft budget of 25 % of physical memory | load < 65 % and group < 95 % of budget |
| High | load ≥ 85 %, or commit ≥ 90 % of limit, or Windows low-memory signal | load < 80 % and commit < 85 % |

### Differences from the original proposal (and why)

- **Extra first tier (ReduceMemory).** Spike B measured ~70 % less RAM per background tab with no undo cost.
- **Discards are budgeted per tick, least-recently-used first.** Discarding loses page state; pressure is
  re-measured before closing more tabs.
- **Commit charge is monitored.** Suspension frees RAM but not commit (Spike B); only discard relieves commit pressure.
- **Unsaved input caps at Suspend instead of blocking all action.** Suspension keeps page state intact.
- **Thresholds 70/85 %** (ADR 0004) rather than 80/90 %; both are provisional until MVP 0.4 benchmarks.
- **Binding stays `webview2-com`** (ADR 0002): `windows-webview` has no `TrySuspend`.

## Status of implementation

| Stage | State |
|---|---|
| 1 Preference model + settings persistence | Done (`models/resource.rs`, `storage/settings.rs`) |
| 2 Policy engine | Done, unit-tested (`performance/policy.rs`) |
| 3 Memory monitor | Done (`performance/memory_monitor.rs`, `pressure.rs`), sampling live every 5 s |
| 4 Tab activity tracking | Done (MVP 0.3): active, last active, loading, audible, pinned from the tab records; capture and unsaved input not detected yet |
| 5–6 Suspension / discard execution | Done (MVP 0.3): decisions executed through the lifecycle state machine (`tabs/lifecycle.rs`); measured in `docs/benchmarks/0.3.md` |
| 7 Settings UI | `drift://settings` (MVP 0.5); until then, edit `settings.toml` |
| 8 Benchmarking | MVP 0.4 |

## Consequences

- Mode changes need no restart once the settings UI exists (the manager will take new preferences); today the file is read at startup.
- All policy behaviour is covered by unit tests without Windows or WebView2.
