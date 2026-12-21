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
$ordinary = Join-Path $fixture 'D-ordinary'
[void][IO.Directory]::CreateDirectory((Join-Path $source '中文 目录/empty'))
[IO.File]::WriteAllText((Join-Path $source '中文 目录/内容.txt'), 'nested')
[IO.File]::WriteAllText((Join-Path $source 'file 📁.txt'), 'file')
[IO.File]::WriteAllText((Join-Path $source 'conflict.txt'), 'source')
[IO.File]::WriteAllText((Join-Path $fixture 'marker.txt'), 'root')
foreach ($destination in $safe, $robo, $ordinary) {
    [void][IO.Directory]::CreateDirectory($destination)
    [IO.File]::WriteAllText((Join-Path $destination 'conflict.txt'), 'destination')
}

Invoke-GpuiProbe $Gpui $fixture @{
    desktopCheck = $true
    grid = $false
    find = $false
    method = 'Private Ctrl+A/C/V, duplicate names, Ctrl+Shift+V with SHA-256 and Robocopy, cancel, skip, keep both, confirm replacement'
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
                # The verification runner reserves lines starting with SKIP for skipped checks.
                Write-Host "[Transfer] $step -> $title"
                Start-Sleep -Milliseconds 100
                return
            }
            Start-Sleep -Milliseconds 45
        } while ($clock.ElapsedMilliseconds -lt $deadline)
        throw "$step expected '$pattern', last title '$title'"
    }
    function Confirm-TransferContents([string]$directory, [string]$expectedConflict, [string]$suffix = '') {
        if (-not [IO.Directory]::Exists((Join-Path $directory "中文 目录$suffix/empty")) -or
            [IO.File]::ReadAllText((Join-Path $directory "中文 目录$suffix/内容.txt")) -cne 'nested' -or
            [IO.File]::ReadAllText((Join-Path $directory "file 📁$suffix.txt")) -cne 'file' -or
            [IO.File]::ReadAllText((Join-Path $directory "conflict$suffix.txt")) -cne $expectedConflict) {
            throw "Unexpected contents in $directory (suffix '$suffix')"
        }
    }
    function Open-TransferDestination([int]$index, [string]$name) {
        Send-TransferKey 0x08 0x0e # Backspace
        Confirm-TransferStep "parent before $name" 'Atlas GPUI \| 5/5 \|'
        Send-TransferKey 0x24 0x147 # Home
        for ($i = 0; $i -lt $index; $i++) { Send-TransferKey 0x28 0x150 }
        Send-TransferKey 0x0d 0x1c
        Confirm-TransferStep "$name destination" 'Atlas GPUI \| 1/1 \|'
    }
    $plain = 'transfer=Safe verify=false copying=false failed=false mode='
    Confirm-TransferStep 'root' 'Atlas GPUI \| 5/5 \|'
    Send-TransferKey 0x24 0x147 # Home, A-source
    Send-TransferKey 0x0d 0x1c
    Confirm-TransferStep 'source' 'Atlas GPUI \| 3/3 \|'
    Send-TransferKey 0x7a 0x57 # F11 -> Ctrl+A
    Send-TransferKey 0x76 0x41 # F7 -> Ctrl+C
    Send-TransferKey 0x77 0x42 # F8 -> Ctrl+V
    Confirm-TransferStep 'duplicate in place' "6/6 .*${plain}idle"
    Confirm-TransferContents $source 'source' ' - 副本'
    Send-TransferKey 0x77 0x42
    Confirm-TransferStep 'repeat duplicate' "9/9 .*${plain}idle"
    Confirm-TransferContents $source 'source' ' - 副本 (2)'

    Open-TransferDestination 1 'safe'
    Send-TransferKey 0x7d 0x65 # F14 -> Ctrl+Shift+V
    Confirm-TransferStep 'advanced paste' "${plain}advanced"
    [AtlasGpuiProbe]::Click($hwnd, $app.Id, 815, 153)
    Confirm-TransferStep 'enable SHA-256' 'transfer=Safe verify=true .*mode=advanced'
    Send-TransferKey 0x0d 0x1c # Enter runs the advanced paste
    Confirm-TransferStep 'verified paste skips existing' '3/3 .*transfer=Safe verify=true copying=false failed=false mode=idle'
    Confirm-TransferContents $safe 'destination'

    Send-TransferKey 0x77 0x42
    Confirm-TransferStep 'ordinary paste forgets verification' "${plain}conflict"
    Send-TransferKey 0x1b 0x01 # Esc
    Confirm-TransferStep 'dismiss conflict' 'mode=idle'
    Open-TransferDestination 2 'Robocopy'
    Send-TransferKey 0x7d 0x65
    Confirm-TransferStep 'fresh advanced paste' "${plain}advanced"
    [AtlasGpuiProbe]::Click($hwnd, $app.Id, 905, 153)
    Confirm-TransferStep 'switch to Robocopy' 'transfer=Robocopy verify=false .*mode=advanced'
    Send-TransferKey 0x0d 0x1c
    Confirm-TransferStep 'Robocopy skips existing' '3/3 .*transfer=Robocopy verify=false copying=false failed=false mode=idle'
    Confirm-TransferContents $robo 'destination'

    Open-TransferDestination 3 'ordinary paste'
    Send-TransferKey 0x77 0x42
    Confirm-TransferStep 'ordinary paste forgets Robocopy' "1/1 .*${plain}conflict"
    Send-TransferKey 0x1b 0x01
    Confirm-TransferStep 'cancel whole batch' '1/1 .*mode=idle'
    if ([IO.Directory]::GetFileSystemEntries($ordinary).Length -ne 1 -or
        [IO.File]::ReadAllText((Join-Path $ordinary 'conflict.txt')) -cne 'destination') {
        throw 'Cancel must not write even the non-conflicting items'
    }

    Send-TransferKey 0x77 0x42
    Confirm-TransferStep 'ask again after cancel' "${plain}conflict"
    Send-TransferKey 0x32 0x03 # 2 skips existing
    Confirm-TransferStep 'skip only conflicts' "3/3 .*${plain}idle"
    Confirm-TransferContents $ordinary 'destination'

    Send-TransferKey 0x77 0x42
    Confirm-TransferStep 'ask again after skip' "${plain}conflict"
    Send-TransferKey 0x31 0x02 # 1 keeps both
    Confirm-TransferStep 'keep both files and directories' "6/6 .*${plain}idle"
    Confirm-TransferContents $ordinary 'destination'
    Confirm-TransferContents $ordinary 'source' ' - 副本'

    Send-TransferKey 0x77 0x42
    Confirm-TransferStep 'ask again after keeping both' "${plain}conflict"
    Send-TransferKey 0x33 0x04 # 3 asks for explicit replacement confirmation
    Confirm-TransferStep 'replacement still pending' 'mode=replace'
    Confirm-TransferContents $ordinary 'destination'
    Send-TransferKey 0x0d 0x1c
    Confirm-TransferStep 'confirmed replacement' "6/6 .*${plain}idle"
    Confirm-TransferContents $ordinary 'source'
    Confirm-TransferContents $ordinary 'source' ' - 副本'
    Confirm-TransferContents $source 'source'
    Confirm-TransferContents $source 'source' ' - 副本'
    Write-Host 'PASS in-place duplicates, one-shot advanced options, cancel, skip, keep both and confirmed replacement'
}
