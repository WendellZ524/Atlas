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

function Measure-AtlasGpuiTree([int]$round, [ValidateSet('browser','native','webview2')][string]$variant, [ValidateSet(16,100000)][int]$fixtureSize = 100000) {
    $terminal = $variant -ne 'browser'
    $binary = if ($variant -eq 'webview2') { $baselineExe } else { $exe }
    $start = [Diagnostics.ProcessStartInfo]::new($binary)
    $start.UseShellExecute = $false
    $start.ArgumentList.Add($folder)
    if ($terminal) { $start.ArgumentList.Add('--terminal-lab') }
    $start.Environment['ATLAS_GPUI_PROBE'] = '1'
    $start.Environment['ATLAS_GPUI_PROBE_FIND'] = '0'
    $expected = '^Atlas GPUI \| ' + $fixtureSize + '/' + $fixtureSize + ' \|'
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
