# ADR 0003 — Threading model

- Status: Accepted
- Date: 2026-11-02

## Context
WebView2 objects must be created and used on an STA thread that pumps Win32 messages; completion handlers and
events are delivered through that thread's message loop.

## Decision
- The main thread is the **UI thread**: COM STA, Win32 message loop, chrome rendering, all WebView2 objects,
  and the single owner of `BrowserState`.
- WebView2 async operations are **event-driven** (completion handler → continue work), never blocking waits.
- Disk/database work runs on a **service worker thread**; memory sampling on a **monitor thread**. Both reply
  via `PostMessageW(WM_APP + n)` plus a queue drained by the UI thread.
- No Tokio on the UI thread. A service may run its own runtime on its own thread if it needs async I/O.
- UI-thread state is accessed with re-entrancy in mind: WebView2 calls can synchronously dispatch window
  messages, so handlers must not hold a mutable borrow across engine calls (Spike A uses `try_borrow_mut`
  and falls back to `DefWindowProcW`).

## Consequences
- No locks around browser state; cross-thread communication is message passing only.
- Any blocking call on the UI thread is a bug.
