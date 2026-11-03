<#
.SYNOPSIS
  Memory per tab state in Drift itself (MVP 0.3; method as in Spike B, docs/benchmarks/spike-b.md).
.DESCRIPTION
  Restores a 10-site session, loads every tab, then moves the 9 background tabs through the tiers
  with developer commands (DRIFT_DEV_COMMANDS=1, which also pauses the automatic policy):
  running -> low memory target -> suspended -> discarded. After each step it waits -Settle seconds and
  sums private working set and private bytes (commit) over drift.exe and every WebView2 process
  using Drift's user-data folder. The user's session.toml is backed up and restored.
.EXAMPLE
  pwsh scripts/bench-tabs.ps1 -Settle 30
#>
param(
    [int]$Settle = 30,
    [int]$LoadSeconds = 8,
    [string]$Exe = "$PSScriptRoot\..\target\release\drift.exe"
)

$ErrorActionPreference = 'Stop'
$session = "$env:LOCALAPPDATA\Drift\session.toml"
$backup = "$session.bench-backup"
$sites = @(
    'https://en.wikipedia.org/wiki/Rust_(programming_language)',
    'https://github.com/microsoft/windows-rs',
    'https://www.youtube.com/',
    'https://www.bbc.com/news',
    'https://stackoverflow.com/questions',
    'https://www.reddit.com/r/rust/',
    'https://www.amazon.com/',
    'https://developer.mozilla.org/en-US/docs/Web/JavaScript',
    'https://www.theverge.com/',
    'https://www.figma.com/'
)

Add-Type @"
using System; using System.Runtime.InteropServices;
public static class BenchWin {
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
}
"@
$WM_APP_DEV = 0x8000 + 10

function Dev($hwnd, [int]$op, [int]$arg = 0) { [BenchWin]::PostMessage($hwnd, $WM_APP_DEV, [IntPtr]$op, [IntPtr]$arg) | Out-Null }

function Measure-Group([int]$driftPid) {
    $pids = @($driftPid) + @(Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" |
        Where-Object { $_.CommandLine -like '*\Drift\User Data*' } | ForEach-Object { [int]$_.ProcessId })
    $perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process | Where-Object { $pids -contains [int]$_.IDProcess }
    [pscustomobject]@{
        Processes = @($perf).Count
        PrivateWsMB = [math]::Round((($perf | Measure-Object WorkingSetPrivate -Sum).Sum) / 1MB, 0)
        CommitMB = [math]::Round((($perf | Measure-Object PrivateBytes -Sum).Sum) / 1MB, 0)
    }
}

if (Get-Process drift -ErrorAction SilentlyContinue) { throw "Close Drift before benchmarking." }
if (Test-Path $session) { Move-Item -LiteralPath $session $backup -Force }
try {
    $lines = @("active = 0", "")
    foreach ($url in $sites) { $lines += "[[tabs]]"; $lines += "url = `"$url`""; $lines += "" }
    Set-Content $session ($lines -join "`n")

    [Environment]::SetEnvironmentVariable("DRIFT_DEV_COMMANDS", "1")
    $p = Start-Process $Exe -PassThru
    [Environment]::SetEnvironmentVariable("DRIFT_DEV_COMMANDS", $null)
    Start-Sleep -Seconds $LoadSeconds
    $hwnd = [BenchWin]::FindWindow("DriftMainWindow", [NullString]::Value)
    if ($hwnd -eq [IntPtr]::Zero) { throw "Drift window not found" }

    # Load every tab by activating it, then return to the first.
    for ($i = 1; $i -lt $sites.Count; $i++) { Dev $hwnd 3 $i; Start-Sleep -Seconds $LoadSeconds }
    Dev $hwnd 3 0

    $results = @()
    foreach ($phase in @(
            @{ Name = '1 Loaded: 1 active + 9 background (running)'; Op = 0 },
            @{ Name = '2 Background at low memory target'; Op = 4 },
            @{ Name = '3 Background suspended'; Op = 1 },
            @{ Name = '4 Background discarded'; Op = 2 })) {
        if ($phase.Op -ne 0) { Dev $hwnd $phase.Op }
        Start-Sleep -Seconds $Settle
        $m = Measure-Group $p.Id
        $results += [pscustomobject]@{ Phase = $phase.Name; Processes = $m.Processes; PrivateWsMB = $m.PrivateWsMB; CommitMB = $m.CommitMB }
    }
    $p.CloseMainWindow() | Out-Null
    $p.WaitForExit(15000) | Out-Null

    $results | Format-Table -AutoSize | Out-String
    $base = $results[3].PrivateWsMB
    "Per background tab (private WS above the discarded state, / 9):"
    foreach ($r in $results[0..2]) { "  {0,-45} {1,5:N0} MB" -f $r.Phase, (($r.PrivateWsMB - $base) / 9) }
    "  {0,-45} {1,5:N0} MB" -f $results[3].Phase, 0
}
finally {
    [Environment]::SetEnvironmentVariable("DRIFT_DEV_COMMANDS", $null)
    Get-Process drift -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $session -Force -ErrorAction SilentlyContinue
    if (Test-Path $backup) { Move-Item -LiteralPath $backup $session -Force }
}
