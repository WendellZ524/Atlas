#Requires -Version 7.2
[CmdletBinding()]
param([string]$Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe')
. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Gpui
$root = New-ProbeFolder 'workspace'
$child = [IO.Directory]::CreateDirectory((Join-Path $root '目标'))
[IO.File]::WriteAllText((Join-Path $root '源.txt'),'copy across tabs')
Invoke-GpuiProbe $Gpui $root @{desktopCheck=$true;grid=$false;find=$false;method='Tabs, split, cross-pane copy and independent zoom'} {
    param($app,$hwnd,$clock,$steps)
    function Send-WorkspaceKey([int]$vk,[int]$scan) {
        [AtlasGpuiProbe]::Key($hwnd,$app.Id,$vk,$scan)
        Start-Sleep -Milliseconds 120
    }
    function Assert-Workspace([string]$stage,[int]$items,[int]$tabs,[string]$split,[int]$zoom=0) {
        $until=$clock.ElapsedMilliseconds+6000
        do {
            if ($app.HasExited) {throw "Unexpected exit during $stage"}
            $title=[AtlasGpuiProbe]::Caption($hwnd,$app.Id)
            if ($title.StartsWith("Atlas GPUI | $items/$items | ") -and $title.EndsWith("tabs=$tabs | split=$split | zoom=$zoom")) {
                $steps.Add([ordered]@{step=$stage;title=$title})
                Write-Host $stage $title
                return
            }
            Start-Sleep -Milliseconds 45
        } while ($clock.ElapsedMilliseconds -lt $until)
        throw "Unexpected workspace after $stage. $title"
    }
    Assert-Workspace 'root' 2 1 false
    Send-WorkspaceKey 0x7b 0x58 # Ctrl+T
    Assert-Workspace 'new tab' 2 2 false
    Send-WorkspaceKey 0x24 0x147
    Send-WorkspaceKey 0x0d 0x1c
    Assert-Workspace 'second tab enters child' 0 2 false
    Send-WorkspaceKey 0x72 0x3d # Ctrl+Tab
    Assert-Workspace 'return to source tab' 2 2 false
    Send-WorkspaceKey 0x75 0x40
    Assert-Workspace 'two independent panes' 2 2 true
    Send-WorkspaceKey 0x23 0x14f
    [AtlasGpuiProbe]::Click($hwnd,$app.Id,852,136)
    $until=$clock.ElapsedMilliseconds+6000
    $file=Join-Path $child.FullName '源.txt'
    while (!(Test-Path -LiteralPath $file) -and $clock.ElapsedMilliseconds -lt $until) {Start-Sleep -Milliseconds 45}
    if ([IO.File]::ReadAllText($file) -cne 'copy across tabs') { throw 'Unexpected contents' }
    Start-Sleep -Milliseconds 300
    Send-WorkspaceKey 0x72 0x3d
    Assert-Workspace 'other pane sees the copied file' 1 2 true
    Send-WorkspaceKey 0x75 0x40
    Assert-Workspace 'keep active pane on collapse' 1 2 false
    foreach ($level in 1..4) {
        Send-WorkspaceKey 0x70 0x3b # Ctrl+=
        Assert-Workspace "zoom $level" 1 2 false $level
    }
    Send-WorkspaceKey 0x73 0x3e # Ctrl+W
    Assert-Workspace 'close tab and restore source zoom' 2 1 false
}
