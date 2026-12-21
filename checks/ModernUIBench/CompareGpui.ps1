#Requires -Version 7.2
# Compare extracted GPUI executables using the same directory and capture box.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Baseline,
    [Parameter(Mandatory)][string]$Candidate,
    [string]$Directory = '.scratch/modern-ui/bench',
    [ValidateRange(1,20)][int]$Rounds = 4,
    [ValidatePattern('^[A-Za-z0-9_-]+$')][string]$Tag = ('gpui-' + (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
)
$ErrorActionPreference = 'Stop'
$products = [ordered]@{
    Baseline = (Resolve-Path -LiteralPath $Baseline).Path
    Candidate = (Resolve-Path -LiteralPath $Candidate).Path
}
$terminalReport = Join-Path $Directory "$Tag-terminal.json"
if (Test-Path -LiteralPath $terminalReport) { throw 'Use a fresh report tag.' }
& "$PSScriptRoot/Run.ps1" -BuildOnly
$runner = Join-Path $PSScriptRoot 'bin/Release/net10.0-windows/ModernUIBench.exe'
& $runner run $Directory $Rounds "$Tag.json" Baseline $products.Baseline 257 207 none Candidate $products.Candidate 257 207 none
if ($LASTEXITCODE) { throw "Incomplete browser measurements in $Directory/$Tag.json" }
& "$PSScriptRoot/Summarize.ps1" "$Directory/$Tag.json" | Format-Table -AutoSize

. "$PSScriptRoot/Input.ps1" -Gpui $products.Candidate
. "$PSScriptRoot/TreeMemory.ps1"
$TimeoutSeconds = 25
$rows = [Collections.Generic.List[object]]::new()
foreach ($size in 16,100000) {
    $folder = (Resolve-Path -LiteralPath "$Directory/fixtures/$size").Path
    foreach ($round in 0..$Rounds) {
        $order = @($products.Keys)
        if ($round -gt 0 -and $round % 2 -eq 0) { [array]::Reverse($order) }
        foreach ($label in $order) {
            $exe = $products[$label]
            $row = Measure-AtlasGpuiTree $round native -fixtureSize $size
            $row.variant = $label
            $row['size'] = $size
            $rows.Add($row)
            ConvertTo-Json -InputObject $rows -Depth 7 | Set-Content -LiteralPath $terminalReport
        }
    }
    foreach ($label in $products.Keys) {
        $samples = @($rows | Where-Object { $_.variant -eq $label -and $_.size -eq $size -and $_.round -gt 0 })
        "$size $label Git Bash median private memory $(Get-AtlasMedian $samples.treePrivateMiB) MiB"
    }
}
foreach ($product in (Get-Content "$Directory/$Tag.json" -Raw | ConvertFrom-Json).products) {
    if ((Get-FileHash -LiteralPath $product.exe).Hash -ne $product.sha256) { throw 'Binary changed during measurement.' }
}
