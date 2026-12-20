#Requires -Version 7.2
[CmdletBinding()]
param(
    [string]$Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe',
    [string]$Directory = '.scratch/modern-ui/bench',
    [ValidateRange(1,20)][int]$Rounds = 4,
    [ValidateRange(2,90)][int]$TimeoutSeconds = 25,
    [ValidateNotNullOrEmpty()][string]$WebViewBaseline
)
. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Gpui
$exe = (Resolve-Path -LiteralPath $Gpui).Path
$nativeHash = (Get-FileHash -LiteralPath $exe).Hash
$control = 'browser'
if ($WebViewBaseline) {
    $baselineExe = (Resolve-Path -LiteralPath $WebViewBaseline).Path
    $baselineHash = (Get-FileHash -LiteralPath $baselineExe).Hash
    if ($baselineHash -eq $nativeHash) { throw 'The WebView2 baseline and native executable have identical hashes.' }
    $control = 'webview2'
}
$folder = (Resolve-Path -LiteralPath (Join-Path $Directory 'fixtures/100000')).Path

# Match Fixtures.cs without creating or changing anything in the measured directory.
$count = 0
$markers = '00000-AtlasFirst-首行.txt', '99999-AtlasLast-末行.txt'
foreach ($entry in [IO.DirectoryInfo]::new($folder).EnumerateFileSystemInfos()) {
    if ($entry -isnot [IO.FileInfo] -or $entry.Length -ne 0 -or
        $entry.Attributes.HasFlag([IO.FileAttributes]::ReparsePoint) -or
        ($markers -cnotcontains $entry.Name -and $entry.Name -cnotmatch '^(?!00000|99999)[0-9]{5}-Sample-数据\.txt$')) {
        throw "Unexpected benchmark fixture $($entry.Name)"
    }
    $count++
}
if ($count -ne 100000) { throw 'Run the window benchmark to create the large directory first.' }

. (Join-Path $PSScriptRoot 'TreeMemory.ps1')

function Get-AtlasPairedMedians($runs, [string]$control) {
    # Both groups stay in round order even though launch order alternates within pairs.
    $reference = @($runs | Where-Object { $_.round -and $_.variant -eq $control })
    $native = @($runs | Where-Object { $_.round -and $_.variant -eq 'native' })
    $label = if ($control -eq 'browser') { 'terminal' } else { 'native' }
    foreach ($metric in 'treePrivateMiB','treeWorkingSetMiB','readyMs') {
        $deltas = for ($i = 0; $i -lt $native.Count; $i++) { $native[$i][$metric] - $reference[$i][$metric] }
        [pscustomobject][ordered]@{
            metric = $metric
            $control = Get-AtlasMedian ($reference | ForEach-Object { $_[$metric] })
            $label = Get-AtlasMedian ($native | ForEach-Object { $_[$metric] })
            pairedChange = Get-AtlasMedian $deltas
        }
    }
}

$prefix = if ($WebViewBaseline) { 'terminal-renderers' } else { 'terminal-memory' }
$report = Join-Path $Directory ('{0}-{1:yyyyMMdd-HHmmss-fff}-{2}.json' -f $prefix, (Get-Date), $PID)
$runs = [Collections.Generic.List[object]]::new()
$data = [ordered]@{
    startedUtc = [DateTime]::UtcNow.ToString('o')
    mode = if ($WebViewBaseline) { 'native-vs-webview2' } else { 'native-toggle' }
    sha256 = $nativeHash
    pairedChange = "Median of native minus $control within each measured round."
    rounds = $Rounds
    fixture = 'fixtures/100000'
    method = 'Fresh GPUI process per run. One warmup pair (round 0), no cache purge. Ready by probe title. Win32_Process snapshot after 750 ms. Working set sum can count shared pages repeatedly. Sampled PID and creation time pairs checked after WM_CLOSE.'
    passed = $false
    runs = $runs
}
if ($WebViewBaseline) { $data.webview2Sha256 = $baselineHash }
try {
    for ($round = 0; $round -le $Rounds; $round++) {
        $order = if ($round % 2) { 'native', $control } else { $control, 'native' }
        foreach ($variant in $order) {
            $row = Measure-AtlasGpuiTree $round $variant
            $runs.Add($row)
            Write-Host "Round $round, $variant, private $($row.treePrivateMiB) MiB, working set $($row.treeWorkingSetMiB) MiB"
        }
    }
    if ((Get-FileHash -LiteralPath $exe).Hash -ne $data.sha256) { throw 'Binary changed during measurement.' }
    if ($WebViewBaseline -and (Get-FileHash -LiteralPath $baselineExe).Hash -ne $baselineHash) {
        throw 'WebView2 baseline changed during measurement.'
    }
    $data.medians = Get-AtlasPairedMedians $runs $control
    $data.passed = $true
    $data.medians
} catch {
    $data.failure = $_.Exception.Message
    throw
} finally {
    $data | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $report -Encoding utf8
    Write-Host "Report $report"
}
