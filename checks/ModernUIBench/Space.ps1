#Requires -Version 7.2
# Only analyze the newly created fixture. Never select a drive or open a user file.
[CmdletBinding()]
param([Alias('Exe')][string]$Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe')

. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Gpui

function Write-SpaceFixture([string]$path, [long]$bytes) {
    $stream = [IO.File]::OpenWrite($path)
    try { $stream.SetLength($bytes) } finally { $stream.Dispose() }
}

$folder = New-ProbeFolder 'spacecheck'
$big = [IO.Directory]::CreateDirectory((Join-Path $folder '最大目录'))
$small = [IO.Directory]::CreateDirectory((Join-Path $folder '小目录'))
# Distinct row counts identify each directory. Only the largest file lives alone.
Write-SpaceFixture (Join-Path $big.FullName 'largest.bin') 4096
Write-SpaceFixture (Join-Path $small.FullName 'first.bin') 512
Write-SpaceFixture (Join-Path $small.FullName 'second.bin') 128
$rootFile = Join-Path $folder 'root.bin'
Write-SpaceFixture $rootFile 64

$settings = @{
    grid = $false
    find = $false
    method = 'Window-local clicks and keys. Check drive capacities, directory scan, treemap, refresh, Esc and largest-file reveal.'
}
Invoke-GpuiProbe $Gpui $folder $settings {
    param($app, $hwnd, $clock, $steps)
    function Confirm-SpaceStep([string]$step, [string]$pattern) {
        $deadline = $clock.ElapsedMilliseconds + 10000
        do {
            if ($app.HasExited) { throw "Prototype exited during $step" }
            $title = [AtlasGpuiProbe]::Caption($hwnd, $app.Id)
            if ($title -cmatch $pattern) {
                $steps.Add([ordered]@{step=$step; title=$title; elapsedMs=$clock.ElapsedMilliseconds})
                Write-Host "$step -> $title"
                # The analysis title is set during render, before hit testing the new frame.
                Start-Sleep -Milliseconds 120
                return
            }
            Start-Sleep -Milliseconds 35
        } while ($clock.ElapsedMilliseconds -lt $deadline)
        throw "$step expected '$pattern', last title '$title'"
    }
    function Confirm-Analysis([string]$step, [int]$bytes, [string]$state) {
        $wanted = "Atlas GPUI | analysis=ready | bytes=$bytes | files=4 | dirs=2 | $state | method=目录扫描"
        Confirm-SpaceStep $step ('^' + [regex]::Escape($wanted) + '$')
    }

    $listing = '^Atlas GPUI \| 3/3 \|  \| thumbs=0 .*\| volumes=[1-9]\d* \| picked=false$'
    $rootRows = 'root=true | rows=3 | largest=false | selected=false'
    Confirm-SpaceStep 'fixture listing and drive capacity data' $listing
    [AtlasGpuiProbe]::Click($hwnd, $app.Id, 161, 98)
    Confirm-Analysis 'analyze current folder' 4800 $rootRows

    [AtlasGpuiProbe]::Click($hwnd, $app.Id, 800, 260)
    Confirm-Analysis 'drill into largest tile' 4800 'root=false | rows=1 | largest=false | selected=false'
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x08, 0x0e)
    Confirm-Analysis 'Backspace to analysis root' 4800 $rootRows

    Write-SpaceFixture $rootFile 256
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x74, 0x3f)
    Confirm-Analysis 'F5 rescans changed bytes' 4992 $rootRows
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x1b, 0x01)
    Confirm-SpaceStep 'Esc restores fixture listing' $listing

    [AtlasGpuiProbe]::Click($hwnd, $app.Id, 161, 98)
    Confirm-Analysis 'reopen current folder analysis' 4992 $rootRows
    [AtlasGpuiProbe]::Click($hwnd, $app.Id, 100, 190)
    Confirm-Analysis 'largest files across directories' 4992 'root=true | rows=4 | largest=true | selected=false'
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x28, 0x150)
    Confirm-Analysis 'select first largest file' 4992 'root=true | rows=4 | largest=true | selected=true'
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x0d, 0x1c)
    Confirm-SpaceStep 'reveal largest file in its parent' '^Atlas GPUI \| 1/1 \|  \| thumbs=0 .*\| volumes=[1-9]\d* \| picked=true$'
}
