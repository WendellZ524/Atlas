#requires -Version 7
param([Parameter(Mandatory,Position=0)][string]$Report)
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
