#Requires -Version 7.2
# Only the GPUI test window is launched. The EXE and shortcuts are fixture data.
[CmdletBinding()]
param([Alias('Exe')][string]$Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe')

. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Gpui

$system = [Environment]::SystemDirectory
$library = Join-Path $system 'shell32.dll'
$shell = New-Object -ComObject WScript.Shell

function Write-LocalIconUrl([string]$path, [int]$index) {
    $lines = '[InternetShortcut]', 'URL=about:blank', "IconFile=$library", "IconIndex=$index"
    [IO.File]::WriteAllLines($path, [string[]]$lines)
}

foreach ($view in 'grid', 'details') {
    $folder = New-ProbeFolder 'iconcheck'
    $source = Join-Path $folder '示例 应用.EXE'
    [IO.File]::Copy((Join-Path $system 'cmd.exe'), $source)
    foreach ($name in '默认.lnk', '自定义.lnk', '备用.lnk') {
        $link = $shell.CreateShortcut((Join-Path $folder $name))
        $link.TargetPath = $source
        if ($name -eq '自定义.lnk') { $link.IconLocation = "$library,3" }
        if ($name -eq '备用.lnk') { $link.IconLocation = (Join-Path $folder 'missing.ico') + ',0' }
        $link.Save()
    }
    $url = Join-Path $folder '本地图标.url'
    Write-LocalIconUrl $url 13
    [IO.File]::WriteAllLines((Join-Path $folder '无图标.url'), [string[]]@('[InternetShortcut]', 'URL=about:blank'))
    [IO.File]::WriteAllText((Join-Path $folder 'notes.txt'), 'ordinary document')

    $settings = @{
        grid = $view -eq 'grid'
        find = $true
        view = $view
        method = 'Window-local filtering and refresh. Check icon loads and distinct cached pixels, not screen captures.'
        samples = 'cmd.exe copy, default shortcut, missing custom resource, empty URL icon, shortcut with shell32.dll index 3, URL with index 13 then 3, plain text'
    }
    Invoke-GpuiProbe $Gpui $folder $settings {
        param($app, $hwnd, $clock, $steps)
        function Confirm-Icons([string]$step, [string]$listing, [int]$loads, [int]$failed, [int]$distinct) {
            $deadline = $clock.ElapsedMilliseconds + 10000
            $stableSince = $null
            do {
                if ($app.HasExited) { throw "GPUI exited during $view/$step" }
                $title = [AtlasGpuiProbe]::Caption($hwnd, $app.Id)
                if ($title.StartsWith("Atlas GPUI | $listing | thumbs=0 | ") -and
                    $title -match "\| decoded=0 \| failed=0 \| icons=$loads \| iconfailed=$failed \| unique=$distinct\b") {
                    if ($null -eq $stableSince) { $stableSince = $clock.ElapsedMilliseconds }
                    if ($clock.ElapsedMilliseconds - $stableSince -ge 300) {
                        $steps.Add([ordered]@{step=$step; title=$title; elapsedMs=$clock.ElapsedMilliseconds})
                        Write-Host "$view/$step -> $title"
                        return
                    }
                } else {
                    $stableSince = $null
                }
                Start-Sleep -Milliseconds 35
            } while ($clock.ElapsedMilliseconds -lt $deadline)
            throw "$view/$step expected $loads icon loads, $failed failures and $distinct distinct images. Last title '$title'"
        }

        # The default shortcut shares its target's pixels. The custom shortcut and
        # URL must each resolve a different resource from the same local library.
        Confirm-Icons 'initial icons' '7/7 | ' 5 1 3
        foreach ($unit in '.txt'.ToCharArray()) {
            [AtlasGpuiProbe]::Post($hwnd, $app.Id, 0x102, [int]$unit, 1)
        }
        Confirm-Icons 'only plain text visible' '1/7 | .txt' 5 1 3
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x1b, 0x01)
        Confirm-Icons 'reuse after Esc' '7/7 | ' 5 1 3

        # Only the URL's icon index changes. F5 must invalidate the old pixels.
        Write-LocalIconUrl $url 3
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x74, 0x3f)
        Confirm-Icons 'refresh changed URL icon' '7/7 | ' 10 2 2
    }
}
