#requires -Version 7
[CmdletBinding()]
param([Parameter(Mandatory, Position=0)][string]$Report)
$ErrorActionPreference = 'Stop'
$data = Get-Content -LiteralPath $Report -Raw | ConvertFrom-Json
if (!$data.complete) { throw 'The benchmark did not complete.' }
function Median ([double[]]$Values) {
    $sorted = @($Values | Sort-Object)
    if ($sorted.Count % 2) { return $sorted[[int][Math]::Floor($sorted.Count / 2)] }
    $mid = [int]($sorted.Count / 2)
    return ($sorted[$mid-1] + $sorted[$mid]) / 2
}
foreach ($group in ($data.observations | Group-Object drive,case,condition)) {
    $csharp = @($group.Group | Where-Object engine -eq CSharp | Sort-Object round)
    $rust = @($group.Group | Where-Object engine -eq Rust | Sort-Object round)
    if ($csharp.Count -ne $data.rounds -or $rust.Count -ne $data.rounds) { throw "Incomplete pairs in $($group.Name)" }
    $deltas = for ($i=0; $i -lt $data.rounds; $i++) {
        if ($csharp[$i].round -ne $i+1 -or $rust[$i].round -ne $i+1) { throw "Round mismatch in $($group.Name)" }
        [double]$rust[$i].metrics.ms - [double]$csharp[$i].metrics.ms
    }
    [pscustomobject]@{
        drive = $rust[0].drive; workload = $rust[0].case; cache = $rust[0].condition; pairs = $rust.Count
        csharpMs = [Math]::Round((Median $csharp.metrics.ms),2)
        rustMs = [Math]::Round((Median $rust.metrics.ms),2)
        pairedRustMinusCsharpMs = [Math]::Round((Median $deltas),2)
        minDeltaMs = [Math]::Round(($deltas | Measure-Object -Minimum).Minimum,2)
        maxDeltaMs = [Math]::Round(($deltas | Measure-Object -Maximum).Maximum,2)
        rustFasterPairs = @($deltas | Where-Object { $_ -lt 0 }).Count
    }
}
