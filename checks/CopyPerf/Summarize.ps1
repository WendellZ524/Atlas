#requires -Version 7
param([Parameter(Mandatory,Position=0)][string]$Report,[switch]$Paired)
$ErrorActionPreference='Stop'
$data=Get-Content -LiteralPath $Report -Raw | ConvertFrom-Json
if (!$data.complete -or !$data.observations.Count) { throw 'The measurements are incomplete.' }
function Median([double[]]$Values) {
    $v=@($Values | Sort-Object)
    $mid=[int][Math]::Floor($v.Count/2)
    if ($v.Count%2) { return $v[$mid] }
    return ($v[$mid-1]+$v[$mid])/2
}
$keys=if ($data.observations[0].layout) { 'drive','layout' } else { 'drive','verify','engine' }
if ($Paired) {
    foreach ($group in $data.observations | Group-Object -Property drive,verify) {
        $native=@($group.Group | Where-Object engine -eq 'Native' | Sort-Object round)
        $sibling=@($group.Group | Where-Object engine -eq 'Sibling' | Sort-Object round)
        if ($native.Count -ne $data.rounds -or $sibling.Count -ne $data.rounds) { throw "Incomplete pairs: $($group.Name)" }
        $wins=0
        $deltaMs=@()
        $improvement=for ($i=0; $i -lt $data.rounds; $i++) {
            if ($native[$i].round -ne $i+1 -or $sibling[$i].round -ne $i+1 -or
                $native[$i].position -notin 1,2 -or $sibling[$i].position -notin 1,2 -or $native[$i].position -eq $sibling[$i].position) {
                throw "Unmatched pair: $($group.Name), $($i+1)"
            }
            if ($sibling[$i].wallMs -lt $native[$i].wallMs) { $wins++ }
            $deltaMs+=$sibling[$i].wallMs - $native[$i].wallMs
            100 * ($native[$i].wallMs - $sibling[$i].wallMs) / $native[$i].wallMs
        }
        $first=@($native | Where-Object position -eq 1).Count
        if (2 * $first -ne $data.rounds) { throw "Unbalanced engine order: $($group.Name)" }
        $medianDelta=Median $deltaMs
        $summary=[ordered]@{
            drive=$native[0].drive; verify=$native[0].verify; pairs=$data.rounds
            nativeMedianMs=[Math]::Round((Median $native.wallMs),2); siblingMedianMs=[Math]::Round((Median $sibling.wallMs),2)
            siblingMinMs=[Math]::Round(($sibling.wallMs|Measure-Object -Minimum).Minimum,2)
            siblingMaxMs=[Math]::Round(($sibling.wallMs|Measure-Object -Maximum).Maximum,2)
            medianPairedImprovementPct=[Math]::Round((Median $improvement),2); siblingFasterPairs=$wins
            medianPairedDeltaMs=[Math]::Round($medianDelta,4); nativeFirst=$first
        }
        if ($data.inputType -eq 'file') { $summary.withinFiveMs=$medianDelta -le 5 }
        [pscustomobject]$summary
    }
    return
}
foreach ($group in ($data.observations|Group-Object -Property $keys)) {
    $rows=$group.Group
    if ($rows.Count -ne $data.rounds -or @($rows.round|Sort-Object -Unique).Count -ne $data.rounds) { throw "Round mismatch: $($group.Name)" }
    $out=[ordered]@{group=$group.Name; samples=$rows.Count; medianWallMs=[Math]::Round((Median $rows.wallMs),2)}
    if ($null -ne $rows[0].coreMs) { $out.medianCoreMs=[Math]::Round((Median $rows.coreMs),2) }
    if ($rows[0].phases) {
        foreach ($p in $rows[0].phases.PSObject.Properties.Name) {
            $out["${p}WorkerMs"]=[Math]::Round((Median @($rows | ForEach-Object { $_.phases.$p.workerMs })),2)
        }
    }
    [pscustomobject]$out
}
