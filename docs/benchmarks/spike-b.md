# Spike B — Memory cost of tabs per lifecycle state

- Date: 2026-11-02 · Windows 11 Pro (build 26200), 125 % scale, WebView2 Evergreen runtime
- Code: `examples/spike_b_memory.rs` · Run: `cargo run --release --example spike_b_memory -- 30 [skip-low]`
- Method: one shared environment, 10 sites (1 active visible tab + 9 hidden background tabs), 30 s settle per phase.
  Memory = sum over **all** WebView2 processes from `GetProcessInfos` (browser, GPU, utility, renderers).
  Raw CSVs: `docs/benchmarks/raw/` (git-ignored).
- Site set: Wikipedia (Rust), GitHub (windows-rs), YouTube, BBC News, Stack Overflow, r/rust, Amazon, MDN JS,
  The Verge (timed out at 45 s in all runs — still counted, partially loaded), Figma.

## Results — whole process group

| Phase | Run 1 private WS | Run 2 private WS | Run 3 (skip Low) private WS | Commit (run 1 / 2 / 3) | Processes |
|---|---|---|---|---|---|
| 0 Baseline, 1 blank tab | 73 MB | 74 MB | 74 MB | 114 / 115 / 115 MB | 5 |
| 1 Loaded: 1 active + 9 background | 1765 MB | 1766 MB | 1794 MB | 2197 / 2187 / 2205 MB | 42–44 (37–39 renderers) |
| 2 Background at `MemoryUsageTargetLevel::Low` | 722 MB | 769 MB | — | 2162 / 2147 / — MB | same |
| 3 Background suspended (`TrySuspend`, 9/9 ok) | 425 MB | 405 MB | 442 MB | 2092 / 2067 / 2101 MB | same |
| 4 Background discarded (controller closed) | 358 MB | 277 MB | 274 MB | 420 / 338 / 333 MB | 6 |

### Per background tab (private WS above the discarded state, ÷ 9)

| State | Run 1 | Run 2 | Run 3 | Typical |
|---|---|---|---|---|
| Background (hidden, running) | 156 MB | 165 MB | 169 MB | **~165 MB** |
| Background + Low target | 40 MB | 55 MB | — | **~50 MB** |
| Suspended | 7 MB | 14 MB | 19 MB | **~15 MB** |
| Discarded | 0 | 0 | 0 | **0** (only the tab record) |

### Restore cost

| Action | Run 1 | Run 2 | Run 3 |
|---|---|---|---|
| Resume a sleeping tab (`Resume` + show; API time only) | 2 ms | 5 ms | 2 ms |
| Recreate a discarded tab (to `NavigationCompleted`) | 2.4 s | 2.0 s | 2.7 s |

## Findings

1. **Hidden ≠ cheap.** A hidden background tab still costs ~165 MB of RAM; 10 real tabs ≈ 1.8 GB in the group.
2. **`MemoryUsageTargetLevel::Low` cuts ~70 %** of a background tab's RAM while its scripts keep running.
3. **`TrySuspend` cuts ~90 %** (~15 MB left per tab) and resumes in milliseconds. Low before Suspend adds little over Suspend alone (run 3).
4. **Low and Suspend trim RAM, not commit.** Commit charge stays ~2.1 GB: memory is paged out, not released.
   Under *commit* pressure (small page file, many tabs) only **discard** helps — it released ~1.8 GB of commit.
5. **Discard is expensive to undo:** 2–2.7 s reload, and page state (scroll, forms, media position) is lost.
6. **Site isolation dominates process count:** 10 tabs → ~38 renderers (cross-site iframes). Process count is not a useful budget unit; memory is.
7. Resume time above is the API call only; perceived "first paint after resume" (pages faulting back in) must be measured in MVP 0.3.

## Limitations

- Single machine, 3 runs; phases are cumulative in one session, so time-based trimming is a possible confound (the control run mitigates it).
- Background tabs were idle pages. Tabs playing media or running heavy JS cost more — and are never suspended anyway.

## Decision

See ADR 0004 — tiered policy: Low target → Suspend → Discard, with discard reserved for real pressure (including commit).
