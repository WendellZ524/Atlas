#Requires -Version 7.2
# Only the private probe selection and newly created directories are used here.
[CmdletBinding()]
param([Alias('Exe')][string]$Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe')
. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Gpui

$fixture = New-ProbeFolder 'cut'
$source = Join-Path $fixture 'source'
$target = Join-Path $fixture 'target'
$null = [IO.Directory]::CreateDirectory((Join-Path $source '目录'))
$null = [IO.Directory]::CreateDirectory($target)
[IO.File]::WriteAllText((Join-Path $fixture 'fixture.txt'), 'sentinel')
[IO.File]::WriteAllText((Join-Path $source '目录\nested.txt'), 'nested')
[IO.File]::WriteAllText((Join-Path $source '中文.txt'), 'original')
$settings = @{
    desktopCheck = $true
    grid = $false
    find = $false
    method = 'GPUI Ctrl+X, Ctrl+V, cancel, click to confirm. Private clipboard, fixture-only same-volume Windows Shell move.'
}
$oldRoot = $env:ATLAS_GPUI_FILE_OPS_ROOT
try {
    $env:ATLAS_GPUI_FILE_OPS_ROOT = $target
    Invoke-GpuiProbe $Gpui $fixture $settings {
        param($app, $hwnd, $clock, $steps)
        function Confirm-CutStep([string]$step, [string]$prefix) {
            $deadline = $clock.ElapsedMilliseconds + 9000
            do {
                if ($app.HasExited) { throw "Atlas exited during $step" }
                $title = [AtlasGpuiProbe]::Caption($hwnd, $app.Id)
                if ($title.StartsWith("Atlas GPUI | $prefix", [StringComparison]::Ordinal)) {
                    $steps.Add([ordered]@{step=$step; title=$title; elapsedMs=$clock.ElapsedMilliseconds})
                    Write-Host "$step -> $title"
                    Start-Sleep -Milliseconds 150
                    return
                }
                Start-Sleep -Milliseconds 40
            } while ($clock.ElapsedMilliseconds -lt $deadline)
            throw "$step expected '$prefix', last title '$title'"
        }
        function Send-CutKey([int]$vk, [int]$scan) {
            [AtlasGpuiProbe]::Key($hwnd, $app.Id, $vk, $scan)
            Start-Sleep -Milliseconds 155
        }
        function Confirm-OnlyIn([string]$current, [string]$other) {
            if ([IO.File]::ReadAllText((Join-Path $current '目录\nested.txt')) -cne 'nested' -or
                [IO.File]::ReadAllText((Join-Path $current '中文.txt')) -cne 'original' -or
                [IO.Directory]::Exists((Join-Path $other '目录')) -or
                [IO.File]::Exists((Join-Path $other '中文.txt'))) {
                throw 'Files missing, copied instead of moved, or changed'
            }
        }

        Confirm-CutStep 'fixture root' '3/3 |'
        Send-CutKey 0x24 0x147
        Send-CutKey 0x0d 0x1c
        Confirm-CutStep 'source' '2/2 |'
        Send-CutKey 0x7a 0x57 # F11 -> Ctrl+A
        Send-CutKey 0x7c 0x64 # F13 -> Ctrl+X
        Send-CutKey 0x08 0x0e
        Confirm-CutStep 'parent' '3/3 |'
        Send-CutKey 0x24 0x147
        Send-CutKey 0x28 0x150
        Send-CutKey 0x0d 0x1c
        Confirm-CutStep 'destination' '0/0 |'
        Send-CutKey 0x77 0x42 # F8 -> Ctrl+V
        Confirm-CutStep 'move requires confirmation' 'editor'
        Send-CutKey 0x0d 0x1c
        Confirm-CutStep 'Enter cannot approve move' 'editor'
        Send-CutKey 0x1b 0x01
        Confirm-CutStep 'Esc cancels move' '0/0 |'
        Confirm-OnlyIn $source $target
        Send-CutKey 0x77 0x42
        Confirm-CutStep 'confirm again' 'editor'
        [AtlasGpuiProbe]::Click($hwnd, $app.Id, 60, 33)
        Confirm-CutStep 'one folder and one file moved' '2/2 |'
        Confirm-OnlyIn $target $source
        Send-CutKey 0x77 0x42
        Confirm-CutStep 'the completed cut cannot be replayed' '2/2 |'
        Confirm-OnlyIn $target $source

        # Selection of a new junction must fail before any paste confirmation.
        $null = New-Item -ItemType Junction -Path (Join-Path $source 'link') -Target $target
        Send-CutKey 0x08 0x0e
        Confirm-CutStep 'return to fixture root' '3/3 |'
        Send-CutKey 0x24 0x147
        Send-CutKey 0x0d 0x1c
        Confirm-CutStep 'source now contains only a junction' '1/1 |'
        Send-CutKey 0x24 0x147
        Send-CutKey 0x7c 0x64
        Send-CutKey 0x08 0x0e
        Confirm-CutStep 'fixture after rejected selection' '3/3 |'
        Send-CutKey 0x24 0x147
        Send-CutKey 0x28 0x150
        Send-CutKey 0x0d 0x1c
        Confirm-CutStep 'return to destination' '2/2 |'
        Send-CutKey 0x77 0x42
        Confirm-CutStep 'a junction cannot be cut' '2/2 |'
        Confirm-OnlyIn $target $source
        if (Test-Path -LiteralPath (Join-Path $target 'link')) { throw 'Junction unexpectedly moved' }
    }
} finally {
    $env:ATLAS_GPUI_FILE_OPS_ROOT = $oldRoot
}
