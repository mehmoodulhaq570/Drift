<#
.SYNOPSIS
  Drift vs. Chrome vs. Edge: startup time, memory, idle CPU and disk size, over several rounds.
.DESCRIPTION
  Everything the browsers write goes under -Root (default D:\DevTools\browser-bench), never C::
    - Chrome and Edge get fresh profiles there (--user-data-dir); TEMP/TMP point there too.
    - Drift is started with LOCALAPPDATA pointing there, so its data folder is <Root>\...\Drift and the
      user's real Drift session, settings and WebView2 data are never touched.
  Only the process tree each run launches is measured; the user's own browser windows are left alone.

  Startup:  -StartupRuns launches per browser with an empty page. The first launch (fresh profile) is
            reported separately; the others give the median "warm" time. Time = launch until the main
            window exists and answers a message (SendMessageTimeout WM_NULL).
  Memory:   per round, each browser loads the 10-site set, in a rotated order:
              A  all tabs loaded + -Settle s. Drift's tab policy is paused (developer commands), so A
                 compares the engines like for like, with every tab running.
              B  -Idle s later, untouched, each browser with its default behaviour (Drift's policy resumed).
            RAM = private working set, Commit = private bytes, summed over the process group.
  Idle CPU: CPU time used by the process group over the last -CpuWindow s of the idle phase,
            as % of one core.
  Disk:     install folder size of the current version of each browser.
.EXAMPLE
  pwsh scripts/bench-full.ps1
  pwsh scripts/bench-full.ps1 -Rounds 1 -Idle 60      # quick check
#>
param(
    [int]$Rounds = 3,
    [int]$Settle = 30,
    [int]$Idle = 180,
    [int]$CpuWindow = 60,
    [int]$ChromeLoad = 45,
    [int]$DriftTabLoad = 8,
    [int]$StartupRuns = 5,
    [string]$Root = 'D:\DevTools\browser-bench',
    [string]$Out = "$PSScriptRoot\..\docs\benchmarks\raw",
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
public static class BenchWin {
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeout(IntPtr h, uint m, IntPtr w, IntPtr l, uint flags, uint timeout, out IntPtr result);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
}
"@

if (-not (Test-Path $Drift)) { throw "Drift release build not found: $Drift (run cargo build --release)" }
if (Get-Process drift -ErrorAction SilentlyContinue) { throw "Close Drift before benchmarking." }
$browsers = @(
    @{ Name = 'Drift'; Exe = $Drift },
    @{ Name = 'Chrome'; Exe = $Chrome },
    @{ Name = 'Edge'; Exe = $Edge }
) | Where-Object { if (Test-Path $_.Exe) { $true } else { Write-Host "$($_.Name) not found; skipped"; $false } }

New-Item -ItemType Directory -Force $Root, $Out | Out-Null
$tmp = Join-Path $Root 'tmp'
New-Item -ItemType Directory -Force $tmp | Out-Null
$savedEnv = @{ TEMP = $env:TEMP; TMP = $env:TMP; LOCALAPPDATA = $env:LOCALAPPDATA }
$env:TEMP = $tmp; $env:TMP = $tmp

# ---- helpers ----------------------------------------------------------------------------------
function Get-Tree([int]$root) {
    $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId
    $set = [System.Collections.Generic.HashSet[int]]::new(); [void]$set.Add($root)
    do {
        $added = 0
        foreach ($p in $all) { if ($set.Contains([int]$p.ParentProcessId) -and $set.Add([int]$p.ProcessId)) { $added++ } }
    } while ($added -gt 0)
    @($set)
}

# drift.exe plus the WebView2 processes using this run's data folder (WebView2 is not Drift's child).
function Get-DriftGroup([int]$driftPid, [string]$dataRoot) {
    @($driftPid) + @(Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" |
        Where-Object { $_.CommandLine -like "*$dataRoot*" } | ForEach-Object { [int]$_.ProcessId })
}

function Get-Group($b, $p, $dataRoot) {
    if ($b.Name -eq 'Drift') { Get-DriftGroup $p.Id $dataRoot } else { Get-Tree $p.Id }
}

function Measure-Pids([int[]]$pids) {
    $perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process | Where-Object { $pids -contains [int]$_.IDProcess }
    [pscustomobject]@{
        Processes = @($perf).Count
        RamMB = [math]::Round((($perf | Measure-Object WorkingSetPrivate -Sum).Sum) / 1MB, 0)
        CommitMB = [math]::Round((($perf | Measure-Object PrivateBytes -Sum).Sum) / 1MB, 0)
    }
}

function Get-CpuTimes([int[]]$pids) {
    $t = @{}
    foreach ($proc in Get-Process -Id $pids -ErrorAction SilentlyContinue) {
        try { $t[$proc.Id] = $proc.TotalProcessorTime.TotalMilliseconds } catch {}
    }
    $t
}

function Load-Percent {
    $os = Get-CimInstance Win32_OperatingSystem
    [math]::Round(100 - 100 * $os.FreePhysicalMemory / $os.TotalVisibleMemorySize, 0)
}

function Start-Browser($b, [string]$dataRoot, [string[]]$urls, [switch]$DevCommands) {
    if ($b.Name -eq 'Drift') {
        # Drift keeps its data in %LOCALAPPDATA%\Drift; point it at this run's folder on D:.
        $driftDir = Join-Path $dataRoot 'Drift'
        New-Item -ItemType Directory -Force $driftDir | Out-Null
        if ($urls.Count -gt 0) {
            $lines = @('active = 0', '')
            foreach ($url in $urls) { $lines += '[[tabs]]'; $lines += "url = `"$url`""; $lines += '' }
            Set-Content (Join-Path $driftDir 'session.toml') ($lines -join "`n")
        }
        $env:LOCALAPPDATA = $dataRoot
        if ($DevCommands) { $env:DRIFT_DEV_COMMANDS = '1' }
        try { Start-Process $b.Exe -PassThru }
        finally { $env:LOCALAPPDATA = $savedEnv.LOCALAPPDATA; Remove-Item Env:DRIFT_DEV_COMMANDS -ErrorAction SilentlyContinue }
    }
    else {
        $pages = if ($urls.Count -gt 0) { $urls } else { @('about:blank') }
        $launch = @("--user-data-dir=`"$dataRoot`"", '--no-first-run', '--no-default-browser-check', '--new-window') + $pages
        Start-Process $b.Exe -ArgumentList $launch -PassThru
    }
}

function Stop-Browser($b, $p, [string]$dataRoot) {
    $group = Get-Group $b $p $dataRoot
    try { $p.CloseMainWindow() | Out-Null } catch {}
    $deadline = (Get-Date).AddSeconds(15)
    while ((Get-Date) -lt $deadline -and (Get-Process -Id $group -ErrorAction SilentlyContinue)) { Start-Sleep -Milliseconds 250 }
    foreach ($id in $group) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Seconds 2
    Remove-Item -LiteralPath $dataRoot -Recurse -Force -ErrorAction SilentlyContinue
}

# Wait until the browser's main window exists and answers a message; returns the process that owns it.
# Chrome and Edge can hand over to a second browser process and exit (e.g. on a new profile's first
# launch), so the owner is searched among this exe's processes started since the launch. Processes
# that were already running (the user's own browser) started earlier and are never picked.
function Wait-Window($b, $p, [datetime]$since, [int]$timeoutMs = 30000) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $name = [IO.Path]::GetFileNameWithoutExtension($b.Exe)
    while ($sw.ElapsedMilliseconds -lt $timeoutMs) {
        $candidates = if (-not $p.HasExited) { $p.Refresh(); @($p) } else {
            @(Get-Process -Name $name -ErrorAction SilentlyContinue | Where-Object {
                    try { $_.StartTime -ge $since -and $_.MainWindowHandle -ne [IntPtr]::Zero } catch { $false } })
        }
        foreach ($c in $candidates) {
            $h = $c.MainWindowHandle
            if ($h -ne [IntPtr]::Zero -and [BenchWin]::IsWindowVisible($h)) {
                $r = [IntPtr]::Zero
                if ([BenchWin]::SendMessageTimeout($h, 0, [IntPtr]::Zero, [IntPtr]::Zero, 2, 5000, [ref]$r) -ne [IntPtr]::Zero) { return $c }
            }
        }
        Start-Sleep -Milliseconds 5
    }
    throw "$($b.Name): window did not appear within $timeoutMs ms"
}

function Get-DirMB([string]$path) {
    if (-not (Test-Path $path)) { return 0 }
    [math]::Round(((Get-ChildItem -LiteralPath $path -Recurse -File -Force -ErrorAction SilentlyContinue | Measure-Object Length -Sum).Sum) / 1MB, 0)
}

# Size of the newest version folder plus the launcher files next to it.
function Get-InstallMB([string]$appDir) {
    $ver = Get-ChildItem -LiteralPath $appDir -Directory | Where-Object { $_.Name -match '^\d+(\.\d+)+$' } |
        Sort-Object { [version]$_.Name } | Select-Object -Last 1
    $top = (Get-ChildItem -LiteralPath $appDir -File | Measure-Object Length -Sum).Sum / 1MB
    [pscustomobject]@{ Version = $ver.Name; MB = [math]::Round($top + (Get-DirMB $ver.FullName), 0) }
}

$rows = [System.Collections.Generic.List[object]]::new()
function Record($browser, $round, $test, $phase, $values) {
    $row = [ordered]@{ Browser = $browser; Round = $round; Test = $test; Phase = $phase; SystemLoad = Load-Percent }
    foreach ($k in $values.Keys) { $row[$k] = $values[$k] }
    $rows.Add([pscustomobject]$row)
    Write-Host ("{0,-6} r{1} {2,-8} {3,-30} {4}" -f $browser, $round, $test, $phase,
        (($values.GetEnumerator() | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join '  '))
}

$stamp = Get-Date -Format 'yyyy-MM-dd-HHmm'
try {
    # ---- disk size ------------------------------------------------------------------------------
    $driftMB = [math]::Round((Get-Item $Drift).Length / 1MB, 1)
    $wv2 = Get-InstallMB "${env:ProgramFiles(x86)}\Microsoft\EdgeWebView\Application"
    Record 'Drift' 0 'disk' 'drift.exe' @{ MB = $driftMB }
    Record 'Drift' 0 'disk' "WebView2 runtime $($wv2.Version) (shared)" @{ MB = $wv2.MB }
    foreach ($b in $browsers | Where-Object Name -ne 'Drift') {
        $d = Get-InstallMB (Split-Path $b.Exe)
        Record $b.Name 0 'disk' "install $($d.Version)" @{ MB = $d.MB }
    }

    # ---- startup ----------------------------------------------------------------------------------
    foreach ($b in $browsers) {
        $dataRoot = Join-Path $Root "startup-$($b.Name.ToLower())"
        for ($i = 1; $i -le $StartupRuns; $i++) {
            $since = (Get-Date).AddMilliseconds(-50)
            $sw = [Diagnostics.Stopwatch]::StartNew()
            $p = Start-Browser $b $dataRoot @()
            $p = Wait-Window $b $p $since
            $ms = $sw.ElapsedMilliseconds
            $phase = if ($i -eq 1) { 'first launch (new profile)' } else { "warm launch $i" }
            Record $b.Name 0 'startup' $phase @{ Ms = $ms }
            Start-Sleep -Seconds 3
            # keep the profile between launches: only the first one creates it
            $group = Get-Group $b $p $dataRoot
            try { $p.CloseMainWindow() | Out-Null } catch {}
            $deadline = (Get-Date).AddSeconds(15)
            while ((Get-Date) -lt $deadline -and (Get-Process -Id $group -ErrorAction SilentlyContinue)) { Start-Sleep -Milliseconds 250 }
            foreach ($id in $group) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
            Start-Sleep -Seconds 3
        }
        Remove-Item -LiteralPath $dataRoot -Recurse -Force -ErrorAction SilentlyContinue
    }

    # ---- memory and idle CPU, rotated order per round ------------------------------------------------
    for ($round = 1; $round -le $Rounds; $round++) {
        $shift = ($round - 1) % $browsers.Count
        $order = @($browsers[$shift..($browsers.Count - 1)]) + @(if ($shift -gt 0) { $browsers[0..($shift - 1)] })
        foreach ($b in $order) {
            $dataRoot = Join-Path $Root "mem-$($b.Name.ToLower())-r$round"
            $since = (Get-Date).AddMilliseconds(-50)
            $p = Start-Browser $b $dataRoot $sites -DevCommands
            try {
                $p = Wait-Window $b $p $since 60000   # measure the process tree of the real browser process
                if ($b.Name -eq 'Drift') {
                    Start-Sleep -Seconds $DriftTabLoad
                    $hwnd = [BenchWin]::FindWindow('DriftMainWindow', [NullString]::Value)
                    for ($i = 1; $i -lt $sites.Count; $i++) {
                        [BenchWin]::PostMessage($hwnd, 0x8000 + 10, [IntPtr]3, [IntPtr]$i) | Out-Null
                        Start-Sleep -Seconds $DriftTabLoad
                    }
                    [BenchWin]::PostMessage($hwnd, 0x8000 + 10, [IntPtr]3, [IntPtr]0) | Out-Null
                    Start-Sleep -Seconds $Settle
                }
                else { Start-Sleep -Seconds ($ChromeLoad + $Settle) }

                $m = Measure-Pids (Get-Group $b $p $dataRoot)
                Record $b.Name $round 'memory' 'A: all tabs running' @{ Processes = $m.Processes; RamMB = $m.RamMB; CommitMB = $m.CommitMB }

                if ($b.Name -eq 'Drift') { [BenchWin]::PostMessage($hwnd, 0x8000 + 10, [IntPtr]5, [IntPtr]0) | Out-Null }
                Start-Sleep -Seconds ($Idle - $CpuWindow)
                $pids = Get-Group $b $p $dataRoot
                $t0 = Get-CpuTimes $pids
                Start-Sleep -Seconds $CpuWindow
                $t1 = Get-CpuTimes $pids
                $used = 0.0
                foreach ($id in $t1.Keys) { if ($t0.ContainsKey($id)) { $used += $t1[$id] - $t0[$id] } }
                $m = Measure-Pids (Get-Group $b $p $dataRoot)
                Record $b.Name $round 'memory' "B: after $Idle s idle (default)" @{ Processes = $m.Processes; RamMB = $m.RamMB; CommitMB = $m.CommitMB }
                Record $b.Name $round 'cpu' "idle, last $CpuWindow s" @{ CpuPctOneCore = [math]::Round(100 * $used / ($CpuWindow * 1000), 2) }
            }
            finally { Stop-Browser $b $p $dataRoot }
        }
    }
}
finally {
    $env:TEMP = $savedEnv.TEMP; $env:TMP = $savedEnv.TMP; $env:LOCALAPPDATA = $savedEnv.LOCALAPPDATA
    Get-Process drift -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    # Any test browser still alive (e.g. after an error) is identified by its data folder under -Root.
    $rootPattern = "*$Root*"
    Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like $rootPattern } |
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Seconds 2
    $csv = Join-Path $Out "compare-full-$stamp.csv"
    $rows | Export-Csv -NoTypeInformation -Path $csv
    Remove-Item -LiteralPath $Root -Recurse -Force -ErrorAction SilentlyContinue
    Write-Host "`nRaw results: $csv"
}

# ---- summary (medians) ------------------------------------------------------------------------------
function Median($xs) { $s = @($xs | Sort-Object); if ($s.Count -eq 0) { return $null }; $s[[int][math]::Floor(($s.Count - 1) / 2)] }
""
"Startup, warm median (ms):"
$rows | Where-Object { $_.Test -eq 'startup' -and $_.Phase -like 'warm*' } | Group-Object Browser |
    ForEach-Object { "  {0,-6} {1}" -f $_.Name, (Median ($_.Group.Ms)) }
"Memory, median over rounds (MB RAM / commit):"
$rows | Where-Object Test -eq 'memory' | Group-Object Browser, Phase |
    ForEach-Object { "  {0,-40} {1,6} / {2,6}" -f $_.Name, (Median ($_.Group.RamMB)), (Median ($_.Group.CommitMB)) }
"Idle CPU, median (% of one core):"
$rows | Where-Object Test -eq 'cpu' | Group-Object Browser |
    ForEach-Object { "  {0,-6} {1}" -f $_.Name, (Median ($_.Group.CpuPctOneCore)) }
