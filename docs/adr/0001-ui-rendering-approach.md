# ADR 0001 — Browser chrome rendering approach

- Status: Accepted
- Date: 2026-11-02

## Context
Drift needs a modern Windows 11 look (Mica, tabs in the title bar) without adding a second web runtime
for its own interface. Options: (a) HTML chrome in a second WebView2, (b) a Rust GUI toolkit,
(c) Win32 custom frame + Direct2D/DirectWrite drawing.

## Decision
Use (c): a Win32 top-level window with a custom frame and chrome drawn with Direct2D + DirectWrite.
Text entry (address bar) uses a subclassed native `EDIT` control for IME, selection, clipboard and accessibility.

Verified in Spike A (`examples/spike_a_frame.rs`, see `docs/benchmarks/spike-a.md`):
- `WM_NCCALCSIZE` keeps native left/right/bottom resize borders and the DWM shadow; the top band becomes client area.
- `DwmExtendFrameIntoClientArea(-1)` + `DWMWA_SYSTEMBACKDROP_TYPE = DWMSBT_MAINWINDOW` gives Mica behind our chrome.
- A premultiplied-alpha `ID2D1HwndRenderTarget` draws over Mica correctly.
- **The window must not have `WS_SYSMENU`**, otherwise DWM paints its own caption buttons beneath ours
  (visible as doubled glyphs). `GetSystemMenu` then returns null, so we build the window menu with
  `CreatePopupMenu` and show it on right-click of the title bar and on Alt+Space (`WM_SYSCOMMAND SC_KEYMENU`).
- Returning `HTMAXBUTTON` from `WM_NCHITTEST` (and swallowing `WM_NCLBUTTONDOWN`) is what enables Snap Layouts.

## Consequences
- We own all chrome drawing, hover states and animation; more work than a toolkit, no extra runtime.
- UI Automation for owner-drawn controls must be implemented explicitly (scheduled for 1.0).
- Windows 10 has no Mica: fall back to a solid surface color when the backdrop attribute fails.
