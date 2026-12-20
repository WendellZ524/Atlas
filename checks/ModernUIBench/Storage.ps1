#Requires -Version 7.2
# Run the real, read-only inventory. Probe mode stops before scanning a drive or elevating.
[CmdletBinding()]
param([string]$Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe')
. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Gpui
$folder = New-ProbeFolder 'storagecheck'
[IO.File]::WriteAllText((Join-Path $folder 'fixture.txt'), 'unchanged')
$settings = @{grid=$false;find=$false;desktopCheck=$true;method='Native GPUI volume inventory, no volume traversal'}
Invoke-GpuiProbe $Gpui $folder $settings {
    param($app, $hwnd, $clock, $steps)
    function Send-Key([int]$vk,[int]$scan) {
        [AtlasGpuiProbe]::Key($hwnd,$app.Id,$vk,$scan)
    }
    function Confirm-Probe([string]$stage, [string]$pattern, [int]$seconds=6) {
        $deadline = $clock.ElapsedMilliseconds + 1000 * $seconds
        do {
            if ($app.HasExited) {throw "Window exited during $stage"}
            $caption = [AtlasGpuiProbe]::Caption($hwnd, $app.Id)
            if ($caption -match 'storage=error') {throw "Inventory failed. $caption"}
            if ($caption -match $pattern) {
                $steps.Add([ordered]@{step=$stage;title=$caption;elapsedMs=$clock.ElapsedMilliseconds})
                Write-Host "PASS $stage"
                return
            }
            Start-Sleep -Milliseconds 45
        } while ($clock.ElapsedMilliseconds -lt $deadline)
        throw "$stage failed. $caption"
    }
    Confirm-Probe 'File list' '1/1 .*shell=closed'
    # F10 maps to Ctrl+4 only in the isolated probe.
    Send-Key 0x79 0x44
    Confirm-Probe 'Ctrl+4 opens inventory' 'storage=(loading|ready)'
    Send-Key 0x1b 0x01
    Confirm-Probe 'Esc returns to files during detection' '1/1 .*shell=closed'
    [AtlasGpuiProbe]::Click($hwnd, $app.Id, 1145, 785)
    Confirm-Probe 'Sidebar opens inventory' 'storage=ready .*rows=[1-9]\d* .*selected=\d+' 35
    if ($steps[-1].title -notmatch 'rows=(\d+)') {throw 'Inventory row count is missing'}
    $selected = [int]$Matches[1] - 1
    Send-Key 0x23 0x14f
    Confirm-Probe 'Keyboard selects last volume' "storage=ready .*selected=$selected\b"
    Send-Key 0x74 0x3f
    Confirm-Probe 'F5 reloads volumes' 'storage=loading'
    Confirm-Probe 'Selection survives refresh' "storage=ready .*selected=$selected\b" 35
    Send-Key 0x1b 0x01
    Confirm-Probe 'Esc restores file list' '1/1 .*shell=closed'
    Send-Key 0x79 0x44
    Confirm-Probe 'Reopen with current drive selected' 'storage=ready .*rows=[1-9]' 35
    [AtlasGpuiProbe]::Click($hwnd, $app.Id, 884, 778)
    Confirm-Probe 'Drive routed to analyzer without scanning' 'analysis=probe stopped before '
    Send-Key 0x1b 0x01
    Confirm-Probe 'Esc closes analysis' '1/1 .*shell=closed'
}
