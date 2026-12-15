#Requires -Version 7.2
[CmdletBinding()]
param([string]$Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe', [int]$TimeoutSeconds=35)
. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Gpui
$folder = New-ProbeFolder 'terminalcheck'
$inner = New-Item -ItemType Directory -Path (Join-Path $folder '中文 目录')
[IO.File]::WriteAllText((Join-Path $inner.FullName 'leaf.txt'), 'child')
[IO.File]::WriteAllText((Join-Path $folder 'atlas-check.txt'), 'Atlas transfer check')
Invoke-GpuiProbe $Gpui $folder @{grid=$false;find=$false;terminalCheck=$true;method='Local xterm.js, Git Bash, private test clipboard, GPUI key dispatch'} {
    param($app, $hwnd, $clock, $steps)
    $last = ''
    $linked = $false
    $interrupted=$false
    $pasted=$false
    do {
        if ($app.HasExited) { throw "Exited during terminal check. Last title $last" }
        $title = [AtlasGpuiProbe]::Caption($hwnd, $app.Id)
        if ($title -ne $last) {
            $last=$title
            $steps.Add([ordered]@{title=$title; elapsedMs=$clock.ElapsedMilliseconds})
            Write-Host $title
        }
        if ($title -match 'shell=failed|check=failed') { throw "Terminal error. $title" }
        if ($title -match '1/1 .*shell=ready.*check=linked') { $linked=$true }
        if ($linked -and $title -match 'check=pasted') { $pasted=$true }
        if ($pasted -and $title -match 'check=interrupted') { $interrupted=$true }
        if ($interrupted -and $title -match '2/2 .*check=files .*hidden=true') { break }
        Start-Sleep -Milliseconds 35
    } while ($clock.Elapsed.TotalSeconds -lt $TimeoutSeconds)
    if (!$interrupted -or $last -notmatch '2/2 .*check=files .*hidden=true') {throw "Shell did not return focus. $last"}
    function Send-Key([int]$vk,[int]$scan){
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, $vk, $scan)
        Start-Sleep -Milliseconds 140
    }
    # The probe maps F7 and F8 to GPUI Ctrl+C / Ctrl+V, isolated from system keyboard state.
    Send-Key 0x23 0x14f # End selects atlas-check.txt
    Send-Key 0x76 0x41 # copy
    Send-Key 0x24 0x147 # Home selects folder
    Send-Key 0x0d 0x1c
    $deadline=$clock.ElapsedMilliseconds+5000
    do{
        $title=[AtlasGpuiProbe]::Caption($hwnd,$app.Id)
        if ($title -match '1/1 .*check=files'){break}
        Start-Sleep -Milliseconds 40
    }while($clock.ElapsedMilliseconds -lt $deadline)
    if ($title -notmatch '1/1 .*check=files'){throw "File-list navigation failed. $title"}
    Send-Key 0x77 0x42 # paste
    $target=Join-Path $inner.FullName 'atlas-check.txt'
    $deadline=$clock.ElapsedMilliseconds+5000
    do{
        $title=[AtlasGpuiProbe]::Caption($hwnd,$app.Id)
        if ($title -match '2/2 .*check=files' -and [IO.File]::Exists($target)){break}
        Start-Sleep -Milliseconds 40
    }while($clock.ElapsedMilliseconds -lt $deadline)
    if ($title -notmatch '2/2 .*check=files' -or [IO.File]::ReadAllText($target) -ne 'Atlas transfer check' -or
        [IO.File]::ReadAllText((Join-Path $folder 'atlas-check.txt')) -ne 'Atlas transfer check' -or
        [IO.File]::ReadAllText((Join-Path $inner.FullName 'leaf.txt')) -ne 'child') { throw "File paste failed. $title" }
    $steps.Add([ordered]@{step='Ctrl+C and Ctrl+V copied without leaving destination';title=$title})
    Write-Host "PASS file focus and direct paste"
    function Confirm-Dock([string]$stage,[string]$pattern) {
        $deadline=$clock.ElapsedMilliseconds+3000
        do{
            $caption=[AtlasGpuiProbe]::Caption($hwnd,$app.Id)
            if ($caption -match $pattern) {
                $steps.Add([ordered]@{step=$stage;title=$caption})
                Write-Host "$stage $caption"
                return
            }
            Start-Sleep -Milliseconds 40
        }while ($clock.ElapsedMilliseconds -lt $deadline)
        throw "$stage failed. $caption"
    }
    # Default lab window at 1240x810 DIP. Only the probe process receives the clicks.
    [AtlasGpuiProbe]::Click($hwnd,$app.Id,145,98)
    Confirm-Dock 'reopen' 'shell=ready .*check=files .*hidden=false'
    [AtlasGpuiProbe]::Click($hwnd,$app.Id,82,525)
    Confirm-Dock 'enlarge' 'shell=ready .*size=\d+x2\d .*hidden=false'
    [AtlasGpuiProbe]::Click($hwnd,$app.Id,122,380)
    Confirm-Dock 'request end' 'confirm=true'
    [AtlasGpuiProbe]::Click($hwnd,$app.Id,122,380)
    Confirm-Dock 'stop' 'shell=closed'
}
