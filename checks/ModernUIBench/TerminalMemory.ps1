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

function Get-AtlasTree([int]$rootId) {
    $all = Get-CimInstance Win32_Process -Property ProcessId,ParentProcessId,CreationDate,Name,PrivatePageCount,WorkingSetSize
    $tree = [Collections.Generic.List[object]]::new()
    $root = $all | Where-Object ProcessId -EQ $rootId
    if (!$root) { throw 'Probe root vanished during memory sampling.' }
    $tree.Add($root)
    for ($i = 0; $i -lt $tree.Count; $i++) {
        $parent = $tree[$i]
        foreach ($child in $all) {
            # A PID may have belonged to a different, older parent.
            if ($child.ParentProcessId -eq $parent.ProcessId -and $child.CreationDate -ge $parent.CreationDate) {
                $tree.Add($child)
            }
        }
    }
    $tree
}

function Assert-AtlasTreeExited($tree) {
    $created = @{}
    $filter = ($tree | ForEach-Object {
        $created[$_.ProcessId] = $_.CreationDate
        "ProcessId=$($_.ProcessId)"
    }) -join ' OR '
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {
        $alive = @(Get-CimInstance Win32_Process -Filter $filter -Property ProcessId,CreationDate,Name |
            Where-Object { $created[$_.ProcessId] -eq $_.CreationDate })
        if (!$alive.Count) { return }
        Start-Sleep -Milliseconds 150
    } while ($clock.Elapsed.TotalSeconds -lt 10)
    throw "Sampled processes survived WM_CLOSE: $($alive.Name -join ', ')"
}

function Assert-AtlasTerminalProcesses([string[]]$names, [string]$variant) {
    if (($names -contains 'msedgewebview2.exe') -ne ($variant -eq 'webview2') -or
        ($names -contains 'bash.exe') -ne ($variant -ne 'browser')) {
        throw "Unexpected process tree for $variant. Observed $($names -join ', ')."
    }
}

function Measure-AtlasGpuiTree([int]$round, [ValidateSet('browser','native','webview2')][string]$variant) {
    $terminal = $variant -ne 'browser'
    $binary = if ($variant -eq 'webview2') { $baselineExe } else { $exe }
    $start = [Diagnostics.ProcessStartInfo]::new($binary)
    $start.UseShellExecute = $false
    $start.ArgumentList.Add($folder)
    if ($terminal) { $start.ArgumentList.Add('--terminal-lab') }
    $start.Environment['ATLAS_GPUI_PROBE'] = '1'
    $start.Environment['ATLAS_GPUI_PROBE_FIND'] = '0'
    $expected = '^Atlas GPUI \| 100000/100000 \|'
    if ($terminal) { $expected += '.* \| shell=ready(?: \||$)' }
    $tree = @()
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $app = [Diagnostics.Process]::Start($start)
    $hwnd = [IntPtr]::Zero
    try {
        do {
            if ($app.HasExited) { throw "Unexpected exit $($app.ExitCode)" }
            if ($hwnd -eq [IntPtr]::Zero) { $hwnd = [AtlasGpuiProbe]::Find($app.Id) }
            $title = [AtlasGpuiProbe]::Caption($hwnd, $app.Id)
            $ready = $title -match $expected
            if ($title -match ' \| shell=failed') { throw "Terminal startup failed. $title" }
            if ($ready) { break }
            Start-Sleep -Milliseconds 20
        } while ($clock.Elapsed.TotalSeconds -lt $TimeoutSeconds)
        if (!$ready) { throw "Readiness timeout for $variant. Last title '$title'." }
        $readyMs = $clock.ElapsedMilliseconds
        Start-Sleep -Milliseconds 750
        $sampleMs = $clock.ElapsedMilliseconds
        $tree = @(Get-AtlasTree $app.Id)
        if ($app.HasExited -or [AtlasGpuiProbe]::Caption($hwnd, $app.Id) -notmatch $expected) {
            throw 'Probe was no longer ready during memory sampling.'
        }
        Assert-AtlasTerminalProcesses $tree.Name $variant
        # Use sample-local node numbers in reports. Keep real PIDs only for teardown checks.
        $ids = @{}
        $nodes = foreach ($process in $tree) {
            $ids[$process.ProcessId] = $ids.Count
            [ordered]@{
                id = $ids[$process.ProcessId]
                parent = $ids[$process.ParentProcessId]
                name = $process.Name
                privateBytes = $process.PrivatePageCount
                workingSet = $process.WorkingSetSize
            }
        }
        $result = [ordered]@{
            round = $round
            variant = $variant
            terminal = $terminal
            readyMs = $readyMs
            sampleMs = $sampleMs
            treePrivateMiB = [Math]::Round(($tree | Measure-Object PrivatePageCount -Sum).Sum / 1MB, 2)
            treeWorkingSetMiB = [Math]::Round(($tree | Measure-Object WorkingSetSize -Sum).Sum / 1MB, 2)
            nodes = @($nodes)
        }
    } finally {
        try {
            if (!$app.HasExited) {
                if ($hwnd -ne [IntPtr]::Zero -and [AtlasGpuiProbe]::Caption($hwnd, $app.Id).StartsWith('Atlas GPUI | ')) {
                    [AtlasGpuiProbe]::Post($hwnd, $app.Id, 0x10, 0, 0)
                } else {
                    [void]$app.CloseMainWindow()
                }
                if (!$app.WaitForExit(8000)) { throw "Probe PID $($app.Id) did not exit after WM_CLOSE." }
            }
            $exitCode = $app.ExitCode
        } finally {
            $app.Dispose()
        }
        if ($tree.Count) { Assert-AtlasTreeExited $tree }
        if ($exitCode -ne 0) { throw "Probe exited with code $exitCode" }
    }
    $result
}

function Get-AtlasMedian([double[]]$values) {
    $sorted = @($values | Sort-Object)
    $mid = ($sorted.Count - 1) / 2
    [Math]::Round(($sorted[[Math]::Floor($mid)] + $sorted[[Math]::Ceiling($mid)]) / 2, 2)
}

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
