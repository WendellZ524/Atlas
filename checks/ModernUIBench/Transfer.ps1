#Requires -Version 7.2
# Keyboard shortcuts and clicks target this child HWND only. --desktop-check
# uses Atlas's private clipboard. All writes are confined to a fresh fixture.
[CmdletBinding()]
param([Alias('Exe')][string]$Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe')
. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Gpui

$fixture = New-ProbeFolder 'transfer'
$source = Join-Path $fixture 'A-source'
$safe = Join-Path $fixture 'B-safe'
$robo = Join-Path $fixture 'C-robo'
[void][IO.Directory]::CreateDirectory((Join-Path $source '中文 目录/empty'))
[IO.File]::WriteAllText((Join-Path $source '中文 目录/内容.txt'), 'nested')
[IO.File]::WriteAllText((Join-Path $source 'file 📁.txt'), 'file')
[IO.File]::WriteAllText((Join-Path $source 'conflict.txt'), 'source')
[IO.File]::WriteAllText((Join-Path $fixture 'marker.txt'), 'root')
foreach ($destination in $safe, $robo) {
    [void][IO.Directory]::CreateDirectory($destination)
    [IO.File]::WriteAllText((Join-Path $destination 'conflict.txt'), 'destination')
}

Invoke-GpuiProbe $Gpui $fixture @{
    desktopCheck = $true
    grid = $false
    find = $false
    method = 'Private Ctrl+A/C/V, mixed files and folders, safe copy with SHA-256 and Robocopy, skip existing'
} {
    param($app, $hwnd, $clock, $steps)
    function Send-TransferKey([int]$vk, [int]$scan) {
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, $vk, $scan)
        Start-Sleep -Milliseconds 130
    }
    function Confirm-TransferStep([string]$step, [string]$pattern) {
        $deadline = $clock.ElapsedMilliseconds + 9000
        do {
            if ($app.HasExited) { throw "Atlas exited during $step" }
            $title = [AtlasGpuiProbe]::Caption($hwnd, $app.Id)
            if ($title -match $pattern) {
                $steps.Add([ordered]@{step=$step; title=$title; elapsedMs=$clock.ElapsedMilliseconds})
                Write-Host "$step -> $title"
                Start-Sleep -Milliseconds 100
                return
            }
            Start-Sleep -Milliseconds 45
        } while ($clock.ElapsedMilliseconds -lt $deadline)
        throw "$step expected '$pattern', last title '$title'"
    }
    function Confirm-TransferContents([string]$directory, [string]$expectedConflict) {
        if (-not [IO.Directory]::Exists((Join-Path $directory '中文 目录/empty')) -or
            [IO.File]::ReadAllText((Join-Path $directory '中文 目录/内容.txt')) -cne 'nested' -or
            [IO.File]::ReadAllText((Join-Path $directory 'file 📁.txt')) -cne 'file' -or
            [IO.File]::ReadAllText((Join-Path $directory 'conflict.txt')) -cne $expectedConflict) {
            throw "Unexpected contents in $directory"
        }
    }
    Confirm-TransferStep 'root' 'Atlas GPUI \| 4/4 \|'
    Send-TransferKey 0x24 0x147 # Home, A-source
    Send-TransferKey 0x0d 0x1c
    Confirm-TransferStep 'source' 'Atlas GPUI \| 3/3 \|'
    Send-TransferKey 0x7a 0x57 # F11 -> Ctrl+A
    Send-TransferKey 0x76 0x41 # F7 -> Ctrl+C
    Send-TransferKey 0x08 0x0e # Backspace
    Confirm-TransferStep 'parent' 'Atlas GPUI \| 4/4 \|'
    Send-TransferKey 0x24 0x147
    Send-TransferKey 0x28 0x150
    Send-TransferKey 0x0d 0x1c
    Confirm-TransferStep 'safe destination' 'Atlas GPUI \| 1/1 \|'
    [AtlasGpuiProbe]::Click($hwnd, $app.Id, 325, 98)
    Confirm-TransferStep 'transfer settings' 'transfer=Safe verify=false'
    [AtlasGpuiProbe]::Click($hwnd, $app.Id, 815, 153)
    Confirm-TransferStep 'enable SHA-256' 'transfer=Safe verify=true'
    Send-TransferKey 0x77 0x42 # F8 -> Ctrl+V
    Confirm-TransferStep 'safe paste' '3/3 .*transfer=Safe verify=true copying=false failed=false'
    Confirm-TransferContents $safe 'destination'

    Send-TransferKey 0x08 0x0e
    Confirm-TransferStep 'parent again' 'Atlas GPUI \| 4/4 \|'
    Send-TransferKey 0x24 0x147
    Send-TransferKey 0x28 0x150
    Send-TransferKey 0x28 0x150
    Send-TransferKey 0x0d 0x1c
    Confirm-TransferStep 'Robocopy destination' 'Atlas GPUI \| 1/1 \|'
    [AtlasGpuiProbe]::Click($hwnd, $app.Id, 905, 153)
    Confirm-TransferStep 'switch to Robocopy' 'transfer=Robocopy verify=false'
    Send-TransferKey 0x77 0x42
    Confirm-TransferStep 'Robocopy paste' '3/3 .*transfer=Robocopy verify=false copying=false failed=false'
    Confirm-TransferContents $robo 'destination'
    Confirm-TransferContents $source 'source'
    Write-Host 'PASS private multi-selection, verified safe paste, Robocopy, conflict skip, original contents'
}
