# ADR 0004 — Tiered tab memory policy

- Status: Accepted
- Date: 2026-11-02
- Evidence: `docs/benchmarks/spike-b.md`

## Context

Spike B measured, per idle background tab: ~165 MB running hidden, ~50 MB with `MemoryUsageTargetLevel::Low`,
~15 MB suspended (resume in milliseconds), 0 MB discarded (2–2.7 s reload, page state lost).
Low and Suspend reduce RAM but not commit charge; only discard releases commit.

## Decision

Background tabs move through tiers; each step is cheaper to undo than the next.

| Tier | Action | When (Normal pressure) | Undo cost |
|---|---|---|---|
| T1 | Hide + `MemoryUsageTargetLevel::Low` | ~30 s after the user leaves the tab | none |
| T2 | `TrySuspend` (Sleeping) | after `sleep_after` (default 10 min; 5 min on ≤ 8 GB RAM) | milliseconds |
| T3 | Close controller (Discarded) | **only** under Protect pressure, least-recently-used first | reload, state lost |

Pressure levels shorten timers rather than inventing new actions:

- **Optimize** (physical memory load ≥ 70 %, or the Drift group over its soft budget): T2 after 1 min.
- **Protect** (physical load ≥ 85 %, Windows low-memory notification, **or commit charge ≥ 90 % of the commit limit**):
  T3 on eligible LRU tabs until back under the threshold.

Eligibility rules from ARCHITECTURE §8.3 apply to T2 and T3 (never the active tab, audible or capturing tabs,
pinned tabs by default, or recently active tabs).

## Consequences

- The memory monitor must read **commit charge vs. commit limit** (`GetPerformanceInfo`), not only physical memory load.
- Discard should be rare; when it happens, the tab UI must make clear the page will reload.
- MVP 0.3 must measure perceived restore time for sleeping tabs (first paint after resume), not only API time.
