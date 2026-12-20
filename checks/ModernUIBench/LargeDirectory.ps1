#Requires -Version 7.2
[CmdletBinding()]
param(
    [string]$Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe',
    [string]$Directory = '.scratch/modern-ui/bench'
)
. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Gpui
$listing = (Resolve-Path -LiteralPath (Join-Path $Directory 'fixtures/100000')).Path
if (!(Test-Path -LiteralPath (Join-Path $listing '99999-AtlasLast-末行.txt'))) { throw 'Run the window benchmark first.' }
$folder = New-ProbeFolder 'largecheck'
Invoke-GpuiProbe $Gpui $folder @{grid=$false; find=$false; method='End, Home, filter, cancel, rescan and rank the large fixture'; source=$listing} {
    param($app, $hwnd, $clock, $steps)
    function Confirm-View([string]$step, [string]$pattern) {
        $deadline = $clock.ElapsedMilliseconds + 6000
        do {
            if ($app.HasExited) { throw "Process exited during $step" }
            $title = [AtlasGpuiProbe]::Caption($hwnd, $app.Id)
            if ($title -match $pattern) {
                $steps.Add([ordered]@{step=$step; title=$title})
                Write-Host "$step -> $title"
                return
            }
            Start-Sleep -Milliseconds 30
        } while ($clock.ElapsedMilliseconds -lt $deadline)
        throw "Unexpected listing during $step. Last title $title"
    }
    $start = '100000/100000 \|  \| thumbs=0 \| top=0 '
    Confirm-View 'load' $start
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x23, 0x14f)
    Confirm-View 'End' 'top=999[0-9]{2} '
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x24, 0x147)
    Confirm-View 'Home' $start
    [AtlasGpuiProbe]::Click($hwnd, $app.Id, 164, 33)
    Start-Sleep -Milliseconds 150
    foreach ($unit in '末行'.ToCharArray()) {
        [AtlasGpuiProbe]::Post($hwnd, $app.Id, 0x102, [int]$unit, 1)
    }
    Confirm-View 'filter' '\| 1/100000 \| 末行 \|'
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x1b, 0x01)
    Confirm-View 'clear' $start
    [AtlasGpuiProbe]::Click($hwnd, $app.Id, 161, 98)
    Confirm-View 'start analysis' 'analysis=(scanning|ready)'
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x1b, 0x01)
    Confirm-View 'dismiss analysis' $start
    [AtlasGpuiProbe]::Click($hwnd, $app.Id, 161, 98)
    Confirm-View 'new analysis' 'analysis=ready .*files=100000 .*rows=100000 .*largest=false'
    Start-Sleep -Milliseconds 100
    [AtlasGpuiProbe]::Click($hwnd, $app.Id, 100, 190)
    Confirm-View 'largest 100' 'analysis=ready .*rows=100 .*largest=true'
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x1b, 0x01)
    Confirm-View 'return to files' $start
}
