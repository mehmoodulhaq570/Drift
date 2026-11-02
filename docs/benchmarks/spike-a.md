# Spike A — Custom frame + Mica + WebView2

- Date: 2026-11-02 · Machine: Windows 11 Pro (build 26200), 125 % display scale
- Code: `examples/spike_a_frame.rs` · Run: `cargo run --example spike_a_frame [url]`

## Results

| Check | Result |
|---|---|
| Custom title bar drawn with Direct2D over Mica | Pass |
| WebView2 hosted below the title bar, resizes with window | Pass |
| Page title shown in mock tab and taskbar | Pass |
| Hit-testing: caption drag, min/max/close, top/left/bottom-right resize | Pass (probed via `WM_NCHITTEST`) |
| Single set of caption buttons | Pass after removing `WS_SYSMENU` (see ADR 0001) |
| Clean shutdown, zero orphaned `msedgewebview2.exe` | Pass (every run, `scripts/check-orphans.ps1`) |
| Snap Layouts flyout on maximize hover | Pass — flyout appears, button shows hover state |
| Alt+Space / right-click title bar window menu | Pass after fix — `GetSystemMenu` returns null without `WS_SYSMENU`, so we build our own popup menu. Alt+Space reaches us even when WebView2 has focus. Maximize/Restore via menu verified |
| Per-monitor DPI change | Implemented (`WM_DPICHANGED`); renders correctly at 125 %. **Untested**: only one monitor available |
| Dark mode switch at runtime | Pass — chrome and page content switch live in both directions |
| Maximized window title bar not clipped | Pass |

## Lessons for MVP 0.1/0.2
- Keep the window style without `WS_SYSMENU` and own the window menu (`CreatePopupMenu`; `GetSystemMenu` is null).
- WebView2 calls can re-enter the window procedure; never hold a `RefCell` borrow across them.
- Create brushes/text formats once per theme change instead of per paint (spike recreates brushes each paint).
- `PrintWindow` does not render Mica; use real screen captures for visual review.
