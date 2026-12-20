#Requires -Version 7.2
# Exercise only a fresh fixture. Probe windows cannot launch files or recycle items.
[CmdletBinding()]
param([Alias('Exe')][string]$Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe')

. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Gpui

$fixture = New-ProbeFolder 'fileops'
$original = Join-Path $fixture 'sample.txt'
$renamed = Join-Path $fixture '新文档.txt'
$child = Join-Path $fixture '新目录'
[IO.File]::WriteAllText($original, 'fixture')
$settings = @{
    desktopCheck = $true
    grid = $false
    find = $false
    method = 'Window-local clicks and keys for F2, Delete, Esc, create folder and address navigation. No system key presses or deletion.'
}
$oldRoot = $env:ATLAS_GPUI_FILE_OPS_ROOT
try {
    $env:ATLAS_GPUI_FILE_OPS_ROOT = $fixture
    Invoke-GpuiProbe $Gpui $fixture $settings {
        param($app, $hwnd, $clock, $steps)
        function Confirm-FileStep([string]$step, [string]$prefix) {
            $deadline = $clock.ElapsedMilliseconds + 5000
            do {
                if ($app.HasExited) { throw "Atlas exited during $step" }
                $title = [AtlasGpuiProbe]::Caption($hwnd, $app.Id)
                if ($title.StartsWith("Atlas GPUI | $prefix", [StringComparison]::Ordinal)) {
                    $steps.Add([ordered]@{step=$step; title=$title; elapsedMs=$clock.ElapsedMilliseconds})
                    Write-Host "$step -> $title"
                    Start-Sleep -Milliseconds 160
                    return
                }
                Start-Sleep -Milliseconds 40
            } while ($clock.ElapsedMilliseconds -lt $deadline)
            throw "$step expected '$prefix', last title '$title'"
        }
        function Send-FileText([string]$text) {
            foreach ($unit in $text.ToCharArray()) {
                [AtlasGpuiProbe]::Post($hwnd, $app.Id, 0x102, [int]$unit, 1)
            }
        }
        Confirm-FileStep 'open fixture' '1/1 |'
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x28, 0x150)
        Start-Sleep -Milliseconds 180
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x71, 0x3c)
        Confirm-FileStep 'F2 edits the selected name' 'editor'
        # Delete must act on the selected stem only, preserving the extension.
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x2e, 0x153)
        Send-FileText '新文档'
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x0d, 0x1c)
        Confirm-FileStep 'submit new stem' '1/1 |'
        $deadline = $clock.ElapsedMilliseconds + 5000
        while (-not [IO.File]::Exists($renamed) -and $clock.ElapsedMilliseconds -lt $deadline) {
            Start-Sleep -Milliseconds 40
        }
        if ([IO.File]::Exists($original) -or [IO.File]::ReadAllText($renamed) -cne 'fixture') {
            throw 'Rename lost the file or replaced its contents'
        }
        Start-Sleep -Milliseconds 180
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x28, 0x150)
        Start-Sleep -Milliseconds 180
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x2e, 0x153)
        Confirm-FileStep 'Delete requests confirmation' 'editor'
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x0d, 0x1c)
        Start-Sleep -Milliseconds 180
        Confirm-FileStep 'stray Enter cannot recycle' 'editor'
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x1b, 0x01)
        Confirm-FileStep 'Esc cancels recycle' '1/1 |'
        if ([IO.File]::ReadAllText($renamed) -cne 'fixture') { throw 'Cancel changed a file' }
        [AtlasGpuiProbe]::Click($hwnd, $app.Id, 485, 98)
        Confirm-FileStep 'new folder button' 'editor'
        Send-FileText '新目录'
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x0d, 0x1c)
        Confirm-FileStep 'create Chinese folder' '2/2 |'
        if (-not [IO.Directory]::Exists($child)) { throw 'Folder not created' }
        [AtlasGpuiProbe]::Click($hwnd, $app.Id, 485, 33)
        Confirm-FileStep 'click address' 'editor'
        Send-FileText '新目录'
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x0d, 0x1c)
        Confirm-FileStep 'navigate into newly created directory' '0/0 |'
        [AtlasGpuiProbe]::Click($hwnd, $app.Id, 485, 98)
        Confirm-FileStep 'open second folder editor' 'editor'
        Send-FileText 'outside-root'
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x0d, 0x1c)
        Start-Sleep -Milliseconds 180
        Confirm-FileStep 'probe cannot write outside the exact fixture root' 'editor'
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x1b, 0x01)
        Confirm-FileStep 'cancel blocked write' '0/0 |'
        if ([IO.Directory]::Exists((Join-Path $child 'outside-root'))) { throw 'Probe escaped its fixture root' }
        [AtlasGpuiProbe]::Click($hwnd, $app.Id, 485, 33)
        Confirm-FileStep 'click address in child' 'editor'
        Send-FileText '..'
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x0d, 0x1c)
        Confirm-FileStep 'navigate to parent directory' '2/2 |'
    }
} finally {
    $env:ATLAS_GPUI_FILE_OPS_ROOT = $oldRoot
}
