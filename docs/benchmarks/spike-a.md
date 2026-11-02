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
| Clean shutdown, zero orphaned `msedgewebview2.exe` | Pass (2/2 runs, `scripts/check-orphans.ps1`) |
| Snap Layouts flyout on maximize hover | Wired (`HTMAXBUTTON`); **needs manual confirmation** |
| Alt+Space / right-click title bar system menu | Implemented; **needs manual confirmation** |
| Per-monitor DPI change | Implemented (`WM_DPICHANGED`); **needs manual test on 2 monitors** |
| Dark mode switch at runtime | Implemented (`WM_SETTINGCHANGE`); **needs manual test** |

## Lessons for MVP 0.1/0.2
- Keep the window style without `WS_SYSMENU` and own the system menu.
- WebView2 calls can re-enter the window procedure; never hold a `RefCell` borrow across them.
- Create brushes/text formats once per theme change instead of per paint (spike recreates brushes each paint).
- `PrintWindow` does not render Mica; use real screen captures for visual review.
