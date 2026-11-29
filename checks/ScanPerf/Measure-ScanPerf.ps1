#requires -Version 7
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$OldRunner,
    [Parameter(Mandatory)][string]$NewRunner,
    [Parameter(Mandatory)][string]$Target,
    [Parameter(Mandatory)][string]$Dataset,
    [Parameter(Mandatory)][string]$Report,
    [ValidateRange(1,30)][int]$Rounds = 6,
    [switch]$LiveVolume,
    [ValidateRange(5,600)][int]$TimeoutSeconds = 180,
    [ValidateRange(1,16)][int]$MaxProcessGiB = 4
)

$ErrorActionPreference = 'Stop'
$oldExe = (Get-Item -LiteralPath $OldRunner).FullName
$newExe = (Get-Item -LiteralPath $NewRunner).FullName
$absolute = (Get-Item -LiteralPath $Target).FullName
$reportFile = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Report)
if (Test-Path -LiteralPath $reportFile) { throw 'Choose an unused report filename.' }
$mode = if ($LiveVolume) { 'volume' } else { 'scan' }

function Invoke-Runner([string]$Exe, [string]$Operation) {
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $Exe
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.ArgumentList.Add($Operation)
    $info.ArgumentList.Add($absolute)
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $p = [Diagnostics.Process]::Start($info)
    try {
        $errorStream = $p.StandardError.ReadToEndAsync()
        $line = $p.StandardOutput.ReadLineAsync()
        while (-not $line.Wait(100)) {
            $p.Refresh()
            if ($clock.Elapsed.TotalSeconds -gt $TimeoutSeconds -or $p.WorkingSet64 -gt $MaxProcessGiB*1GB) {
                throw 'Readiness exceeded the time or memory budget.'
            }
        }
        $readyMs = $clock.Elapsed.TotalMilliseconds
        $first = $line.GetAwaiter().GetResult()
        $tail = $p.StandardOutput.ReadToEndAsync()
        while (-not $p.WaitForExit(100)) {
            $p.Refresh()
            if ($clock.Elapsed.TotalSeconds -gt $TimeoutSeconds -or $p.WorkingSet64 -gt $MaxProcessGiB*1GB) {
                throw 'Validation exceeded the time or memory budget.'
            }
        }
        $null = $errorStream.GetAwaiter().GetResult()
        $second = $tail.GetAwaiter().GetResult()
        if ($p.ExitCode -ne 0 -or -not $first) { throw "Runner failed: $Operation (exit $($p.ExitCode))." }
        if ($Operation -eq 'oracle') { return ($first | ConvertFrom-Json) }
        if (-not $second) { throw 'Missing aggregate verification output.' }
        [pscustomobject]@{ processReadyMs=[math]::Round($readyMs,3); metrics=($first | ConvertFrom-Json); check=($second | ConvertFrom-Json) }
    } finally {
        if (-not $p.HasExited) { $p.Kill($true); $p.WaitForExit() }
        $p.Dispose()
    }
}

$reference = if (-not $LiveVolume) { Invoke-Runner $oldExe 'oracle' }
$observations = @()
for ($round=0; $round -le $Rounds; $round++) {
    $order = if ($round -eq 0 -or $round%2 -eq 1) { 'old','new' } else { 'new','old' }
    foreach ($version in $order) {
        $runner = if ($version -eq 'old') { $oldExe } else { $newExe }
        $run = Invoke-Runner $runner $mode
        if (-not $LiveVolume -and $reference.Digest -ne $run.check.summary.Digest) {
            throw "Directory tree diverged from independent oracle: $Dataset $version."
        }
        $observations += [pscustomobject]@{ version=$version;round=$round;warmup=($round -eq 0);
            processReadyMs=$run.processReadyMs;metrics=$run.metrics;check=$run.check }
        Write-Host ('{0} round={1} {2}: scan {3:N2} ms, process-ready {4:N2} ms' -f $Dataset,$round,$version,$run.metrics.scanMs,$run.processReadyMs)
    }
}
$result = [ordered]@{ dataset=$Dataset; liveVolume=[bool]$LiveVolume;roundsPerVersion=$Rounds;oracle=$reference;observations=$observations }
$stream = [IO.File]::Open($reportFile,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write)
try { $stream.Write([Text.Encoding]::UTF8.GetBytes(($result | ConvertTo-Json -Depth 7))) } finally { $stream.Dispose() }

