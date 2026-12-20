#Requires -Version 7.2
[CmdletBinding()]
param([string]$Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe')

. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Gpui
$folder = New-ProbeFolder 'navigation'
$inner = New-Item -ItemType Directory -Path (Join-Path $folder '目录 1')
[IO.File]::WriteAllText((Join-Path $inner.FullName 'inside.txt'), 'child')
[IO.File]::WriteAllText((Join-Path $folder 'outside.txt'), 'parent')

Invoke-GpuiProbe $Gpui $folder @{grid=$false; find=$false; method='Targeted keys and observable folder counts'} {
    param($app, $hwnd, $clock, $steps)
    function Assert-Listing([string]$step, [int]$count) {
        $deadline = $clock.ElapsedMilliseconds + 5000
        do {
            if ($app.HasExited) { throw "Process exited during $step" }
            $title = [AtlasGpuiProbe]::Caption($hwnd, $app.Id)
            if ($title.StartsWith("Atlas GPUI | $count/$count | ")) {
                $steps.Add([ordered]@{step=$step; title=$title})
                Write-Host "$step -> $title"
                return
            }
            Start-Sleep -Milliseconds 35
        } while ($clock.ElapsedMilliseconds -lt $deadline)
        throw "Unexpected listing after $step. Last title $title"
    }
    Assert-Listing 'open root' 2
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x28, 0x150)
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x0d, 0x1c)
    Assert-Listing 'enter selected folder' 1
    [IO.File]::WriteAllText((Join-Path $inner.FullName 'added.txt'), 'refresh test')
    [IO.File]::WriteAllText((Join-Path $inner.FullName '测试.txt'), 'refresh test')
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x74, 0x3f)
    Assert-Listing 'F5 sees two new files' 3
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x08, 0x0e)
    Assert-Listing 'backspace to parent' 2
}
