param([Parameter(Mandatory, Position=0)] [string] $Report)
$ErrorActionPreference = 'Stop'
$data = Get-Content -LiteralPath $Report -Raw | ConvertFrom-Json
if ($data.failures.Count) { throw ($data.failures -join "`n") }
if (!$data.products.Count -or $data.rounds -lt 1 -or $data.runs.Count -ne 2 * $data.products.Count * ($data.rounds+1)) {
    throw 'Incomplete report. Expected calibration plus all scored rounds for both fixtures.'
}

function Get-SampleStats([double[]] $Values, [double] $Scale = 1) {
    $sorted = @($Values | Sort-Object)
    $n = $sorted.Count
    if (!$n) { throw 'Empty sample' }
    $median = ($sorted[[math]::Floor(($n-1)/2)] + $sorted[[math]::Floor($n/2)]) / 2
    [pscustomobject]@{
        Median = [math]::Round($median/$Scale,1)
        Min = [math]::Round($sorted[0]/$Scale,1)
        Max = [math]::Round($sorted[-1]/$Scale,1)
    }
}

$summary = foreach ($size in 16,100000) {
    foreach ($product in $data.products) {
        $all = @($data.runs | Where-Object { $_.size -eq $size -and $_.product -eq $product.name })
        if (($all.round -join ',') -ne ((0..$data.rounds) -join ',')) {
            throw "Incomplete sequence for $($product.name) at $size"
        }
        $pageCount = if ($size -eq 100000 -and $product.pagingMethod -ne 'none') { 6 } else { 0 }
        foreach ($run in $all) {
            if ($run.pageError -or $run.pageMs.Count -ne $pageCount -or $run.similarity -lt 0.95 -or
                ($run.round -and (!$run.rowMs -or !$run.privateBytes -or !$run.workingSet))) {
                throw "Invalid sample for $($product.name) at $size round $($run.round)"
            }
        }
        $runs = @($all | Where-Object Round -gt 0)
        $row = Get-SampleStats $runs.rowMs
        $private = Get-SampleStats $runs.privateBytes 1MB
        $ws = Get-SampleStats $runs.workingSet 1MB
        $page = if ($pageCount) { Get-SampleStats ($runs | ForEach-Object { $_.pageMs }) }
        [pscustomobject]@{
            Product = $product.name; Size = $size; N = $runs.Count
            RowMs = $row.Median; MinMs = $row.Min; MaxMs = $row.Max
            PrivateMiB = $private.Median; WorkingSetMiB = $ws.Median
            PageMethod = $product.pagingMethod; PageMs = $page.Median
            PageMinMs = $page.Min; PageMaxMs = $page.Max
            PrivateMinMiB = $private.Min; PrivateMaxMiB = $private.Max
            WorkingSetMinMiB = $ws.Min; WorkingSetMaxMiB = $ws.Max
        }
    }
}
$summary
