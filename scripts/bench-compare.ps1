<#
.SYNOPSIS
  Memory of Drift vs. Chrome vs. Edge on the same 10-site set (ARCHITECTURE.md §16).
.DESCRIPTION
  Each browser runs with default settings and the Spike B site set, one browser at a time:
    A  all 10 tabs loaded, then -Settle seconds        (everything running)
    B  -Idle seconds later, untouched                  (each browser's own background-tab handling)
  Chrome and Edge use a fresh temporary profile (the user's profiles are never touched) and only the
  process tree they launch is measured. Drift is measured over drift.exe + its WebView2 processes;
  its tabs are loaded with developer commands, then its automatic policy is resumed (dev command 5)
  so phase B shows its default behaviour. The user's Drift session.toml is backed up and restored.
  Memory = private working set (RAM in use) and private bytes (commit), summed over the process group.
.EXAMPLE
  pwsh scripts/bench-compare.ps1
#>
param(
    [int]$Settle = 30,
    [int]$Idle = 180,
    [int]$ChromeLoad = 45,
    [int]$DriftTabLoad = 8,
    [string]$Drift = "$PSScriptRoot\..\target\release\drift.exe",
    [string]$Chrome = "$env:ProgramFiles\Google\Chrome\Application\chrome.exe",
    [string]$Edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
)

$ErrorActionPreference = 'Stop'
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
public static class CmpWin {
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
}
"@

function Get-Tree([int]$root) {
    $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId
    $set = [System.Collections.Generic.HashSet[int]]::new(); [void]$set.Add($root)
    do {
        $added = 0
        foreach ($p in $all) { if ($set.Contains([int]$p.ParentProcessId) -and $set.Add([int]$p.ProcessId)) { $added++ } }
    } while ($added -gt 0)
    @($set)
}

function Get-DriftGroup([int]$driftPid) {
    @($driftPid) + @(Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" |
        Where-Object { $_.CommandLine -like '*\Drift\User Data*' } | ForEach-Object { [int]$_.ProcessId })
}

function Measure-Pids([int[]]$pids) {
    $perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process | Where-Object { $pids -contains [int]$_.IDProcess }
    [pscustomobject]@{
        Processes = @($perf).Count
        RamMB = [math]::Round((($perf | Measure-Object WorkingSetPrivate -Sum).Sum) / 1MB, 0)
        CommitMB = [math]::Round((($perf | Measure-Object PrivateBytes -Sum).Sum) / 1MB, 0)
    }
}

function Load-Percent { $os = Get-CimInstance Win32_OperatingSystem; [math]::Round(100 - 100 * $os.FreePhysicalMemory / $os.TotalVisibleMemorySize, 0) }

$results = @()
function Record($browser, $phase, $m) {
    $script:results += [pscustomobject]@{ Browser = $browser; Phase = $phase; Processes = $m.Processes; RamMB = $m.RamMB; CommitMB = $m.CommitMB; SystemLoad = "$(Load-Percent) %" }
    Write-Host ("{0,-7} {1,-28} {2,4} processes  {3,6} MB RAM  {4,6} MB commit" -f $browser, $phase, $m.Processes, $m.RamMB, $m.CommitMB)
}

# ---- Drift ---------------------------------------------------------------------------------
$session = "$env:LOCALAPPDATA\Drift\session.toml"
$backup = "$session.compare-backup"
if (Get-Process drift -ErrorAction SilentlyContinue) { throw "Close Drift before benchmarking." }
if (Test-Path $session) { Move-Item -LiteralPath $session $backup -Force }
try {
    $lines = @("active = 0", "")
    foreach ($url in $sites) { $lines += "[[tabs]]"; $lines += "url = `"$url`""; $lines += "" }
    Set-Content $session ($lines -join "`n")
    [Environment]::SetEnvironmentVariable("DRIFT_DEV_COMMANDS", "1")
    $p = Start-Process $Drift -PassThru
    [Environment]::SetEnvironmentVariable("DRIFT_DEV_COMMANDS", $null)
    Start-Sleep -Seconds $DriftTabLoad
    $hwnd = [CmpWin]::FindWindow("DriftMainWindow", [NullString]::Value)
    for ($i = 1; $i -lt $sites.Count; $i++) {
        [CmpWin]::PostMessage($hwnd, 0x8000 + 10, [IntPtr]3, [IntPtr]$i) | Out-Null; Start-Sleep -Seconds $DriftTabLoad
    }
    [CmpWin]::PostMessage($hwnd, 0x8000 + 10, [IntPtr]3, [IntPtr]0) | Out-Null
    [CmpWin]::PostMessage($hwnd, 0x8000 + 10, [IntPtr]5, [IntPtr]0) | Out-Null   # default policy from here on
    Start-Sleep -Seconds $Settle
    Record 'Drift' 'A: 10 tabs loaded' (Measure-Pids (Get-DriftGroup $p.Id))
    Start-Sleep -Seconds $Idle
    Record 'Drift' "B: after $Idle s idle" (Measure-Pids (Get-DriftGroup $p.Id))
    $p.CloseMainWindow() | Out-Null; $p.WaitForExit(15000) | Out-Null
}
finally {
    [Environment]::SetEnvironmentVariable("DRIFT_DEV_COMMANDS", $null)
    Get-Process drift -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Remove-Item -LiteralPath $session -Force -ErrorAction SilentlyContinue
    if (Test-Path $backup) { Move-Item -LiteralPath $backup $session -Force }
}

# ---- Chrome and Edge, fresh temporary profiles ----------------------------------------------
foreach ($b in @(@{ Name = 'Chrome'; Exe = $Chrome }, @{ Name = 'Edge'; Exe = $Edge })) {
    if (-not (Test-Path $b.Exe)) { Write-Host "$($b.Name) not found; skipped"; continue }
    $profile = Join-Path $env:TEMP "drift-bench-$($b.Name.ToLower())-$PID"
    $launch = @("--user-data-dir=$profile", '--no-first-run', '--no-default-browser-check', '--new-window') + $sites
    $p = Start-Process $b.Exe -ArgumentList $launch -PassThru
    try {
        Start-Sleep -Seconds ($ChromeLoad + $Settle)
        Record $b.Name 'A: 10 tabs loaded' (Measure-Pids (Get-Tree $p.Id))
        Start-Sleep -Seconds $Idle
        Record $b.Name "B: after $Idle s idle" (Measure-Pids (Get-Tree $p.Id))
    }
    finally {
        $tree = Get-Tree $p.Id
        $p.CloseMainWindow() | Out-Null; Start-Sleep -Seconds 5
        foreach ($id in $tree) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
        Start-Sleep -Seconds 2
        Remove-Item -LiteralPath $profile -Recurse -Force -ErrorAction SilentlyContinue
    }
}

""
$results | Format-Table -AutoSize | Out-String
