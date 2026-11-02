<#
.SYNOPSIS
  Baseline startup and idle-memory benchmark for Drift (ARCHITECTURE.md §16).
.DESCRIPTION
  Startup: launches Drift N times on -Url and reads the timings Drift logs
  ("window shown", "first view ready", "first page loaded"; ms since process start).
  Idle RAM: launches Drift on about:blank, waits -IdleSeconds, then sums private working set
  over drift.exe and every WebView2 process using Drift's user-data folder.
.EXAMPLE
  pwsh scripts/bench.ps1 -Runs 5
#>
param(
    [int]$Runs = 3,
    [string]$Url = "https://example.com",
    [int]$IdleSeconds = 60,
    [string]$Exe = "$PSScriptRoot\..\target\release\drift.exe"
)

$log = "$env:LOCALAPPDATA\Drift\logs\drift-$(Get-Date -Format yyyy-MM-dd).log"

function Wait-Window($p) {
    for ($i = 0; $i -lt 60 -and $p.MainWindowHandle -eq 0; $i++) { Start-Sleep -Milliseconds 250; $p.Refresh() }
}

function Last-Ms([string]$message) {
    $line = Get-Content $log | Select-String -SimpleMatch $message | Select-Object -Last 1
    if ($line -and $line.Line -match 'ms=(\d+)') { [int]$Matches[1] } else { $null }
}

function Group-PrivateWorkingSetMB([int]$driftPid) {
    $pids = @($driftPid) + @(Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" |
        Where-Object { $_.CommandLine -like '*\Drift\User Data*' } | ForEach-Object { [int]$_.ProcessId })
    $perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process | Where-Object { $pids -contains [int]$_.IDProcess }
    [pscustomobject]@{
        Processes = @($perf).Count
        PrivateWorkingSetMB = [math]::Round((($perf | Measure-Object WorkingSetPrivate -Sum).Sum) / 1MB, 1)
        DriftExeMB = [math]::Round((($perf | Where-Object { [int]$_.IDProcess -eq $driftPid }).WorkingSetPrivate) / 1MB, 1)
    }
}

Get-Process drift -ErrorAction SilentlyContinue | ForEach-Object { $_.CloseMainWindow() | Out-Null; $_.WaitForExit(10000) | Out-Null }

Write-Host "Startup ($Runs runs, $Url)"
$rows = for ($i = 1; $i -le $Runs; $i++) {
    $p = Start-Process $Exe -ArgumentList $Url -PassThru
    Wait-Window $p
    Start-Sleep 6
    $row = [pscustomobject]@{
        Run = $i
        WindowShownMs = Last-Ms 'window shown'
        FirstViewReadyMs = Last-Ms 'first view ready'
        FirstPageLoadedMs = Last-Ms 'first page loaded'
    }
    $p.CloseMainWindow() | Out-Null
    $p.WaitForExit(10000) | Out-Null
    Start-Sleep 2
    $row
}
$rows | Format-Table -AutoSize | Out-String | Write-Host

Write-Host "Idle memory (about:blank, $IdleSeconds s idle)"
$p = Start-Process $Exe -ArgumentList "about:blank" -PassThru
Wait-Window $p
Start-Sleep $IdleSeconds
Group-PrivateWorkingSetMB $p.Id | Format-List | Out-String | Write-Host
$p.CloseMainWindow() | Out-Null
$p.WaitForExit(10000) | Out-Null
