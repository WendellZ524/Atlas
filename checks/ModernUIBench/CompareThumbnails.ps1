#Requires -Version 7.2
# A/B test for the default 7-column GPUI grid at 100% DPI.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Baseline,
    [Parameter(Mandatory)][string]$Candidate,
    [ValidateRange(1,30)][int]$Rounds = 4
)
. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Candidate
Add-Type -AssemblyName System.Drawing.Common
if (-not ('AtlasGridTiming' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class AtlasGridTiming {
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("winmm.dll")] public static extern uint timeBeginPeriod(uint ms);
    [DllImport("winmm.dll")] public static extern uint timeEndPeriod(uint ms);
}
'@
}

$programs = [ordered]@{
    baseline = (Resolve-Path -LiteralPath $Baseline).Path
    candidate = (Resolve-Path -LiteralPath $Candidate).Path
}
$hashes = @{}
foreach ($name in $programs.Keys) { $hashes[$name] = (Get-FileHash -LiteralPath $programs[$name]).Hash }
if ($hashes.baseline -eq $hashes.candidate) { throw 'Select two different Atlas builds.' }

# Match the 128-photo group in AssetMemory.ps1. Both variants read exactly the same files.
$photos = New-ProbeFolder 'thumbnail-compare'
$root = Split-Path -Parent $photos
$bitmap = [Drawing.Bitmap]::new(512, 320)
$graphics = [Drawing.Graphics]::FromImage($bitmap)
try {
    foreach ($i in 1..128) {
        $graphics.Clear([Drawing.Color]::FromArgb(($i*37 % 256), ($i*73 % 256), ($i*13 % 256)))
        $graphics.FillRectangle([Drawing.Brushes]::White, 32+$i, 62, 192, 196)
        $graphics.FillEllipse([Drawing.Brushes]::MidnightBlue, 48+$i, 80, 160, 160)
        $stem = Join-Path $photos ('{0:D3}' -f $i)
        if ($i % 2) { $bitmap.Save("$stem.jpg", [Drawing.Imaging.ImageFormat]::Jpeg) }
        else { $bitmap.Save("$stem.png", [Drawing.Imaging.ImageFormat]::Png) }
    }
} finally {
    $graphics.Dispose()
    $bitmap.Dispose()
}

function Get-GridMedian([double[]]$values) {
    $sorted = @($values | Sort-Object)
    $mid = ($sorted.Count-1)/2
    [math]::Round(($sorted[[math]::Floor($mid)] + $sorted[[math]::Ceiling($mid)])/2, 3)
}
$runs = [Collections.Generic.List[object]]::new()
$data = [ordered]@{
    startedUtc = [DateTimeOffset]::UtcNow.ToString('o')
    sha256 = $hashes
    rounds = $Rounds
    fixture = '64 PNG + 64 JPEG, 512x320. Grid at 96 DPI.'
    method = 'Fresh process, one warmup pair (0), alternating order, natural system cache. Poll title every ~4 ms. Row response and completed thumbnails are title observations, not frame times. Launch measured from Process.Start, subsequent steps from key dispatch. Main process memory 750 ms after full grid. GPU memory excluded.'
    runs = $runs
    medians = [ordered]@{}
    passed = $false
}
$probe = {
    param($app, $hwnd, $clock, $steps)
    if ([AtlasGridTiming]::GetDpiForWindow($hwnd) -ne 96) { throw 'This benchmark requires 100% display scaling.' }
    function Measure-GridStep([string]$key, [int]$expectedTop, [int]$wanted, [int]$settleMs = 0) {
        $prior = if ($steps.Count) { $steps[-1].decoded } else { 0 }
        $startMs = if ($steps.Count) { $clock.Elapsed.TotalMilliseconds } else { 0 }
        switch ($key) {
            'PageDown' { [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x22, 0x151) }
            'Home'     { [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x24, 0x147) }
        }
        $rowMs = $null
        $changedMs = 0
        $previous = ''
        do {
            if ($app.HasExited) { throw "Window exited during $key" }
            $title = [AtlasGpuiProbe]::Caption($hwnd, $app.Id)
            $elapsed = $clock.Elapsed.TotalMilliseconds - $startMs
            if ($title -match '\| 128/128 \|  \| thumbs=(\d+) \| top=(\d+) \| decoded=(\d+) \| failed=(\d+)') {
                $thumbs, $top, $decoded, $failed = [int]$Matches[1], [int]$Matches[2], [int]$Matches[3], [int]$Matches[4]
                if ($failed -or $thumbs -gt 128 -or $thumbs -gt $decoded -or $decoded -lt $prior) {
                    throw "Unexpected counters. $title"
                }
                if ($title -ne $previous) { $previous = $title; $changedMs = $elapsed }
                if ($top -eq $expectedTop) {
                    if ($null -eq $rowMs) { $rowMs = $elapsed }
                    if ($thumbs -eq $wanted -and $elapsed - $changedMs -ge $settleMs) {
                        $app.Refresh()
                        $steps.Add([pscustomobject]@{
                            key=$key; top=$top; thumbs=$thumbs; decoded=$decoded; newDecodes=$decoded-$prior
                            rowMs=$rowMs; completeMs=$changedMs; sampledMs=$elapsed
                            privateBytes=$app.PrivateMemorySize64; workingSet=$app.WorkingSet64
                        })
                        return
                    }
                }
            }
            [Threading.Thread]::Sleep(4)
        } while ($elapsed -lt 12000)
        throw "Expected $wanted thumbnails at top $expectedTop after $key. Last title '$title'."
    }
    Measure-GridStep Launch 0 35 300
    Measure-GridStep PageDown 4 63
    # Return immediately after the second page loads. Give late re-decodes time to show up.
    Measure-GridStep Home 0 63 300
    Measure-GridStep PageDown 4 63 300
    Measure-GridStep PageDown 8 91
    Measure-GridStep PageDown 12 119
    Measure-GridStep PageDown 14 128 750

    [AtlasGpuiProbe]::Post($hwnd, $app.Id, 0x10, 0, 0)
    if (!$app.WaitForExit(8000) -or $app.ExitCode -ne 0) { throw "$name did not exit cleanly." }
    $last = $steps[-1]
    $fresh = @($steps[1],$steps[4],$steps[5],$last)
    $runs.Add([pscustomobject]@{
        round=$round; variant=$name; launchReadyMs=$steps[0].completeMs
        pageResponseMs=Get-GridMedian $fresh.rowMs
        slowestPageMs=($fresh.rowMs | Measure-Object -Maximum).Maximum
        pageCompleteMs=Get-GridMedian $fresh.completeMs
        freshElapsedMs=($fresh.completeMs | Measure-Object -Sum).Sum
        homeResponseMs=$steps[2].rowMs; revisitResponseMs=$steps[3].rowMs
        revisitDecodes=$steps[2].newDecodes+$steps[3].newDecodes
        extraDecodes=$last.decoded-128
        privateMiB=$last.privateBytes/1MB; workingMiB=$last.workingSet/1MB
        steps=$steps
    })
}
if ([AtlasGridTiming]::timeBeginPeriod(1) -ne 0) { throw 'Cannot request 1 ms timer resolution.' }
try {
    foreach ($round in 0..$Rounds) {
        $order = if ($round % 2) { 'baseline','candidate' } else { 'candidate','baseline' }
        foreach ($name in $order) {
            $run = (New-Item -ItemType Directory "$root/$round-$name/fixture").FullName
            Invoke-GpuiProbe $programs[$name] $run @{source=$photos;grid=$true;find=$false} $probe
        }
    }
    foreach ($name in $programs.Keys) {
        if ((Get-FileHash -LiteralPath $programs[$name]).Hash -ne $hashes[$name]) { throw "Binary changed: $name" }
        $group = @($runs | Where-Object { $_.round -gt 0 -and $_.variant -eq $name })
        if ($group.Count -ne $Rounds) { throw "Incomplete group: $name" }
        $stats = [ordered]@{}
        foreach ($metric in 'launchReadyMs','pageResponseMs','slowestPageMs','pageCompleteMs','freshElapsedMs',
            'homeResponseMs','revisitResponseMs','revisitDecodes','extraDecodes','privateMiB','workingMiB') {
            $stats[$metric] = Get-GridMedian ($group | ForEach-Object { $_.$metric })
        }
        $data.medians[$name] = $stats
    }
    $data.passed = $true
    $data.medians | ConvertTo-Json -Depth 3
} catch {
    $data.failure = $_.Exception.Message
    throw
} finally {
    [void][AtlasGridTiming]::timeEndPeriod(1)
    $data | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath "$root/summary.json" -Encoding utf8
    Write-Host "Summary $root/summary.json"
}
