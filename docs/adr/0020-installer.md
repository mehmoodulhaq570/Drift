# ADR 0020 — Installer

- Status: Accepted
- Date: 2026-12-18
- Builds on: ADR 0018 (InPrivate windows: `drift.exe --inprivate`), ADR 0019 (crash dumps need the pdb)

## Context

Drift runs only from `cargo run` today. 1.0 needs an installer that a normal user can run: no Rust,
maybe no WebView2 Runtime, maybe no Visual C++ runtime. ARCHITECTURE.md §17 asks for a per-user
install, the WebView2 Evergreen bootstrapper, file and URL associations and default-browser
registration, and leaves MSIX vs. WiX MSI to an ADR.

MSIX was rejected:
- It installs only when signed with a certificate the machine trusts. We have no code-signing
  certificate yet, so testers would have to import one first.
- Packaged apps get their AppData writes redirected into the package. `%LOCALAPPDATA%\Drift` (profile,
  `drift.db`, crash dumps) would move, and the shared folder used by `drift.exe --inprivate` would need
  checking again. Uninstalling an MSIX also deletes that redirected data.

## Decision

- **WiX Toolset 5.0.2**, pinned as a local dotnet tool (`dotnet-tools.json`, `dotnet tool restore`).
  WiX 6 and later require accepting the Open Source Maintenance Fee EULA; moving to them is the
  owner's decision, not a build step.
- **Per-user MSI** (`installer/drift.wxs`, `Scope="perUser"`): no admin prompt.
  - `drift.exe` goes to `%LOCALAPPDATA%\Programs\Drift`. It is the only file: pages, icon and the
    WebView2 loader are built in.
  - Start menu shortcut "Drift".
  - Browser registration in HKCU: `Software\Clients\StartMenuInternet\Drift` with `Capabilities`
    (http, https, .htm, .html), `Software\RegisteredApplications`, and the ProgID `DriftHTML`
    (`"drift.exe" "%1"`). Windows then lists Drift under Default apps. Windows 10 and 11 don't let a
    program make itself the default; the user picks Drift there.
  - `MajorUpgrade`: a newer MSI replaces the older one; installing an older one over a newer is refused.
  - The MSI is hidden from Installed apps (`ARPSYSTEMCOMPONENT`); the bundle is the entry users see.
- **Bundle** (`installer/bundle.wxs`, `DriftSetup-<version>.exe`) with the standard WiX UI:
  1. WebView2 Runtime: a registry search for its version (`pv` under EdgeUpdate `Clients\{F3017226-…}`,
     per-machine and per-user). Missing → Microsoft's Evergreen bootstrapper
     (`MicrosoftEdgeWebview2Setup.exe /silent /install`, about 2 MB, downloaded at build time) runs first.
  2. The Drift MSI.
- **Static C runtime** (`.cargo/config.toml`: `+crt-static`). `drift.exe` needed `VCRUNTIME140.dll`,
  which a clean Windows may not have. Linking it in is simpler than chaining the VC++ redistributable.
  The Universal CRT is part of Windows 10 and 11.
- **Build:** `scripts/build-installer.ps1 [-Version x.y.z]` runs `cargo build --release`, downloads the
  bootstrapper if it isn't cached, builds MSI and bundle into `target\installer\<version>\` and copies
  `drift.pdb` there. Keep that pdb with each release: dumps from it can't be read without it (ADR 0019).
- **User data stays on uninstall.** The installer only owns the program folder and its registry keys;
  `%LOCALAPPDATA%\Drift` is never touched, so reinstalling brings back history, bookmarks and the session.
- **Runtime check in Drift stays.** If the runtime is removed later, Drift's start dialog now offers to
  open the download page (Yes/No) instead of showing the link as text. When Drift itself is the default
  browser, the page opens in Edge, so the link doesn't start Drift again.
- **One Drift per profile** (`platform/instance.rs`). As the default browser, every clicked link runs
  `drift.exe <url>`. Two processes on one profile would fight over the WebView2 user-data folder, the
  session and `drift.db`. So the first Drift holds a named mutex (`Local\Drift-<hash of the profile path>`)
  and tags its main window. A later start finds that window, sends it the argument with `WM_COPYDATA`
  and exits; the running Drift opens it in a new active tab and comes to the front. If the running Drift
  doesn't answer within 10 seconds, the new one starts normally. InPrivate windows (ADR 0018) are
  separate processes on purpose and skip this.
- **File paths become `file:///` URLs.** Explorer opens `.html` files as `drift.exe "C:\…\page.html"`;
  `navigation::resolve_argument` turns drive and UNC paths into file URLs instead of a web search.

## Consequences

- Without a code-signing certificate, SmartScreen warns on the downloaded `DriftSetup.exe`
  ("Windows protected your PC" → More info → Run anyway).
- Signing is ready but optional: `build-installer.ps1 -CertificateThumbprint <sha1>` signs `drift.exe`,
  the MSI, the bundle's engine and the bundle (signtool, SHA-256, RFC 3161 timestamp). The engine is
  signed separately (`wix burn detach` → sign → `reattach`) because Burn copies its engine out when it
  runs elevated. Checked with a throwaway self-signed certificate (2026-12-19). A detached engine reads
  as unsigned: detach clears the PE security-directory entry, the signature bytes stay.
- Updates are manual: download and run the newer setup (ARCHITECTURE.md §17: post-1.0 decision).
- A per-user install exists for one Windows account only; each user installs their own copy.
- The installer has no options (folder, shortcuts). Fewer choices, fewer things to test.
- `+crt-static` makes `drift.exe` slightly larger (measured in the 1.0 benchmarks).
