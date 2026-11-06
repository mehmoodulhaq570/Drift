# Diagnostic: with the 10-site set loaded (all tabs running), break down Drift's and Edge's process
# groups by Chromium process type, to find where Drift's extra memory goes.
# Results: docs/benchmarks/compare-2026-11-06.md, "Follow-up". Usage: pwsh scripts/diag-processes.ps1
# All data under D:\DevTools\browser-diag; deleted at the end.
param([int]$Settle = 30, [int]$TabLoad = 8, [int]$EdgeLoad = 45)
$ErrorActionPreference = 'Stop'
$Root = 'D:\DevTools\browser-diag'
$Drift = "$PSScriptRoot\..\target\release\drift.exe"
$Edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
$sites = @(
    'https://en.wikipedia.org/wiki/Rust_(programming_language)', 'https://github.com/microsoft/windows-rs',
    'https://www.youtube.com/', 'https://www.bbc.com/news', 'https://stackoverflow.com/questions',
    'https://www.reddit.com/r/rust/', 'https://www.amazon.com/', 'https://developer.mozilla.org/en-US/docs/Web/JavaScript',
    'https://www.theverge.com/', 'https://www.figma.com/')
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class DiagWin {
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
}
"@
if (Get-Process drift -ErrorAction SilentlyContinue) { throw 'Close Drift first.' }
New-Item -ItemType Directory -Force "$Root\tmp" | Out-Null
$env:TEMP = "$Root\tmp"; $env:TMP = "$Root\tmp"
$origLocal = $env:LOCALAPPDATA

function Snapshot([string]$label, [string]$pattern) {
    $procs = Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like $pattern -or ($label -eq 'Drift' -and $_.Name -eq 'drift.exe') }
    $perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process
    $rows = foreach ($p in $procs) {
        $cl = $p.CommandLine
        $type = if ($p.Name -eq 'drift.exe') { 'drift.exe (UI)' }
            elseif ($cl -match '--type=([a-z-]+)') {
                $t = $Matches[1]
                if ($cl -match '--utility-sub-type=([\w\.]+)') { "$t $($Matches[1])" }
                elseif ($t -eq 'renderer' -and $cl -match '--extension-process') { 'renderer (extension)' }
                elseif ($t -eq 'renderer' -and $cl -match '--top-chrome-webui|--webui') { 'renderer (browser UI / WebUI)' }
                else { $t } }
            else { 'browser (main)' }
        $pf = $perf | Where-Object { [int]$_.IDProcess -eq [int]$p.ProcessId } | Select-Object -First 1
        [pscustomobject]@{ Type = $type; RamMB = [math]::Round($pf.WorkingSetPrivate / 1MB, 1) }
    }
    "`n=== ${label}: $(@($rows).Count) processes, $([math]::Round(($rows | Measure-Object RamMB -Sum).Sum)) MB RAM ==="
    $rows | Group-Object Type | ForEach-Object {
        [pscustomobject]@{ Type = $_.Name; Count = $_.Count; RamMB = [math]::Round(($_.Group | Measure-Object RamMB -Sum).Sum) }
    } | Sort-Object RamMB -Descending | Format-Table -AutoSize | Out-String -Width 200
    "renderer sizes (MB): " + (($rows | Where-Object Type -eq 'renderer' | Sort-Object RamMB -Descending | ForEach-Object RamMB) -join ', ')
}

try {
    # Drift, all tabs loaded, policy paused (dev commands)
    $dd = "$Root\drift"; New-Item -ItemType Directory -Force "$dd\Drift" | Out-Null
    $lines = @('active = 0', ''); foreach ($u in $sites) { $lines += '[[tabs]]'; $lines += "url = `"$u`""; $lines += '' }
    Set-Content "$dd\Drift\session.toml" ($lines -join "`n")
    $env:LOCALAPPDATA = $dd; $env:DRIFT_DEV_COMMANDS = '1'
    $p = Start-Process $Drift -PassThru
    $env:LOCALAPPDATA = $origLocal; Remove-Item Env:DRIFT_DEV_COMMANDS
    Start-Sleep $TabLoad
    $h = [DiagWin]::FindWindow('DriftMainWindow', [NullString]::Value)
    for ($i = 1; $i -lt $sites.Count; $i++) { [DiagWin]::PostMessage($h, 0x8000 + 10, [IntPtr]3, [IntPtr]$i) | Out-Null; Start-Sleep $TabLoad }
    [DiagWin]::PostMessage($h, 0x8000 + 10, [IntPtr]3, [IntPtr]0) | Out-Null
    Start-Sleep $Settle
    Snapshot 'Drift' "*$dd*"
    # full command lines of the non-renderer helper processes, for reference
    "`nDrift helper command lines (switches only):"
    Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like "*$dd*" -and $_.CommandLine -notmatch '--type=renderer' } |
        ForEach-Object { ($_.CommandLine -split ' ' | Where-Object { $_ -match '^--(type|utility-sub-type|enable-features|disable-features|embedded-browser-webview|webview-)' }) -join ' ' }
    $p.CloseMainWindow() | Out-Null; Start-Sleep 8
    Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like "*$dd*" } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    Get-Process drift -ErrorAction SilentlyContinue | Stop-Process -Force

    # Edge, same sites, fresh profile
    $ed = "$Root\edge"
    $p = Start-Process $Edge -ArgumentList (@("--user-data-dir=`"$ed`"", '--no-first-run', '--no-default-browser-check', '--new-window') + $sites) -PassThru
    Start-Sleep ($EdgeLoad + $Settle)
    Snapshot 'Edge' "*$ed*"
    "`nEdge browser-process feature switches:"
    Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like "*$ed*" -and $_.CommandLine -notmatch '--type=' } |
        ForEach-Object { ($_.CommandLine -split ' ' | Where-Object { $_ -match '^--(enable|disable)-features' }) -join ' ' }
}
finally {
    $env:LOCALAPPDATA = $origLocal
    Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like "*$Root*" } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    Get-Process drift -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep 3
    Remove-Item -LiteralPath $Root -Recurse -Force -ErrorAction SilentlyContinue
    "`nCleanup done; leftover folder: $(Test-Path $Root)"
}
