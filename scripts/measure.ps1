<#
.SYNOPSIS
  Measure RAM and CPU of glint, or of a browser playing the same stream.

.EXAMPLE
  # glint: starts the release build in an off-screen, never-activated window, plays <channel>, measures.
  ./scripts/measure.ps1 -Channel somechannel

.EXAMPLE
  # Browser: open https://www.twitch.tv/somechannel in a fresh window with no other tabs,
  # let it play at the same quality, then sum every process of that browser.
  ./scripts/measure.ps1 -Process chrome

.NOTES
  CPU is reported as "% of one core" (100 = one core fully busy) and as % of the whole machine.
  Memory: working set (what Task Manager shows) and private bytes, summed over all processes.
#>
param(
    [string]$Channel,
    [string]$Process,
    [int]$Warmup = 30,
    [int]$Window = 60,
    [string]$Exe = "$PSScriptRoot\..\target\release\glint.exe"
)

$ErrorActionPreference = "Stop"
$cores = [Environment]::ProcessorCount

function Get-Procs {
    if ($Process) { Get-Process -Name $Process -ErrorAction SilentlyContinue }
    else { Get-Process -Name glint -ErrorAction SilentlyContinue }
}

$child = $null
if (-not $Process) {
    if (-not $Channel) { throw "Pass -Channel (glint) or -Process (browser)." }
    $secs = $Warmup + $Window + 10
    $child = Start-Process -FilePath $Exe -ArgumentList @("--gl-test", $Channel, "--seconds", "$secs") -PassThru
    Write-Host "glint started (pid $($child.Id)), warming up $Warmup s..."
} else {
    Write-Host "measuring '$Process' processes, warming up $Warmup s..."
}
Start-Sleep -Seconds $Warmup

$p0 = Get-Procs
if (-not $p0) { throw "no matching process" }
$cpu0 = ($p0 | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum
$t0 = Get-Date
$peakWs = 0
$samples = @()
while (((Get-Date) - $t0).TotalSeconds -lt $Window) {
    Start-Sleep -Seconds 2
    $ps = Get-Procs
    $ws = ($ps | Measure-Object -Property WorkingSet64 -Sum).Sum
    $samples += $ws
    if ($ws -gt $peakWs) { $peakWs = $ws }
}
$p1 = Get-Procs
$cpu1 = ($p1 | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum
$elapsed = ((Get-Date) - $t0).TotalSeconds
$ws1 = ($p1 | Measure-Object -Property WorkingSet64 -Sum).Sum
$priv1 = ($p1 | Measure-Object -Property PrivateMemorySize64 -Sum).Sum
$avgWs = ($samples | Measure-Object -Average).Average

$oneCore = 100.0 * ($cpu1 - $cpu0) / $elapsed
"{0,-28} {1}" -f "processes", ($p1 | Measure-Object).Count
"{0,-28} {1:N0} MB (avg {2:N0}, peak {3:N0})" -f "working set", ($ws1 / 1MB), ($avgWs / 1MB), ($peakWs / 1MB)
"{0,-28} {1:N0} MB" -f "private bytes", ($priv1 / 1MB)
"{0,-28} {1:N1} % of one core ({2:N2} % of {3} logical cores)" -f "CPU (avg over $Window s)", $oneCore, ($oneCore / $cores), $cores

if ($child -and -not $child.HasExited) { Stop-Process -Id $child.Id -ErrorAction SilentlyContinue }
