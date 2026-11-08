<#
.SYNOPSIS
  Drift vs. Chrome vs. Edge: startup time, first paint, memory, idle CPU and disk size, over several rounds.
.DESCRIPTION
  Everything the browsers write goes under -Root (default D:\DevTools\browser-bench), never C::
    - Chrome and Edge get fresh profiles there (--user-data-dir); TEMP/TMP point there too.
    - Drift is started with LOCALAPPDATA pointing there, so its data folder is <Root>\...\Drift and the
      user's real Drift session, settings and WebView2 data are never touched.
  Only the process tree each run launches is measured; the user's own browser windows are left alone.

  Startup:  -StartupRuns launches per browser with an empty page. The first launch (fresh profile) is
            reported separately; the others give the median "warm" time. Time = launch until the main
            window exists and answers a message (SendMessageTimeout WM_NULL).
  Paint:    -StartupRuns launches per browser with a small local page (served by this script on
            127.0.0.1). Time = launch until the page reports its first contentful paint back to the
            server (PerformanceObserver 'paint' -> fetch). Same page, same server, same clock for all.
  Memory:   per round, each browser loads the 10-site set, in a rotated order. Every browser brings each
            tab to the front for -TabLoad s (Drift through its developer commands, Chrome and Edge
            through their DevTools port), then shows the first tab again:
              A  all tabs loaded + -Settle s. Drift's tab policy is paused (developer commands), so A
                 compares the engines like for like, with every tab running.
              B  -Idle s later, untouched, each browser with its default behaviour (Drift's policy resumed).
              C  -LongIdle s later (counted from A, like B): long enough for Drift's Balanced mode to put
                 background tabs to sleep (10 min at Normal pressure). Only in the first -LongIdleRounds
                 rounds, to keep the whole run near 75 min (startup ~5, A/B ~48, C ~24 min).
            RAM = private working set, Commit = private bytes, summed over the process group.
  Idle CPU: CPU time used by the process group over the last -CpuWindow s before B and before C,
            as % of one core.
  Monitor:  Drift runs with DRIFT_LOG=drift=debug in the memory rounds; its "memory sample" lines give the
            pressure levels seen and the cost of each reading (sample_us).
  Disk:     install folder size of the current version of each browser.
.EXAMPLE
  pwsh scripts/bench-full.ps1
  pwsh scripts/bench-full.ps1 -LongIdleRounds 3                                  # phase C in every round (~2 h)
  pwsh scripts/bench-full.ps1 -SkipStartup -Rounds 1 -TabLoad 2 -Settle 5 -Idle 30 -LongIdle 50 -CpuWindow 10   # quick check (~5 min)
#>
param(
    [int]$Rounds = 3,
    [int]$Settle = 30,
    [int]$Idle = 180,
    [int]$LongIdle = 660,
    [int]$LongIdleRounds = 1,
    [int]$CpuWindow = 60,
    [int]$TabLoad = 8,
    [int]$StartupRuns = 5,
    [switch]$SkipStartup,
    [string]$Root = 'D:\DevTools\browser-bench',
    [string]$Out = "$PSScriptRoot\..\docs\benchmarks\raw",
    [string]$Drift = "$PSScriptRoot\..\target\release\drift.exe",
    [string]$Chrome = "$env:ProgramFiles\Google\Chrome\Application\chrome.exe",
    [string]$Edge = "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"
)

$ErrorActionPreference = 'Stop'
if ($LongIdle -le $Idle) { throw '-LongIdle must be longer than -Idle' }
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

# Tiny HTTP server for the first-paint test. The page reports its first contentful paint by
# requesting /painted?t=<token>; the server stamps the arrival with the same Stopwatch clock the
# script uses for the launch, so the result is launch -> painted, measured outside the browser.
Add-Type @"
using System; using System.Diagnostics; using System.Net; using System.Net.Sockets;
using System.Collections.Generic; using System.Text; using System.Threading;
public static class PaintServer {
  static TcpListener listener;
  static readonly Dictionary<string, long> painted = new Dictionary<string, long>();
  const string Page = "<!doctype html><html><head><meta charset=utf-8><title>Drift bench</title>"
    + "<style>body{font:16px system-ui;margin:40px;color:#222}</style></head><body>"
    + "<h1>First paint</h1><p>A small local page for the startup benchmark.</p>"
    + "<script>var t=new URLSearchParams(location.search).get('t');"
    + "new PerformanceObserver(function(l){l.getEntries().forEach(function(e){"
    + "if(e.name==='first-contentful-paint'){fetch('/painted?t='+t+'&fcp='+Math.round(e.startTime)).catch(function(){});}"
    + "});}).observe({type:'paint',buffered:true});</script></body></html>";
  public static int Start() {
    listener = new TcpListener(IPAddress.Loopback, 0);
    listener.Start();
    var th = new Thread(Loop); th.IsBackground = true; th.Start();
    return ((IPEndPoint)listener.LocalEndpoint).Port;
  }
  public static void Stop() { try { listener.Stop(); } catch { } }
  /// Stopwatch timestamp at which the page with this token reported its paint, or 0.
  public static long PaintedAt(string token) { lock (painted) { long v; return painted.TryGetValue(token, out v) ? v : 0; } }
  static void Loop() {
    while (true) {
      TcpClient c;
      try { c = listener.AcceptTcpClient(); } catch { return; }
      ThreadPool.QueueUserWorkItem(_ => Handle(c));
    }
  }
  static string Token(string path) {
    int i = path.IndexOf("t="); if (i < 0) return "";
    int end = path.IndexOf('&', i); return end < 0 ? path.Substring(i + 2) : path.Substring(i + 2, end - i - 2);
  }
  static void Handle(TcpClient c) {
    using (c) {
      try {
        var s = c.GetStream(); s.ReadTimeout = 5000;
        var buf = new byte[16384]; int n = s.Read(buf, 0, buf.Length);
        long now = Stopwatch.GetTimestamp();
        var parts = Encoding.ASCII.GetString(buf, 0, n).Split(' ');
        string path = parts.Length > 1 ? parts[1] : "/";
        string status = "200 OK", body = "";
        if (path.StartsWith("/painted")) {
          lock (painted) { var t = Token(path); if (!painted.ContainsKey(t)) painted[t] = now; }
          status = "204 No Content";
        } else if (path.StartsWith("/page")) { body = Page; }
        else { status = "404 Not Found"; }
        var b = Encoding.UTF8.GetBytes(body);
        var head = Encoding.ASCII.GetBytes("HTTP/1.1 " + status + "\r\nContent-Type: text/html; charset=utf-8\r\n"
          + "Cache-Control: no-store\r\nContent-Length: " + b.Length + "\r\nConnection: close\r\n\r\n");
        s.Write(head, 0, head.Length); if (b.Length > 0) s.Write(b, 0, b.Length);
      } catch { }
    }
  }
}
"@

if (-not (Test-Path $Drift)) { throw "Drift release build not found: $Drift (run cargo build --release)" }
if (Get-Process drift -ErrorAction SilentlyContinue) { throw "Close Drift before benchmarking." }
$browsers = @(
    @{ Name = 'Drift'; Exe = $Drift },
    @{ Name = 'Chrome'; Exe = $Chrome; Port = 9333 },
    @{ Name = 'Edge'; Exe = $Edge; Port = 9334 }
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

# CPU used by the group over the next $seconds, as % of one core.
function Measure-Cpu($b, $p, [string]$dataRoot, [int]$seconds) {
    $pids = Get-Group $b $p $dataRoot
    $t0 = Get-CpuTimes $pids
    Start-Sleep -Seconds $seconds
    $t1 = Get-CpuTimes $pids
    $used = 0.0
    foreach ($id in $t1.Keys) { if ($t0.ContainsKey($id)) { $used += $t1[$id] - $t0[$id] } }
    [math]::Round(100 * $used / ($seconds * 1000), 2)
}

function Load-Percent {
    $os = Get-CimInstance Win32_OperatingSystem
    [math]::Round(100 - 100 * $os.FreePhysicalMemory / $os.TotalVisibleMemorySize, 0)
}

function Start-Browser($b, [string]$dataRoot, [string[]]$urls, [switch]$DevCommands, [string]$LogFile, [string]$OpenUrl) {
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
        if ($LogFile) { $env:DRIFT_LOG = 'drift=debug' }
        try {
            $a = @{ FilePath = $b.Exe; PassThru = $true }
            if ($OpenUrl) { $a.ArgumentList = @($OpenUrl) }
            if ($LogFile) { $a.RedirectStandardError = $LogFile }
            Start-Process @a
        }
        finally {
            $env:LOCALAPPDATA = $savedEnv.LOCALAPPDATA
            Remove-Item Env:DRIFT_DEV_COMMANDS, Env:DRIFT_LOG -ErrorAction SilentlyContinue
        }
    }
    else {
        $pages = if ($OpenUrl) { @($OpenUrl) } elseif ($urls.Count -gt 0) { $urls } else { @('about:blank') }
        $launch = @("--user-data-dir=`"$dataRoot`"", '--no-first-run', '--no-default-browser-check', '--new-window')
        if ($DevCommands) { $launch += "--remote-debugging-port=$($b.Port)" }
        Start-Process $b.Exe -ArgumentList ($launch + $pages) -PassThru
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

# Close but keep the profile (startup runs: only the first launch creates it).
function Close-Browser($b, $p, [string]$dataRoot) {
    $group = Get-Group $b $p $dataRoot
    try { $p.CloseMainWindow() | Out-Null } catch {}
    $deadline = (Get-Date).AddSeconds(15)
    while ((Get-Date) -lt $deadline -and (Get-Process -Id $group -ErrorAction SilentlyContinue)) { Start-Sleep -Milliseconds 250 }
    foreach ($id in $group) { Stop-Process -Id $id -Force -ErrorAction SilentlyContinue }
    Start-Sleep -Seconds 3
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

function Invoke-Cdp([int]$port, [string]$path) {
    Invoke-RestMethod -Uri "http://127.0.0.1:$port$path" -TimeoutSec 5 -NoProxy
}

# Bring every tab to the front for $TabLoad s, the way Drift's tabs are loaded, and end on the
# first site. Chrome and Edge already start loading all tabs at launch; this gives each one the same
# foreground time Drift's get. Returns the number of tabs shown.
function Show-Tabs($b) {
    if ($b.Name -eq 'Drift') {
        $hwnd = [BenchWin]::FindWindow('DriftMainWindow', [NullString]::Value)
        Start-Sleep -Seconds $TabLoad
        for ($i = 1; $i -lt $sites.Count; $i++) {
            [BenchWin]::PostMessage($hwnd, 0x8000 + 10, [IntPtr]3, [IntPtr]$i) | Out-Null
            Start-Sleep -Seconds $TabLoad
        }
        [BenchWin]::PostMessage($hwnd, 0x8000 + 10, [IntPtr]3, [IntPtr]0) | Out-Null
        return $sites.Count
    }
    # The tabs show up as page targets a moment after the window; wait for all of them (30 s at most).
    $pages = @(); $why = 'no page targets'
    for ($i = 0; $i -lt 60 -and $pages.Count -lt $sites.Count; $i++) {
        # Invoke-RestMethod passes the JSON array down the pipeline as one object; unwrap it first.
        try { $all = Invoke-Cdp $b.Port '/json/list'; $pages = @(@($all) | Where-Object { $_.type -eq 'page' }) }
        catch { $why = $_.Exception.Message }
        if ($pages.Count -lt $sites.Count) { Start-Sleep -Milliseconds 500 }
    }
    if (-not $pages) { throw "$($b.Name): DevTools port $($b.Port) did not answer ($why)" }
    $first = $pages | Where-Object url -like '*wikipedia*' | Select-Object -First 1
    if (-not $first) { $first = $pages[0] }
    Invoke-Cdp $b.Port "/json/activate/$($first.id)" | Out-Null
    Start-Sleep -Seconds $TabLoad
    foreach ($pg in $pages | Where-Object id -ne $first.id) {
        try { Invoke-Cdp $b.Port "/json/activate/$($pg.id)" | Out-Null } catch {}
        Start-Sleep -Seconds $TabLoad
    }
    Invoke-Cdp $b.Port "/json/activate/$($first.id)" | Out-Null
    $pages.Count
}

# Drift's own readings from its debug log: pressure levels seen and the monitor's cost per reading.
function Read-DriftLog([string]$log) {
    $s = foreach ($l in Get-Content $log -ErrorAction SilentlyContinue) {
        $l = $l -replace '\x1b\[[0-9;]*m', ''
        if ($l -match 'memory sample pressure=(\w+) .*sample_us=(\d+)') {
            [pscustomobject]@{ Pressure = $Matches[1]; Us = [int]$Matches[2] }
        }
    }
    if (-not $s) { return $null }
    $c = $s | Measure-Object Us -Average -Maximum
    [ordered]@{
        Readings = @($s).Count; AvgUs = [math]::Round($c.Average); MaxUs = $c.Maximum
        Pressure = (($s | Select-Object -ExpandProperty Pressure -Unique) -join '/')
    }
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
    Write-Host ("{0:HH:mm:ss} {1,-6} r{2} {3,-8} {4,-30} {5}" -f (Get-Date), $browser, $round, $test, $phase,
        (($values.GetEnumerator() | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join '  '))
}

$stamp = Get-Date -Format 'yyyy-MM-dd-HHmm'
$port = [PaintServer]::Start()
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

    # ---- startup: window responds ----------------------------------------------------------------
    foreach ($b in $browsers | Where-Object { -not $SkipStartup }) {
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
            Close-Browser $b $p $dataRoot
        }
        Remove-Item -LiteralPath $dataRoot -Recurse -Force -ErrorAction SilentlyContinue
    }

    # ---- startup: first page painted --------------------------------------------------------------
    foreach ($b in $browsers | Where-Object { -not $SkipStartup }) {
        $dataRoot = Join-Path $Root "paint-$($b.Name.ToLower())"
        for ($i = 1; $i -le $StartupRuns; $i++) {
            # Drift would also restore the previous run's tab; start each launch with one tab, like the others.
            Remove-Item -LiteralPath (Join-Path $dataRoot 'Drift\session.toml') -Force -ErrorAction SilentlyContinue
            $token = "$($b.Name)-$i-$([guid]::NewGuid().ToString('N').Substring(0, 8))"
            $url = "http://127.0.0.1:$port/page?t=$token"
            $since = (Get-Date).AddMilliseconds(-50)
            $t0 = [Diagnostics.Stopwatch]::GetTimestamp()
            $p = Start-Browser $b $dataRoot @() -OpenUrl $url
            $deadline = [Diagnostics.Stopwatch]::StartNew()
            while ([PaintServer]::PaintedAt($token) -eq 0 -and $deadline.ElapsedMilliseconds -lt 30000) { Start-Sleep -Milliseconds 5 }
            $at = [PaintServer]::PaintedAt($token)
            $ms = if ($at -gt 0) { [math]::Round(($at - $t0) * 1000.0 / [Diagnostics.Stopwatch]::Frequency) } else { $null }
            $phase = if ($i -eq 1) { 'first launch (new profile)' } else { "warm launch $i" }
            Record $b.Name 0 'paint' $phase @{ Ms = $ms }
            Start-Sleep -Seconds 2
            $p = Wait-Window $b $p $since
            Close-Browser $b $p $dataRoot
        }
        Remove-Item -LiteralPath $dataRoot -Recurse -Force -ErrorAction SilentlyContinue
    }

    # ---- memory and idle CPU, rotated order per round ------------------------------------------------
    for ($round = 1; $round -le $Rounds; $round++) {
        $shift = ($round - 1) % $browsers.Count
        $order = @($browsers[$shift..($browsers.Count - 1)]) + @(if ($shift -gt 0) { $browsers[0..($shift - 1)] })
        foreach ($b in $order) {
            $dataRoot = Join-Path $Root "mem-$($b.Name.ToLower())-r$round"
            $log = if ($b.Name -eq 'Drift') { Join-Path $Out "compare-full-$stamp-drift-r$round.log" } else { $null }
            $since = (Get-Date).AddMilliseconds(-50)
            $p = Start-Browser $b $dataRoot $sites -DevCommands -LogFile $log
            try {
                $p = Wait-Window $b $p $since 60000   # measure the process tree of the real browser process
                $shown = Show-Tabs $b
                Start-Sleep -Seconds $Settle
                $tA = Get-Date

                $m = Measure-Pids (Get-Group $b $p $dataRoot)
                Record $b.Name $round 'memory' 'A: all tabs running' @{ Processes = $m.Processes; RamMB = $m.RamMB; CommitMB = $m.CommitMB; TabsShown = $shown }
                if ($b.Name -eq 'Drift') {
                    $hwnd = [BenchWin]::FindWindow('DriftMainWindow', [NullString]::Value)
                    [BenchWin]::PostMessage($hwnd, 0x8000 + 10, [IntPtr]5, [IntPtr]0) | Out-Null
                }

                $idlePhases = @(@{ Name = 'B'; At = $Idle })
                if ($round -le $LongIdleRounds) { $idlePhases += @{ Name = 'C'; At = $LongIdle } }
                foreach ($ph in $idlePhases) {
                    $wait = $ph.At - $CpuWindow - ((Get-Date) - $tA).TotalSeconds
                    if ($wait -gt 0) { Start-Sleep -Seconds $wait }
                    $cpu = Measure-Cpu $b $p $dataRoot $CpuWindow
                    $m = Measure-Pids (Get-Group $b $p $dataRoot)
                    Record $b.Name $round 'memory' "$($ph.Name): after $($ph.At) s idle (default)" @{ Processes = $m.Processes; RamMB = $m.RamMB; CommitMB = $m.CommitMB }
                    Record $b.Name $round 'cpu' "$($ph.Name): idle, last $CpuWindow s" @{ CpuPctOneCore = $cpu }
                }
            }
            finally { Stop-Browser $b $p $dataRoot }
            if ($log) {
                $d = Read-DriftLog $log
                if ($d) { Record 'Drift' $round 'monitor' 'memory samples' $d }
            }
        }
    }
}
finally {
    [PaintServer]::Stop()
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
function Median($xs) { $s = @($xs | Where-Object { $null -ne $_ } | Sort-Object); if ($s.Count -eq 0) { return $null }; $s[[int][math]::Floor(($s.Count - 1) / 2)] }
""
"Startup, window responds, warm median (ms):"
$rows | Where-Object { $_.Test -eq 'startup' -and $_.Phase -like 'warm*' } | Group-Object Browser |
    ForEach-Object { "  {0,-6} {1}" -f $_.Name, (Median ($_.Group.Ms)) }
"Startup, first page painted, warm median (ms):"
$rows | Where-Object { $_.Test -eq 'paint' -and $_.Phase -like 'warm*' } | Group-Object Browser |
    ForEach-Object { "  {0,-6} {1}" -f $_.Name, (Median ($_.Group.Ms)) }
"Memory, median over rounds (MB RAM / commit):"
$rows | Where-Object Test -eq 'memory' | Group-Object Browser, Phase |
    ForEach-Object { "  {0,-40} {1,6} / {2,6}" -f $_.Name, (Median ($_.Group.RamMB)), (Median ($_.Group.CommitMB)) }
"Idle CPU, median (% of one core):"
$rows | Where-Object Test -eq 'cpu' | Group-Object Browser, Phase |
    ForEach-Object { "  {0,-30} {1}" -f $_.Name, (Median ($_.Group.CpuPctOneCore)) }
"Drift monitor, per round (readings, avg/max us per reading, pressure seen):"
$rows | Where-Object Test -eq 'monitor' |
    ForEach-Object { "  r{0}  {1}  {2} / {3}  {4}" -f $_.Round, $_.Readings, $_.AvgUs, $_.MaxUs, $_.Pressure }
