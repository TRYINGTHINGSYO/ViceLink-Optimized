# Collect aggregate resource samples only. Choose the local client or server PID.
param([Parameter(Mandatory)][int]$ProcessId,
      [ValidateRange(5,600)][int]$Seconds = 60,
      [ValidateSet("host","guest")][string]$Role = "guest",
      [ValidateSet("stock","candidate")][string]$Build = "candidate")
$ErrorActionPreference = 'Stop'
$p = Get-Process -Id $ProcessId
$start = $p.StartTime
$cpu = $p.TotalProcessorTime.TotalSeconds
$timer = [Diagnostics.Stopwatch]::StartNew()
$peak = 0
$samples = 0
for($i=0; $i -lt $Seconds; $i++) {
    Start-Sleep -Seconds 1
    $p.Refresh()
    if ($p.HasExited -or $p.StartTime -ne $start) { throw "Process exited. Sample incomplete." }
    $peak = [math]::Max([long]$peak,[long]$p.WorkingSet64)
    $samples++
}
$used = $p.TotalProcessorTime.TotalSeconds - $cpu
[ordered]@{
    schema = 1
    role = $Role
    build = $Build
    samples = $samples
    elapsedSeconds = [math]::Round($timer.Elapsed.TotalSeconds,2)
    cpuPercentOneCore = [math]::Round(100*$used/$timer.Elapsed.TotalSeconds,2)
    peakSampledWorkingSetMiB = [math]::Round($peak/1MB,2)
} | ConvertTo-Json
