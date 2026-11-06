# Does Drift's GPU process grow with hidden tabs, and do Drift's existing tab actions release it?
# Results: docs/benchmarks/compare-2026-11-06.md, "Follow-up". Usage: pwsh scripts/diag-gpu.ps1 [-SkipEdge] [-Drift <exe>]
# Drift: 1 tab vs 10 tabs (each brought to the front once, then tab 0 active), then dev command 4
# (ReduceMemory = MemoryUsageTargetLevel Low on every background tab), then dev command 1 (TrySuspend).
# Edge: 1 site vs 10 sites. All data under D:\DevTools\browser-diag; deleted at the end.
param([switch]$SkipEdge, [int]$Settle = 30, [int]$TabLoad = 8, [int]$EdgeLoad = 45, [string]$Drift = "$PSScriptRoot\..\target\release\drift.exe")
$ErrorActionPreference = 'Stop'
$Root = 'D:\DevTools\browser-diag'
$Edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
$sites = @(
    'https://en.wikipedia.org/wiki/Rust_(programming_language)', 'https://github.com/microsoft/windows-rs',
    'https://www.youtube.com/', 'https://www.bbc.com/news', 'https://stackoverflow.com/questions',
    'https://www.reddit.com/r/rust/', 'https://www.amazon.com/', 'https://developer.mozilla.org/en-US/docs/Web/JavaScript',
    'https://www.theverge.com/', 'https://www.figma.com/')
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class GpuWin {
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
}
"@
if (Get-Process drift -ErrorAction SilentlyContinue) { throw 'Close Drift first.' }
New-Item -ItemType Directory -Force "$Root\tmp" | Out-Null
$env:TEMP = "$Root\tmp"; $env:TMP = "$Root\tmp"
$origLocal = $env:LOCALAPPDATA
$results = @()

function Take-Sample([string]$browser, [string]$case, [string]$pattern) {
    $procs = Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like $pattern -or ($browser -eq 'Drift' -and $_.Name -eq 'drift.exe') }
    $perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process
    $gpu = 0; $total = 0
    foreach ($p in $procs) {
        $mb = (($perf | Where-Object { [int]$_.IDProcess -eq [int]$p.ProcessId } | Select-Object -First 1).WorkingSetPrivate) / 1MB
        $total += $mb
        if ($p.CommandLine -match '--type=gpu-process') { $gpu += $mb }
    }
    $row = [pscustomobject]@{ Browser = $browser; Case = $case; Processes = @($procs).Count; GpuMB = [math]::Round($gpu); TotalMB = [math]::Round($total) }
    $script:results += $row
    Write-Host ("{0,-6} {1,-46} GPU {2,4} MB   total {3,5} MB   ({4} processes)" -f $row.Browser, $row.Case, $row.GpuMB, $row.TotalMB, $row.Processes)
}

function Stop-Pattern([string]$pattern) {
    Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like $pattern } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
}

function Run-Drift([int]$n, [switch]$Actions) {
    $dd = "$Root\drift-$n"; New-Item -ItemType Directory -Force "$dd\Drift" | Out-Null
    $lines = @('active = 0', ''); foreach ($u in $sites[0..($n - 1)]) { $lines += '[[tabs]]'; $lines += "url = `"$u`""; $lines += '' }
    Set-Content "$dd\Drift\session.toml" ($lines -join "`n")
    $env:LOCALAPPDATA = $dd; $env:DRIFT_DEV_COMMANDS = '1'
    $p = Start-Process $Drift -PassThru
    $env:LOCALAPPDATA = $origLocal; Remove-Item Env:DRIFT_DEV_COMMANDS
    try {
        Start-Sleep $TabLoad
        $h = [GpuWin]::FindWindow('DriftMainWindow', [NullString]::Value)
        for ($i = 1; $i -lt $n; $i++) { [GpuWin]::PostMessage($h, 0x8000 + 10, [IntPtr]3, [IntPtr]$i) | Out-Null; Start-Sleep $TabLoad }
        if ($n -gt 1) { [GpuWin]::PostMessage($h, 0x8000 + 10, [IntPtr]3, [IntPtr]0) | Out-Null }
        Start-Sleep $Settle
        Take-Sample 'Drift' "$n tab(s), all running" "*$dd*"
        if ($Actions) {
            [GpuWin]::PostMessage($h, 0x8000 + 10, [IntPtr]4, [IntPtr]0) | Out-Null; Start-Sleep $Settle
            Take-Sample 'Drift' "$n tabs, background at Low memory target" "*$dd*"
            [GpuWin]::PostMessage($h, 0x8000 + 10, [IntPtr]1, [IntPtr]0) | Out-Null; Start-Sleep $Settle
            Take-Sample 'Drift' "$n tabs, background suspended" "*$dd*"
        }
    }
    finally {
        $p.CloseMainWindow() | Out-Null; Start-Sleep 6
        Stop-Pattern "*$dd*"; Get-Process drift -ErrorAction SilentlyContinue | Stop-Process -Force
        Start-Sleep 2
    }
}

function Run-Edge([int]$n) {
    $ed = "$Root\edge-$n"
    $p = Start-Process $Edge -ArgumentList (@("--user-data-dir=`"$ed`"", '--no-first-run', '--no-default-browser-check', '--new-window') + $sites[0..($n - 1)]) -PassThru
    try { Start-Sleep ($(if ($n -gt 1) { $EdgeLoad } else { $TabLoad }) + $Settle); Take-Sample 'Edge' "$n tab(s)" "*$ed*" }
    finally { Stop-Pattern "*$ed*"; Start-Sleep 3 }
}

try {
    Run-Drift 1
    Run-Drift 10 -Actions
    if (-not $SkipEdge) { Run-Edge 1
    Run-Edge 10 }
}
finally {
    $env:LOCALAPPDATA = $origLocal
    Stop-Pattern "*$Root*"
    Get-Process drift -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep 3
    Remove-Item -LiteralPath $Root -Recurse -Force -ErrorAction SilentlyContinue
    Write-Host "`nCleanup done; leftover folder: $(Test-Path $Root)"
}
