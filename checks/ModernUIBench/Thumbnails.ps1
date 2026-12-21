#Requires -Version 7.2
# Tracks decoded images reported by the GPUI experiment, not pixels on screen.
[CmdletBinding()]
param([Alias('Exe')][string]$Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe')

. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Gpui

Add-Type -AssemblyName System.Drawing.Common
$folder = New-ProbeFolder 'thumbnailcheck'
[IO.File]::WriteAllText((Join-Path $folder '000-broken.png'), 'invalid PNG payload')
$bitmap = [Drawing.Bitmap]::new(512, 320)
$graphics = [Drawing.Graphics]::FromImage($bitmap)
try {
    foreach ($i in 1..200) {
        $graphics.Clear([Drawing.Color]::FromArgb(($i*37 % 256), ($i*73 % 256), ($i*13 % 256)))
        $graphics.FillRectangle([Drawing.Brushes]::White, 32+$i, 62, 192, 196)
        $graphics.FillEllipse([Drawing.Brushes]::MidnightBlue, 48+$i, 80, 160, 160)
        $file = Join-Path $folder ('{0:D3}' -f $i)
        if ($i % 2) {
            $bitmap.Save("$file.jpg", [Drawing.Imaging.ImageFormat]::Jpeg)
        } else {
            $bitmap.Save("$file.png", [Drawing.Imaging.ImageFormat]::Png)
        }
    }
} finally {
    $graphics.Dispose()
    $bitmap.Dispose()
}

$gridSettings = @{
    grid = $true
    find = $false
    capacity = 128
    stableMs = 300
    pollMs = 20
    samples = '100 PNG and 100 JPEG at 512x320, alternating after 000-broken.png'
    method = 'Poll title for cache counts and top row. Times relative to launch or targeted key, excluding stability wait. Main process private bytes sampled after settling. No pixel or GPU memory measurement.'
}
Invoke-GpuiProbe $Gpui $folder $gridSettings {
    param($app, $hwnd, $clock, $steps)
    function Measure-Grid([string]$key) {
        $previous = if ($steps.Count) { $steps[-1] }
        $startMs = if ($previous) { $clock.ElapsedMilliseconds } else { 0 }
        switch ($key) {
            'PageDown' { [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x22, 0x151) }
            'Home'     { [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x24, 0x147) }
            'End'      { [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x23, 0x14f) }
        }

        $last = ''
        $firstDecodeMs = $null
        $rowMs = $null
        $stateMs = 0
        do {
            if ($app.HasExited) { throw "Prototype exited while processing $key" }
            $title = [AtlasGpuiProbe]::Caption($hwnd, $app.Id)
            $ms = $clock.ElapsedMilliseconds - $startMs
            if ($title -match '\| 201/201 \|  \| thumbs=(\d+) \| top=(\d+) \| decoded=(\d+) \| failed=(\d+)') {
                $thumbs, $top, $decoded, $failed = [int]$Matches[1], [int]$Matches[2], [int]$Matches[3], [int]$Matches[4]
                if ($thumbs -gt $gridSettings.capacity -or $thumbs -gt $decoded) {
                    throw "Unexpected cache size during $key. $title"
                }
                if ($title -ne $last) { $last = $title; $stateMs = $ms }
                $delta = if ($previous) { $decoded - $previous.decoded } else { $decoded }
                if ($delta -gt 0 -and $null -eq $firstDecodeMs) { $firstDecodeMs = $ms }
                $arrived = if ($key -in 'Home','Launch') { $top -eq 0 } else { $top -gt $previous.top }
                if ($arrived -and $null -eq $rowMs) { $rowMs = $ms }
                if ($arrived -and $thumbs -gt 0 -and $ms - $stateMs -ge $gridSettings.stableMs) {
                    $app.Refresh()
                    $steps.Add([ordered]@{
                        key=$key; top=$top; thumbs=$thumbs; decoded=$decoded; failed=$failed
                        newDecodes=$delta; firstDecodeMs=$firstDecodeMs; rowMs=$rowMs
                        lastChangeMs=$stateMs; sampledMs=$ms; privateBytes=$app.PrivateMemorySize64
                    })
                    Write-Host "$key -> $title after $stateMs ms"
                    return
                }
            }
            Start-Sleep -Milliseconds $gridSettings.pollMs
        } while ($ms -lt 10000)
        throw "No stable result for $key. Last title '$title'"
    }

    Measure-Grid Launch
    $initial = $steps[-1]
    if ($initial.failed -ne 1 -or $initial.decoded -ne $initial.thumbs -or $initial.decoded -ge $gridSettings.capacity) {
        throw 'Expected one broken image and a partial successful decode on the first page.'
    }
    Measure-Grid PageDown
    $next = $steps[-1]
    if ($next.newDecodes -le 0) { throw 'No new decodes after PageDown.' }
    Measure-Grid Home
    if ($steps[-1].newDecodes -ne 0 -or $steps[-1].failed -ne 1) {
        throw 'A short revisit unnecessarily decoded the first page again.'
    }

    # Scroll far enough for the failed first item to be evicted. Revisit both ends twice.
    for ($page = 0; $page -lt 24 -and $steps[-1].decoded -lt 150; $page++) {
        Measure-Grid PageDown
    }
    foreach ($pass in 1..2) {
        Measure-Grid End
        if ($pass -eq 1 -and $steps[-1].thumbs -ne $gridSettings.capacity) {
            throw 'Expected the full cache at End after evicting the first page.'
        }
        if ($pass -eq 2 -and $steps[-1].newDecodes -ne 0) {
            throw 'Unexpected repeat decode on the warm last page.'
        }
        Measure-Grid Home
        if ($steps[-1].thumbs -ne ($gridSettings.capacity - 1)) {
            throw 'Expected the broken first image to occupy one negative cache slot.'
        }
        if ($pass -eq 1 -and ($steps[-1].newDecodes -le 0 -or $steps[-1].failed -ne 2)) {
            throw 'No evidence of reloading the evicted first page.'
        }
        if ($pass -eq 2 -and ($steps[-1].newDecodes -ne 0 -or $steps[-1].failed -ne 2)) {
            throw 'Unexpected repeat decode on the warm first page.'
        }
    }
}

# A small first page fits entirely in the CPU zoom budget. The first enlarged
# frame must use the original tiles without dropping or re-reading any of them.
$zoomFolder = New-ProbeFolder 'zoomcheck'
foreach ($i in 1..6) {
    $ext = if ($i % 2) { 'jpg' } else { 'png' }
    Copy-Item -LiteralPath (Join-Path $folder ('{0:D3}.{1}' -f $i, $ext)) -Destination $zoomFolder
}
Invoke-GpuiProbe $Gpui $zoomFolder @{grid=$true;desktopCheck=$true;find=$false} {
    param($app, $hwnd, $clock, $steps)
    foreach ($stage in 'launch','enlarge','restore','repeat') {
        $target = if ($stage -in 'enlarge','repeat') { 4 } else { 3 }
        $start = $clock.ElapsedMilliseconds
        if ($target -eq 4) { [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x70, 0x3b) }
        if ($stage -eq 'restore') { [AtlasGpuiProbe]::Click($hwnd, $app.Id, 42, 98) }
        $ready = $null
        do {
            if ($app.HasExited) { throw "Atlas exited during $stage" }
            $title = [AtlasGpuiProbe]::Caption($hwnd, $app.Id)
            $elapsed = $clock.ElapsedMilliseconds - $start
            if ($elapsed -gt 10000) { throw "Zoom timeout during $stage. $title" }
            if ($title -match '\| 6/6 \|  \| thumbs=6 .*\| decoded=6 \| failed=0 .*zoom=(\d+)$') {
                if ([int]$Matches[1] -eq $target -and $null -eq $ready) { $ready = $elapsed }
            } elseif ($stage -ne 'launch' -or $null -ne $ready) {
                throw "Unexpected cache change during $stage. $title"
            }
            Start-Sleep -Milliseconds 12
        } while ($null -eq $ready -or $elapsed - $ready -lt 450)
        $steps.Add([ordered]@{stage=$stage; zoom=$target; readyMs=$ready; title=$title})
    }
}
