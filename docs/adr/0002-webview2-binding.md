# ADR 0002 — WebView2 Rust binding

- Status: Accepted
- Date: 2026-11-02

## Context
Two candidates: Microsoft's `windows-webview` (safe wrapper, v0.100.0) and `webview2-com` (v0.39.1, COM bindings
for the full WebView2 SDK on top of the `windows` crate).

## Evaluation (Spike C) against the APIs Drift requires (ARCHITECTURE.md §7.3)

| Capability | windows-webview 0.100 | webview2-com 0.39 |
|---|---|---|
| Environment / controller / navigation / events | Yes | Yes |
| `TrySuspend` / `Resume` (sleeping tabs) | **No safe API** | Yes |
| `GetProcessInfos` (process-group memory) | **No safe API** | Yes |
| `MemoryUsageTargetLevel` | Yes | Yes |
| Favicon API | **No safe API** | Yes |
| Downloads, permissions, new-window, process-failed | Yes | Yes |
| Virtual host mapping, clear browsing data | Yes | Yes |

## Decision
Use **`webview2-com`**, wrapped entirely inside `src/engine/` behind the `Engine` trait.
Its `windows` dependency (0.62) pins our `windows` version; upgrade both together.

## Consequences
- More `unsafe` COM calls, confined to `engine/` with `// SAFETY:` comments.
- Re-evaluate `windows-webview` when it exposes suspension and process info; the `Engine` trait keeps a switch cheap.
