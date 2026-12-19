<#
.SYNOPSIS
  Builds DriftSetup-<version>.exe (ADR 0020): release drift.exe, the per-user MSI and the bundle.
.DESCRIPTION
  Output goes to target\installer\<version>\:
    DriftSetup-<version>.exe  what users run (installs WebView2 when missing, then Drift)
    Drift-<version>.msi       the MSI inside the bundle
    drift.pdb                 symbols for reading crash dumps from this build; keep it per release

  Needs the .NET SDK and cargo-about (cargo install cargo-about --locked). WiX is pinned in dotnet-tools.json; this restores it and its extensions.
  Microsoft's WebView2 bootstrapper is downloaded once to target\installer\cache and its
  signature checked.
.PARAMETER Version
  Installer version. Defaults to the version in Cargo.toml. Set a higher one to test an upgrade
  (drift.exe still reports the Cargo.toml version).
.EXAMPLE
  pwsh scripts/build-installer.ps1
  pwsh scripts/build-installer.ps1 -Version 0.5.1
  pwsh scripts/build-installer.ps1 -CertificateThumbprint 0123ABCD...
.PARAMETER CertificateThumbprint
  Signs drift.exe, the MSI, the bundle's engine and the bundle with this code-signing certificate
  from the current user's or the machine's certificate store (signtool /sha1), with an RFC 3161
  timestamp. Without it the build is unsigned and Windows SmartScreen warns on install.
.PARAMETER TimestampUrl
  Timestamp server for signing. Defaults to DigiCert's.
#>
param(
    [string]$Version,
    [string]$CertificateThumbprint,
    [string]$TimestampUrl = 'http://timestamp.digicert.com'
)
$ErrorActionPreference = 'Stop'
$root = Resolve-Path "$PSScriptRoot\.."
Set-Location $root

$wixVersion = '5.0.2'
$extensions = 'WixToolset.Util.wixext', 'WixToolset.Bal.wixext'
$bootstrapperUrl = 'https://go.microsoft.com/fwlink/p/?LinkId=2124703'

if (-not $Version) {
    $line = Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
    if (-not $line) { throw 'No version found in Cargo.toml' }
    $Version = $line.Matches[0].Groups[1].Value
}
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "Version must be x.y.z, got '$Version'" }

function Invoke-Checked {
    param([string]$What, [scriptblock]$Run)
    & $Run
    if ($LASTEXITCODE -ne 0) { throw "$What failed (exit $LASTEXITCODE)" }
}

# signtool from the newest installed Windows SDK; only needed when signing.
$signtool = $null
if ($CertificateThumbprint) {
    $signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
        Sort-Object FullName | Select-Object -Last 1
    if (-not $signtool) { throw 'signtool.exe not found: install the Windows SDK' }
}
function Invoke-Sign {
    param([string]$File)
    if (-not $signtool) { return }
    Invoke-Checked "sign $(Split-Path $File -Leaf)" {
        & $signtool.FullName sign /sha1 $CertificateThumbprint /fd sha256 /tr $TimestampUrl /td sha256 `
            /d 'Drift' $File
    }
}

Write-Host "Building Drift $Version installer"
if (-not $CertificateThumbprint) { Write-Warning 'No -CertificateThumbprint: the installer is unsigned' }
Invoke-Checked 'dotnet tool restore' { dotnet tool restore }
foreach ($ext in $extensions) {
    Invoke-Checked "wix extension add $ext" { dotnet wix extension add -g "$ext/$wixVersion" }
}

Invoke-Checked 'cargo build --release' { cargo build --release }
$exe = Join-Path $root 'target\release\drift.exe'
$pdb = Join-Path $root 'target\release\drift.pdb'
Invoke-Sign $exe

$cache = Join-Path $root 'target\installer\cache'
New-Item -ItemType Directory -Force $cache | Out-Null
$bootstrapper = Join-Path $cache 'MicrosoftEdgeWebview2Setup.exe'
if (-not (Test-Path $bootstrapper)) {
    Write-Host 'Downloading the WebView2 bootstrapper'
    Invoke-WebRequest -Uri $bootstrapperUrl -OutFile $bootstrapper -UseBasicParsing
}
$sig = Get-AuthenticodeSignature $bootstrapper
if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation') {
    Remove-Item $bootstrapper
    throw "The WebView2 bootstrapper isn't signed by Microsoft ($($sig.Status)); deleted it"
}

$out = Join-Path $root "target\installer\$Version"
New-Item -ItemType Directory -Force $out | Out-Null
$msi = Join-Path $out "Drift-$Version.msi"
$setup = Join-Path $out "DriftSetup-$Version.exe"
$icon = Join-Path $root 'assets\icons\drift.ico'

# Licenses of every crate in drift.exe, from Cargo.lock (installer/about.toml lists accepted ones).
if (-not (Get-Command cargo-about -ErrorAction SilentlyContinue)) {
    throw 'cargo-about is missing: cargo install cargo-about --locked'
}
$notices = Join-Path $out 'THIRD-PARTY-NOTICES.html'
Invoke-Checked 'cargo about generate' {
    cargo about generate -c installer\about.toml installer\about.hbs -o $notices
}
# Passed as DLL paths: the 5.0.2 Bal package names its DLL WixToolset.BootstrapperApplications.wixext.dll,
# so WiX doesn't find it by package name.
$extArgs = foreach ($ext in $extensions) {
    $dll = Get-ChildItem "$env:USERPROFILE\.wix\extensions\$ext\$wixVersion\wixext5\*.wixext.dll" |
        Select-Object -First 1
    if (-not $dll) { throw "WiX extension $ext $wixVersion isn't in the cache" }
    '-ext', $dll.FullName
}

Invoke-Checked 'wix build (MSI)' {
    dotnet wix build installer\drift.wxs -arch x64 -o $msi `
        -d "Version=$Version" -d "ExeFile=$exe" -d "IconFile=$icon" `
        -d "LicenseText=$(Join-Path $root 'LICENSE')" -d "NoticeText=$(Join-Path $root 'NOTICE')" `
        -d "ThirdPartyNotices=$notices"
}
Invoke-Sign $msi
Invoke-Checked 'wix build (bundle)' {
    dotnet wix build installer\bundle.wxs -arch x64 -o $setup @extArgs `
        -d "Version=$Version" -d "MsiFile=$msi" -d "WebView2Setup=$bootstrapper" -d "IconFile=$icon" `
        -d "LicenseFile=$(Join-Path $root 'installer\license.rtf')"
}
if ($signtool) {
    # A bundle is signed twice: its engine (detached, signed, put back), then the whole file.
    $engine = Join-Path $out 'engine.exe'
    Invoke-Checked 'wix burn detach' { dotnet wix burn detach $setup -engine $engine }
    Invoke-Sign $engine
    Invoke-Checked 'wix burn reattach' { dotnet wix burn reattach $setup -engine $engine -o $setup }
    Remove-Item $engine
    Invoke-Sign $setup
}
Copy-Item $pdb $out -Force
# wix leaves .wixpdb files next to its outputs; they aren't needed.
Get-ChildItem $out -Filter *.wixpdb | Remove-Item

Write-Host "Done: $setup"
Get-ChildItem $out | Format-Table Name, Length -AutoSize
