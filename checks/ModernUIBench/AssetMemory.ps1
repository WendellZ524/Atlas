#Requires -Version 7.2
# Default grid at 100% DPI. All operations target the new probe's HWND and PID.
[CmdletBinding()]
param(
    [Alias('Exe')][string]$Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe',
    [ValidateRange(1,30)][int]$Rounds = 3
)
. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Gpui
Add-Type -AssemblyName System.Drawing.Common
$binary = (Resolve-Path -LiteralPath $Gpui).Path
$base = New-ProbeFolder 'asset-memory'
$root = Split-Path -Parent $base
$kinds = 'txt','ico','img'
foreach ($kind in $kinds) { $null = New-Item -ItemType Directory -Path "$base/$kind" }

# Same 128 stems. The text control also has the exact image payloads.
$system = [Environment]::SystemDirectory
$library = Join-Path $system 'shell32.dll'
$target = Join-Path $base 'ico/001.exe'
[IO.File]::Copy((Join-Path $system 'cmd.exe'), $target)
$shell = New-Object -ComObject WScript.Shell
$bitmap = [Drawing.Bitmap]::new(512, 320)
$graphics = [Drawing.Graphics]::FromImage($bitmap)
try {
    foreach ($i in 1..128) {
        $stem = '{0:D3}' -f $i
        $graphics.Clear([Drawing.Color]::FromArgb(($i*37 % 256), ($i*73 % 256), ($i*13 % 256)))
        $graphics.FillRectangle([Drawing.Brushes]::White, 32+$i, 62, 192, 196)
        $graphics.FillEllipse([Drawing.Brushes]::MidnightBlue, 48+$i, 80, 160, 160)
        if ($i % 2) {
            $image = "$base/img/$stem.jpg"
            $bitmap.Save($image, [Drawing.Imaging.ImageFormat]::Jpeg)
            if ($i -gt 1) {
                $link = $shell.CreateShortcut((Join-Path $base "ico/$stem.lnk"))
                $link.TargetPath = $target
                $link.IconLocation = "$library,$i"
                $link.Save()
            }
        } else {
            $image = "$base/img/$stem.png"
            $bitmap.Save($image, [Drawing.Imaging.ImageFormat]::Png)
            $lines = '[InternetShortcut]', 'URL=about:blank', "IconFile=$library", "IconIndex=$i"
            [IO.File]::WriteAllLines("$base/ico/$stem.url", [string[]]$lines)
        }
        [IO.File]::Copy($image, "$base/txt/$stem.txt")
    }
} finally {
    $graphics.Dispose()
    $bitmap.Dispose()
}

function Get-MedianMiB([double[]]$values) {
    $sorted = @($values | Sort-Object)
    $mid = ($sorted.Count-1) / 2
    ($sorted[[Math]::Floor($mid)] + $sorted[[Math]::Ceiling($mid)]) / 2MB
}
$rows = [Collections.Generic.List[object]]::new()
$summary = [ordered]@{
    sha256 = (Get-FileHash -LiteralPath $binary).Hash
    rounds = $Rounds
    method = 'Fresh process, rotating order, natural cache. Four PageDowns to top=14, wait 750 ms. Main process memory includes loading and rendering. GPU memory excluded.'
    fixtures = '128 TXT controls, 1 EXE + 63 LNK + 64 URL with local icons, 64 JPEG + 64 PNG at 512x320.'
    results = [ordered]@{}
    samples = $rows
    passed = $false
}
$pattern = '\| 128/128 \|  \| thumbs=(\d+) \| top=(\d+) \| decoded=(\d+) \| failed=(\d+) \| icons=(\d+) \| iconfailed=(\d+) \| unique=(\d+)'
try {
    foreach ($round in 1..$Rounds) {
        foreach ($offset in 0..2) {
            $kind = $kinds[($round-1+$offset)%3]
            $run = (New-Item -ItemType Directory "$root/$round-$kind/fixture").FullName
            $settings = @{source="$base/$kind";grid=$true;find=$false}
            Invoke-GpuiProbe $binary $run $settings {
                param($app, $hwnd, $clock, $steps)
                foreach ($page in 0..4) {
                    if ($page) { [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x22, 0x151) }
                    $deadline = $clock.ElapsedMilliseconds + 10000
                    $wanted = [Math]::Min(128, 35 + 28*$page)
                    do {
                        Start-Sleep -Milliseconds 25
                        $title = [AtlasGpuiProbe]::Caption($hwnd, $app.Id)
                        if ($app.HasExited -or $clock.ElapsedMilliseconds -gt $deadline) {
                            throw "Incomplete $kind page $page. Last title '$title'"
                        }
                        if ($title -notmatch $pattern) { continue }
                        $thumbs, $top, $decoded, $failed, $icons, $fallback, $unique = 1..7 | ForEach-Object { [int]$Matches[$_] }
                        if ($top -ne [Math]::Min(14, 4*$page)) { continue }
                        if ($kind -eq 'img' -and $decoded -lt $wanted) { continue }
                        if ($kind -eq 'ico' -and $icons + $fallback -lt $wanted) { continue }
                        break
                    } while ($true)
                    if ($page -eq 4) {
                        # Some shell32 resource indices legitimately fall back on Windows.
                        if ($failed -or ($kind -eq 'txt' -and ($decoded + $icons + $fallback)) -or
                            ($kind -eq 'img' -and ($decoded -ne 128 -or !$thumbs)) -or
                            ($kind -eq 'ico' -and ($icons + $fallback -ne 128 -or $unique -lt 2))) {
                            throw "Unexpected asset counts. $title"
                        }
                        Start-Sleep -Milliseconds 750
                        if ([AtlasGpuiProbe]::Caption($hwnd, $app.Id) -cne $title) { throw "Unstable $kind sample." }
                    }
                    $app.Refresh()
                    $steps.Add([ordered]@{
                        round=$round; type=$kind; page=$page; top=$top; title=$title
                        thumbs=$thumbs; decoded=$decoded; failed=$failed; icons=$icons; iconfailed=$fallback; unique=$unique
                        privateBytes=$app.PrivateMemorySize64; workingSet=$app.WorkingSet64
                    })
                }
                [AtlasGpuiProbe]::Post($hwnd, $app.Id, 0x10, 0, 0)
                if (!$app.WaitForExit(8000) -or $app.ExitCode -ne 0) { throw "$kind did not exit cleanly." }
                $rows.Add($steps[-1])
            }
        }
    }
    if ((Get-FileHash -LiteralPath $binary).Hash -ne $summary.sha256) { throw 'Executable changed during measurement.' }
    foreach ($kind in $kinds) {
        $group = @($rows | Where-Object { $_.type -eq $kind })
        if ($group.Count -ne $Rounds) { throw "Incomplete $kind group." }
        $summary.results[$kind] = [ordered]@{
            privateMiB = Get-MedianMiB $group.privateBytes
            workingMiB = Get-MedianMiB $group.workingSet
        }
        $summary.results[$kind].privateDeltaMiB = $summary.results[$kind].privateMiB - $summary.results.txt.privateMiB
    }
    $summary.passed = $true
    $summary.results | ConvertTo-Json -Depth 3
} catch {
    $summary.failure = $_.Exception.Message
    throw
} finally {
    $summary | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath "$root/summary.json" -Encoding utf8
    Write-Host "Summary $root/summary.json"
}
