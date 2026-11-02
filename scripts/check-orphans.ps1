<#
.SYNOPSIS
  Fails if any WebView2 process belonging to Drift is still running.
.PARAMETER UserDataMatch
  Substring of the user-data-dir that identifies Drift's WebView2 processes.
#>
param([string]$UserDataMatch = '\Drift\')

$procs = Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" |
    Where-Object { $_.CommandLine -like "*$UserDataMatch*" }

if ($procs) {
    Write-Host "FAIL: $($procs.Count) Drift WebView2 process(es) still running:" -ForegroundColor Red
    $procs | ForEach-Object { Write-Host "  PID $($_.ProcessId)" }
    exit 1
}
Write-Host "OK: no Drift WebView2 processes running." -ForegroundColor Green
exit 0
