<#
.SYNOPSIS
  MVP 0.4 stress test: Drift with the site set x3 while a helper process pushes system memory
  through Elevated and High pressure and then releases it.

.DESCRIPTION
  Acceptance criterion (ARCHITECTURE.md §18, MVP 0.4): Drift moves through Optimize (Elevated)
  -> Protect (High) and back to Normal without crashing or discarding the active tab.

  Phases: load every tab once -> baseline -> hold memory load at -ElevatedTarget -> hold at
  -HighTarget -> release and watch recovery. The helper (this script with -Hog) allocates and
  touches memory in 64 MB blocks until the target load is reached, keeps topping up while Drift
  frees memory, and never grows past -HogCapMB or past 88 % of the commit limit.

  The user's session.toml and settings.toml are backed up and restored. Needs a debug or release
  build of drift.exe and a machine below 65 % memory load at the start (or -Force).

.EXAMPLE
  pwsh scripts/stress.ps1
  pwsh scripts/stress.ps1 -Copies 2 -Exe target\release\drift.exe
#>
param(
    [int]$Copies = 3,
    [int]$LoadSeconds = 5,
    [int]$BaselineSeconds = 60,
    [int]$ElevatedTarget = 78,
    [int]$ElevatedSeconds = 90,
    [int]$HighTarget = 90,
    [int]$HighSeconds = 120,
    [int]$RecoverySeconds = 150,
    [int]$HogCapMB = 8192,
    [string]$Exe = 'target\debug\drift.exe',
    [string]$OutDir = 'docs\benchmarks\raw',
    [switch]$Force,
    # Internal: run as the memory helper.
    [switch]$Hog,
    [int]$Target = 0
)
$ErrorActionPreference = 'Stop'

Add-Type -TypeDefinition @'
using System; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class Mem {
  [StructLayout(LayoutKind.Sequential)]
  public struct Status { public uint Length, Load; public ulong TotalPhys, AvailPhys, TotalPage, AvailPage, TotalVirtual, AvailVirtual, AvailExtended; }
  [DllImport("kernel32.dll")] static extern bool GlobalMemoryStatusEx(ref Status s);
  public static Status Read() { var s = new Status(); s.Length = (uint)Marshal.SizeOf(s); GlobalMemoryStatusEx(ref s); return s; }
  public static uint Load() { return Read().Load; }
  /// Commit charge as a share of the commit limit (TotalPage is the limit).
  public static double CommitShare() { var s = Read(); return 1.0 - (double)s.AvailPage / s.TotalPage; }
  static readonly List<IntPtr> blocks = new List<IntPtr>();
  public static int Megabytes { get { return blocks.Count * 64; } }
  /// Allocates 64 MB and touches every page so it is resident and counts as in use.
  public static void Grow() {
    const int size = 64 << 20;
    IntPtr p = Marshal.AllocHGlobal(size);
    for (int i = 0; i < size; i += 4096) Marshal.WriteByte(p, i, 1);
    blocks.Add(p);
  }
  /// Re-touches held pages that Windows may have trimmed, so the load stays where it was set.
  public static void Touch() {
    foreach (var p in blocks) for (int i = 0; i < (64 << 20); i += 4096) Marshal.WriteByte(p, i, 1);
  }
}
'@

if ($Hog) {
    # Memory helper: hold system memory load at $Target until killed.
    $lastTouch = [DateTime]::Now
    while ($true) {
        if ([Mem]::Load() -lt $Target -and [Mem]::Megabytes -lt $HogCapMB -and [Mem]::CommitShare() -lt 0.88) {
            [Mem]::Grow()
        } else {
            Start-Sleep -Milliseconds 500
            if (([DateTime]::Now - $lastTouch).TotalSeconds -ge 10) { [Mem]::Touch(); $lastTouch = [DateTime]::Now }
        }
    }
}

$repo = Split-Path $PSScriptRoot -Parent
$exePath = Join-Path $repo $Exe
if (-not (Test-Path $exePath)) { throw "drift.exe not found at $exePath (cargo build first)" }
$startLoad = [Mem]::Load()
if ($startLoad -ge 65 -and -not $Force) {
    throw "Memory load is $startLoad %. Below 65 % is needed to see Normal pressure; close other apps or pass -Force."
}

$stamp = Get-Date -Format 'yyyy-MM-dd-HHmm'
$out = Join-Path $repo $OutDir
New-Item -ItemType Directory -Force $out | Out-Null
$log = Join-Path $out "stress-$stamp.log"
$drift = Join-Path $env:LOCALAPPDATA 'Drift'
$backup = Join-Path ([IO.Path]::GetTempPath()) "drift-stress-backup-$stamp"
New-Item -ItemType Directory -Force $backup | Out-Null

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
$urls = @(foreach ($c in 1..$Copies) { $sites }) + 'https://drift.internal/performance.html'
$perfIndex = $urls.Count - 1

function Phase([string]$name) {
    $script:phases += [pscustomobject]@{ Phase = $name; Start = (Get-Date).ToUniversalTime() }
    Write-Host ("{0:HH:mm:ss}  {1}  (load {2} %)" -f (Get-Date), $name, [Mem]::Load())
}
$phases = @()
$hogProc = $null
$p = $null

foreach ($f in 'session.toml', 'settings.toml') {
    if (Test-Path "$drift\$f") { Copy-Item "$drift\$f" "$backup\$f" -Force }
}
try {
    $session = "active = $perfIndex`n"
    foreach ($u in $urls) { $session += "`n[[tabs]]`nurl = `"$u`"`ntitle = `"`"`npinned = false`nmuted = false`n" }
    Set-Content "$drift\session.toml" $session

    $env:DRIFT_DEV_COMMANDS = '1'
    $env:DRIFT_LOG = 'drift=debug'
    $p = Start-Process $exePath -PassThru -RedirectStandardError $log
    $h = [IntPtr]::Zero
    for ($i = 0; $i -lt 50 -and $h -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 200; $p.Refresh(); $h = $p.MainWindowHandle }
    if ($h -eq [IntPtr]::Zero) { throw 'Drift window not found' }
    Add-Type -Namespace Stress -Name Win -MemberDefinition '[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);'
    $dev = 0x8000 + 10
    Start-Sleep -Seconds 3

    Phase "load $($urls.Count - 1) tabs"
    for ($i = 0; $i -lt $perfIndex; $i++) {
        [void][Stress.Win]::PostMessage($h, $dev, [IntPtr]3, [IntPtr]$i); Start-Sleep -Seconds $LoadSeconds
    }
    [void][Stress.Win]::PostMessage($h, $dev, [IntPtr]3, [IntPtr]$perfIndex)
    Start-Sleep -Seconds 1
    [void][Stress.Win]::PostMessage($h, $dev, [IntPtr]5, [IntPtr]0)   # automatic policy on

    Phase 'baseline'
    Start-Sleep -Seconds $BaselineSeconds

    Phase "elevated (hold $ElevatedTarget %)"
    $hogArgs = @('-NoProfile', '-File', $PSCommandPath, '-Hog', '-HogCapMB', $HogCapMB)
    $hogProc = Start-Process pwsh -PassThru -WindowStyle Hidden -ArgumentList ($hogArgs + @('-Target', $ElevatedTarget))
    Start-Sleep -Seconds $ElevatedSeconds

    Phase "high (hold $HighTarget %)"
    Stop-Process -Id $hogProc.Id -Force
    $hogProc = Start-Process pwsh -PassThru -WindowStyle Hidden -ArgumentList ($hogArgs + @('-Target', $HighTarget))
    Start-Sleep -Seconds $HighSeconds

    Phase 'recovery (helper released)'
    Stop-Process -Id $hogProc.Id -Force; $hogProc = $null
    Start-Sleep -Seconds $RecoverySeconds

    Phase 'close'
    taskkill /PID $p.Id | Out-Null
    $p.WaitForExit(20000) | Out-Null
} finally {
    if ($hogProc -and -not $hogProc.HasExited) { Stop-Process -Id $hogProc.Id -Force }
    # Drift saves its session on exit, so it must be gone before the restore.
    if ($p -and -not $p.HasExited) { taskkill /PID $p.Id | Out-Null; $p.WaitForExit(20000) | Out-Null }
    if ($p -and -not $p.HasExited) { Stop-Process -Id $p.Id -Force }
    foreach ($f in 'session.toml', 'settings.toml') {
        if (Test-Path "$backup\$f") { Copy-Item "$backup\$f" "$drift\$f" -Force }
    }
    Write-Host "restored session.toml and settings.toml"
}

# ---- Analysis ------------------------------------------------------------------------------
$lines = Get-Content $log | ForEach-Object { $_ -replace '\x1b\[[0-9;]*m', '' }
function PhaseAt([datetime]$t) {
    $name = ''
    foreach ($ph in $phases) { if ($t -ge $ph.Start) { $name = $ph.Phase } }
    $name
}
$samples = foreach ($l in $lines) {
    if ($l -match '^(\S+Z) .*memory sample pressure=(\w+) load_percent=(\d+) commit_percent=(\d+) group_ram_mb=(\d+) group_commit_mb=(\d+) processes=(\d+).*gpu_mb=(\d+) sample_us=(\d+)') {
        $t = [datetime]::Parse($Matches[1]).ToUniversalTime()
        [pscustomobject]@{
            Time = $Matches[1]; Phase = PhaseAt $t; Pressure = $Matches[2]; LoadPct = [int]$Matches[3]
            CommitPct = [int]$Matches[4]; GroupRamMB = [int]$Matches[5]; GroupCommitMB = [int]$Matches[6]
            Processes = [int]$Matches[7]; GpuMB = [int]$Matches[8]; SampleUs = [int]$Matches[9]
        }
    }
}
$csv = Join-Path $out "stress-$stamp.csv"
$samples | Export-Csv $csv -NoTypeInformation

$pressureChanges = $lines | Where-Object { $_ -match 'memory pressure changed' } | ForEach-Object {
    if ($_ -match '^(\S+Z) .*pressure=(\w+).*load_percent=(\d+) commit_percent=(\d+)') {
        "{0}  {1,-8}  load {2} %, commit {3} %  [{4}]" -f $Matches[1].Substring(11, 8), $Matches[2], $Matches[3], $Matches[4], (PhaseAt ([datetime]::Parse($Matches[1]).ToUniversalTime()))
    }
}
$transitions = $lines | Where-Object { $_ -match 'tab lifecycle .* trigger=(Suspend|Discard|ReduceMemory)' }
$byPhase = $transitions | ForEach-Object {
    $null = $_ -match '^(\S+Z) .*to=(\w+).*trigger=(\w+)'
    [pscustomobject]@{ Phase = PhaseAt ([datetime]::Parse($Matches[1]).ToUniversalTime()); Trigger = $Matches[3] }
} | Group-Object Phase, Trigger | ForEach-Object { "{0,-32} {1}" -f $_.Name, $_.Count }
$activeDiscards = $lines | Where-Object { $_ -match 'tab lifecycle .*from=Active to=Discarded' }
# Case-sensitive: `error=` also appears in ordinary INFO/WARN lines (failed page loads).
$panics = $lines | Where-Object { $_ -cmatch 'panicked| ERROR ' }
$clean = [bool]($lines | Where-Object { $_ -match 'exited cleanly' })
$levels = $samples | Select-Object -ExpandProperty Pressure -Unique
$cost = $samples | Measure-Object SampleUs -Average -Maximum

$summary = @"
Drift stress test $stamp
Start load: $startLoad %   Tabs: $($urls.Count - 1) + drift://performance (active)   Readings: $($samples.Count)

Pressure levels seen: $($levels -join ', ')
Pressure changes:
$(($pressureChanges | ForEach-Object { "  $_" }) -join "`n")

Tab actions by phase:
$(($byPhase | ForEach-Object { "  $_" }) -join "`n")

Commit charge (%) max: $(($samples | Measure-Object CommitPct -Maximum).Maximum)  (the helper stops growing at 88 %)
Group RAM (MB) min/max: $(($samples | Measure-Object GroupRamMB -Minimum -Maximum | ForEach-Object { "$($_.Minimum) / $($_.Maximum)" }))
Sample cost (us) avg/max: $([math]::Round($cost.Average)) / $($cost.Maximum)

Checks:
  Elevated reached:            $([bool]($levels -contains 'Elevated'))
  High reached:                $([bool]($levels -contains 'High'))
  Back to Normal at the end:   $(($samples | Select-Object -Last 1).Pressure -eq 'Normal')
  Active tab never discarded:  $(-not $activeDiscards)
  No panics or errors:         $(-not $panics)
  Exited cleanly:              $clean

Raw: $csv
Log: $log
"@
$summary | Set-Content (Join-Path $out "stress-$stamp.txt")
$summary
