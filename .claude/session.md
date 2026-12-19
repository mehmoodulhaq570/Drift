# Session notes

## Done (0.5)
- History: SQLite on the service worker (ADR 0008), `drift://history` (ADR 0009), 90-day retention.
- Address bar suggestions from history and open tabs (ADR 0010).
- Bookmarks steps 1–3 (2026-12-12, committed on branch `0.5`):
  1. Migration `0003_bookmarks.sql`, `services/bookmarks.rs`, worker jobs; every change answers with a
     `Reply::Bookmarks(snapshot)` (also once at startup, and when a bar site's icon changes).
  2. Star in the address pill + Ctrl+D (`Command::ToggleBookmark`, dispatcher decides add/remove).
  3. Bookmarks bar (`ui/bookmark_bar.rs` layout, `app/bookmarks.rs` clicks and menus), Ctrl+Shift+B,
     `show_bookmark_bar` saved through `Job::SaveSettings` on the worker. Screenshot-checked.
- Bookmarks steps 4–5 (2026-12-13, not committed):
  4. `drift://bookmarks` manager (ADR 0011): tree, list, search, add, edit/move dialog, drag and drop,
     Alt+Up/Down, delete (confirm for folders/several). Ctrl+Shift+O, ⋯ menu, bar right-click menu.
     Page gets the whole tree on load and after every snapshot; icons via `Job::SiteIcons`.
  5. Bookmarks in address bar suggestions (ADR 0010 addendum): worker query, ≤ 3 star rows above history.
  Checked in the real app through the DevTools port (23 page checks + drag and drop), see Testing tip.

- Find/zoom/print (2026-12-13, not committed, ADR 0012): engine find bar and print preview; zoom per
  site in `zoom_levels` (migration 0004), "125%" chip in the pill, ⋯ menu entries. Checked in the real
  app (menu, chip, find bar, print preview, stored level applied after restart). **Not checked:** Ctrl+wheel
  saving (needs real input; relies on `ZoomFactorChanged`, which didn't fire for Drift's own SetZoomFactor).
- Settings page (2026-12-13, not committed, ADR 0013): `drift://settings` (⋯ → Settings). Startup,
  theme (chrome + engine color scheme), search engine (rewrites newtab.html on the worker), bookmarks bar,
  memory settings. Page sends only changed keys; app applies, saves, posts to all settings pages.
  Real-app check: 16 DevTools checks + restart (new tab only, dark) + screenshot.

- Downloads done (2026-12-13, not committed, ADR 0014): toolbar button + native flyout, `drift://downloads`
  (Ctrl+J), SQLite migration 0005, folder setting with Windows folder picker on drift://settings, closed
  tabs' views parked until their downloads end, downloading tabs never sleep, blank download-only popup
  closes. WebView2's CONNECTION_ABORTED (= ERR_ABORTED: download, 204, blocked) is now Cancelled, not an
  error page; the address goes back. Real app: test_downloads.py 17/17, 1 GB pause/resume 8/8 with a
  byte check. Test profile's `download_folder` points at scratchpad `dl`: never the real Downloads.

- Site permissions done (2026-12-13, not committed, ADR 0015): engine holds `PermissionRequested` with a
  deferral; native prompt under the site chip (`ui/site_popup.rs`, one popup window for prompt and site
  info); answers per origin in `site_permissions` (migration 0006) and in the WebView2 profile; lock click
  opens the site info; "Site permissions" on drift://settings. Fixes the blocked second download.
  Real app: scratchpad `test_permissions.py first` 14/14 (after fixing a test-setup path) and `after` 11/11
  (restart). Not checked: camera+mic sharing one prompt (no camera here).

- Download extras done (2026-12-13, not committed, ADR 0016): `ask_where_to_save` setting (engine defers
  `DownloadStarting`, `WindowAction::SaveAs` runs `shell::save_file`, `finish_save_as`); dangerous types
  saved as `Unconfirmed NNNNNN.download` with `keep_as` (migration 0007), Keep/Discard in flyout and page
  (worker renames/deletes), leftovers deleted at startup. Real app: `test_dl_extras.py danger` 10/10,
  `ask` 5/5.

- Privacy done (2026-12-13, not committed, ADR 0017): Privacy section on drift://settings. Clear browsing
  data (history/cookies+site data/cache/downloads list, time range) = `Job::ClearHistory`,
  `Job::ClearDownloads` (reply `DownloadsCleared`) + `Engine::clear_browsing_data` →
  `BrowsingDataCleared` → `SettingsPost::Cleared`. `tracking_prevention` setting → Profile3. Real app:
  `test_privacy.py seed` then `clear` (separate launches) 12/12.

## Next: start here
Plan approved 2026-12-13: permissions ✅ · download extras ✅ · privacy ✅. Merged to main as PR #2
(2026-12-13).
- InPrivate done (2026-12-13, ADR 0018, merged to main as PR #3): `drift.exe --inprivate`
  process, `IN_PRIVATE_PROFILE` controller options, `db::open_private` (in-memory db, file `bookmarks`
  attached), no session/settings writes, `inprivate-pages`, dark chrome + label. Real app:
  `test_inprivate.py` 17/17, then `scan_inprivate.py` after all Drift processes exit.

- Released 0.5.0 (2026-12-18): tag `v0.5.0`, pushed with main.

## 1.0 (order: crash handling → installer → first run → release basics → release checks)
- Step 1 crash handling done (2026-12-18, branch `1.0-crash`, ADR 0019): run marker `crashes\running-<pid>`,
  panic hook (log + backtrace), minidumps (first per run, keep 5; none InPrivate), unhandled-exception
  filter, note in the site popup (Restored / Restore offer), WM_ENDSESSION clean exit, engine restart limit
  (3 in 2 min). Real app: `%TEMP%\claude\crashtest\test_crash.py` 30/30 (dev commands 6 panic, 7 exception).
- Dumps checked in cdb (2026-12-18, WinDbg from winget, `cdb.exe` in its `amd64` folder): debug and
  release dumps (panic + exception) give Drift frames, inline frames and `file.rs @ line` with the
  matching `drift.pdb`. Panic dumps have no exception context (not an SEH exception); the panic is on
  thread 0's stack under `dump_from_helper`. **Release step: keep each release's `drift.pdb`**, a dump
  is unreadable without the exact matching pdb. Script: `crashtest\release_dumps.py`.
- test_crash.py fixes: the note only shows while Drift is the active window (`site_popup_content`), and
  a launched Drift doesn't always get the foreground, so the test sends WM_ACTIVATE first; the fatal
  engine step now polls up to 30 s. 30/30 again.
- DPI change checked on one monitor (2026-12-18): `crashtest\dpi_scale.py` changes the monitor scale
  125 → 150 → 175 → 125% (DisplayConfigSetDeviceInfo, restores the original) while Drift runs. DPI
  follows (120/144/168), window keeps 1152×592 DIP, page area 92 DIP from the top at every scale,
  175% screenshot sharp. **Still not checked: two physical monitors** (drag across, different DPIs).
- Step 1 merged to main as PR #4.
- Step 2 installer done (2026-12-18, branch `1.0-installer`, ADR 0020, not pushed): WiX 5.0.2 local
  dotnet tool; `installer/drift.wxs` per-user MSI (`%LOCALAPPDATA%\Programs\Drift`, Start menu, HKCU
  browser registration, MajorUpgrade, hidden from ARP); `installer/bundle.wxs` (WebView2 `pv` registry
  check → bootstrapper `/silent /install`, not vital; rtfLicense theme with `license.rtf`);
  `scripts/build-installer.ps1 [-Version]` → `target\installer\<v>\` + drift.pdb. Static CRT
  (`.cargo/config.toml`). Single instance per profile (`platform/instance.rs`, mutex + WM_COPYDATA,
  `Command::OpenFromOtherProgram`), `.html` paths → file URLs (`navigation::resolve_argument`).
  Runtime-missing dialog Yes/No opens the download page (Edge if Drift is default). Fixed: startup error
  dialogs closed at once (pending WM_QUIT from destroying the window).
  Real app: `crashtest\install_test.py` install 12/12, run 8/8, upgrade 0.5.0→0.5.1 12/12 + run 8/8,
  uninstall 14/14 (profile kept, Package Cache clean); Settings lists Drift under Default apps (not set
  as default: the user's click). Runtime-missing dialog checked with
  `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER=C:\no-such-webview2` (`runtime_missing.py`); Yes not clicked.
  **Not checked:** bootstrapper on a machine without WebView2 (needs a clean VM), SmartScreen (unsigned).
  The test left a fresh profile in `%LOCALAPPDATA%\Drift` (no real data existed before).
- WiX gotchas: Bal 5.0.2 package's DLL is `WixToolset.BootstrapperApplications.wixext.dll` (passed by
  path); the standard BA needs a license file or URL.
- Next: step 3 first run.

- License (2026-12-19): Apache-2.0 only (`LICENSE`, `NOTICE`, `Cargo.toml`). Setup installs LICENSE.txt,
  NOTICE.txt, THIRD-PARTY-NOTICES.html (cargo-about, `installer/about.toml` accepts Apache-2.0, MIT,
  Unicode-3.0, Zlib; build fails on any other). `cargo-about` needs `--features cli` to install.
  install_test.py install 12/12, run 8/8, uninstall 14/14. Setup's license page text not looked at.

- Step 3 first run done (2026-12-19, branch `1.0-first-run`, ADR 0021): no `settings.toml` → first tab
  `drift://welcome` (theme, search, import, Make default → ms-settings Default apps, "Start browsing" →
  new tab). Bookmark import from Chrome/Edge default profile into "Imported from <browser>" on the bar;
  also on drift://settings. Real app: `%TEMP%\claude\firstrun\test_welcome.py` 13 checks pass (the one
  "FAIL" expected folder name "Chrome"; it is "Imported from Chrome"). Not checked: Make default click
  (opens Windows Settings), import from a real Chrome/Edge profile, settings-page import section by hand.
  Merged to main as PR #6.
- Decision (2026-12-19): accessibility (UI Automation, Narrator, high contrast) moved after 1.0; the
  owner doesn't need screen reader support yet. ARCHITECTURE.md 1.0 lists it as waived.
- Release basics: jump list done (commit 8cad974). Signing step done (2026-12-19): `build-installer.ps1
  -CertificateThumbprint` signs exe, MSI, bundle engine, bundle; checked with a throwaway self-signed cert
  (removed). No real certificate yet. Detached engine shows NotSigned by design (ADR 0020).
- String tables moved after 1.0 (decided 2026-12-19, ARCHITECTURE.md).
- 0.9.0 beta (2026-12-19): version, CHANGELOG, README Install section. Setup built; install_test.py
  install 12/12, run 8/8, uninstall 14/14. Pre-release on GitHub needs the owner's OK (merge, tag, upload
  DriftSetup-0.9.0.exe + drift.pdb).
- Next for 1.0: clean VM installs (Win10 22H2 + Win11, with/without WebView2), 8 h soak with 50 tabs,
  benchmarks vs Chrome/Edge (§16 targets), code-signing certificate, update strategy ADR.

Not now (bookmarks): drag-and-drop on the bar, undo after delete,
sync, keyboard focus on bar items, icons in bar folder menus.

## Open questions
- Ctrl+click / middle-click on a bookmark opens a new tab **in the foreground** (like popups do now).
  Chrome opens it in the background; that needs a "create view while hidden" lifecycle path. Worth doing?

## Decisions
- Snapshot to the UI thread instead of per-query replies: bookmarks change rarely and the bar and star need
  them on every paint. Measured with 5 000 (release): snapshot 10 ms on the worker, page JSON 0.7 ms on
  the UI thread (was 38 ms with `serde_json::Value`; written directly now). Bar chips measured: first 300.
- Star adds to the bookmarks bar root; removing removes every bookmark of that URL.
- Bar shown by default. Right-click delete only for pages, not folders (no undo yet).

## Testing tip
- Test profile `settings.toml`: TOML single-quoted strings don't unescape, so write paths with single
  backslashes there (`'C:\x\pdl'` broke every download with a file error).
- Site popup clicks: post WM_LBUTTONUP to the `DriftSitePopup` window at client DIPs × DPI scale.
- Shortcuts can't be sent through DevTools (WebView2 accelerators don't see them): `test_inprivate.py`
  uses SendInput only after checking Drift's window is in front.
- Save dialog: the name box is the visible `Edit` with control id 1001. WM_SETTEXT is ignored; select all
  (EM_SETSEL) and send WM_CHAR per character, then BM_CLICK the `Button` with id 1.
- Real-app checks use a separate profile: set `LOCALAPPDATA` to a scratch folder before starting
  `drift.exe`, and capture with PrintWindow (make the capturing process DPI-aware). Don't inject keys:
  they go to whatever window is in front.
- Internal pages can be driven without keys: set `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333`
  and use the DevTools protocol (Python `websocket-client`) to click and read the page.
- Chrome menus can be driven without keys: post a click to Drift's window at ⋯, then post VK_DOWN/VK_RETURN
  `WM_KEYDOWN` to the `#32768` menu window (posted mouse clicks on menu items are ignored).
  WebView2's find bar and print preview are separate windows: composite them into the capture.
- Start downloads in tests with a DevTools `Input.dispatchMouseEvent` click (a user gesture); script
  clicks get blocked after the first. Run `cargo build` before real-app tests (`cargo test` doesn't
  rebuild drift.exe).
- The address-bar dropdown can't be tested from the background: Windows won't give a background
  window keyboard focus, and the dropdown only opens while the field has focus. Check it by hand.
