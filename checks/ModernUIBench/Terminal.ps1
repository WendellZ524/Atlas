#Requires -Version 7.2
[CmdletBinding()]
param([string]$Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe', [int]$TimeoutSeconds=35)
. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Gpui
$folder = New-ProbeFolder 'terminalcheck'
$inner = New-Item -ItemType Directory -Path (Join-Path $folder '中文 目录')
[IO.File]::WriteAllText((Join-Path $inner.FullName 'leaf.txt'), 'child')
[IO.File]::WriteAllText((Join-Path $inner.FullName 'stay.md'), 'original')
[IO.File]::WriteAllText((Join-Path $inner.FullName 'note.md'), 'original')
[IO.File]::WriteAllText((Join-Path $folder 'atlas-check.txt'), 'Atlas transfer check')
Invoke-GpuiProbe $Gpui $folder @{grid=$false;find=$false;terminalCheck=$true;method='Native GPUI, ConPTY, Git Bash, private clipboard, targeted window messages'} {
    param($app, $hwnd, $clock, $steps)
    function Send-Key([int]$vk,[int]$scan) {
        [AtlasGpuiProbe]::Key($hwnd,$app.Id,$vk,$scan)
        Start-Sleep -Milliseconds 140
    }
    function Send-Text([string]$text) {
        foreach ($unit in $text.ToCharArray()) {
            [AtlasGpuiProbe]::Post($hwnd,$app.Id,0x102,[int]$unit,1)
        }
    }
    function Send-Line([string]$text) {
        Send-Text $text
        Send-Key 0x0d 0x1c
    }
    function Confirm-Probe([string]$stage,[string]$pattern,[int]$seconds=5) {
        $deadline=$clock.ElapsedMilliseconds+1000*$seconds
        do {
            if ($app.HasExited) {throw "Test window exited during $stage"}
            $caption=[AtlasGpuiProbe]::Caption($hwnd,$app.Id)
            if ($caption -match 'shell=failed') {throw "Terminal error. $caption"}
            if ($caption -match $pattern) {
                $steps.Add([ordered]@{step=$stage;title=$caption;elapsedMs=$clock.ElapsedMilliseconds})
                Write-Host "$stage $caption"
                return
            }
            Start-Sleep -Milliseconds 35
        } while ($clock.ElapsedMilliseconds -lt $deadline)
        throw "$stage failed. $caption"
    }
    function Send-Interrupt {
        $prior=[AtlasGpuiProbe]::Caption($hwnd,$app.Id)
        if ($prior -notmatch 'prompts=(\d+)') {throw "Prompt state missing. $prior"}
        $prompt=[int]$Matches[1]
        Send-Key 0x76 0x41
        Confirm-Probe 'Bash ready after interrupt' "prompts=(?!$prompt\b)\d+"
    }
    function Select-Output([string]$marker, [switch]$Copy) {
        # Hit-test the real painted row. Mouse messages go only to the probe HWND.
        $caption=[AtlasGpuiProbe]::Caption($hwnd,$app.Id)
        if ($caption -notmatch "out=$marker \| hit=(\d+),(\d+),(\d+)") {throw "Missing hit position $caption"}
        $start=[int]$Matches[1] -bor ([int]$Matches[2] -shl 16)
        $end=[int]$Matches[3] -bor ([int]$Matches[2] -shl 16)
        [AtlasGpuiProbe]::Post($hwnd,$app.Id,0x200,0,$start)
        [AtlasGpuiProbe]::Post($hwnd,$app.Id,0x201,1,$start)
        [AtlasGpuiProbe]::Post($hwnd,$app.Id,0x200,1,$end)
        [AtlasGpuiProbe]::Post($hwnd,$app.Id,0x202,0,$end)
        Confirm-Probe 'native drag selection' "sel=$($marker.Length)\b"
        if ($Copy) {
            [AtlasGpuiProbe]::Post($hwnd,$app.Id,0x204,2,$end)
            [AtlasGpuiProbe]::Post($hwnd,$app.Id,0x205,0,$end)
            Confirm-Probe 'right click copies' "clip=$($marker.Length)\b"
        }
    }
    function Confirm-Size([string]$step,[int]$id) {
        Start-Sleep -Milliseconds 200
        Send-Line ("printf 'ATLAS_" + $id + '_%s\n'' "$(stty size)"')
        Confirm-Probe $step "size=(\d+)x(\d+) .*out=ATLAS_$($id)_\2 \1\b"
    }

    # F7/F8/F9 dispatch Ctrl+C, Ctrl+V and Ctrl+backquote to GPUI. No global keys.
    Confirm-Probe 'start' '2/2 .*shell=ready .*focus=true' $TimeoutSeconds
    Send-Line "cd '中文 目录' && printf 'ATLAS_%s\n' LINKED"
    Confirm-Probe 'linked' '3/3 .*focus=true .*out=ATLAS_LINKED '
    Send-Text "printf 'ATLAS_%s\n' EDIxT"
    Send-Key 0x25 0x14b
    Send-Key 0x25 0x14b
    Send-Key 0x2e 0x153
    Send-Key 0x0d 0x1c
    Confirm-Probe 'Delete edits terminal text' 'out=ATLAS_EDIT '
    Send-Text 'false && '
    Start-Sleep -Milliseconds 120
    Send-Interrupt
    Send-Line "printf 'ATLAS_%s\n' SELECTED"
    Confirm-Probe 'Ctrl+C cancels input' 'out=ATLAS_SELECTED '
    Select-Output 'ATLAS_SELECTED' -Copy
    Send-Text "printf 'ATLAS_PASTE_%s\n' "
    Send-Key 0x77 0x42
    Send-Key 0x0d 0x1c
    Confirm-Probe 'text paste' 'out=ATLAS_PASTE_ATLAS_SELECTED '
    Send-Line "printf 'ATLAS_%s\n' BUSY; sleep 20"
    Confirm-Probe 'foreground command' 'out=ATLAS_BUSY '
    Start-Sleep -Milliseconds 250
    Select-Output 'ATLAS_BUSY'
    Send-Interrupt
    Send-Line "printf 'ATLAS_%s\n' RESUMED"
    Confirm-Probe 'interrupt with selection' 'out=ATLAS_RESUMED '
    Send-Line "cd .. && printf 'ATLAS_%s\n' PARENT"
    Confirm-Probe 'returned to parent' '2/2 .*focus=true .*out=ATLAS_PARENT '
    Send-Key 0x78 0x43
    Confirm-Probe 'collapse' 'shell=ready .*hidden=true .*focus=false'
    [AtlasGpuiProbe]::Click($hwnd,$app.Id,145,98)
    Confirm-Probe 'reopen' 'shell=ready .*hidden=false .*focus=true'
    $initial=$steps[$steps.Count-1].title
    if ($initial -notmatch 'size=(\d+)x(\d+)') { throw "Missing initial terminal dimensions. $initial" }
    $cols=[int]$Matches[1]
    $rows=[int]$Matches[2]
    [AtlasGpuiProbe]::ResizeBy($hwnd,$app.Id,-160)
    Confirm-Size 'narrow window' 1
    if ($steps[$steps.Count-1].title -notmatch 'size=(\d+)x' -or [int]$Matches[1] -ge $cols) { throw 'Expected fewer columns' }
    [AtlasGpuiProbe]::ResizeBy($hwnd,$app.Id,160)
    Confirm-Size 'restore window' 2
    if ($steps[$steps.Count-1].title -notmatch "size=$($cols)x$rows\b") {throw 'Window did not restore'}
    # Click the file area with the terminal still visible.
    [AtlasGpuiProbe]::Click($hwnd,$app.Id,720,181)
    # The probe maps F7 and F8 to GPUI Ctrl+C / Ctrl+V, isolated from system keyboard state.
    Send-Key 0x23 0x14f # End selects atlas-check.txt
    Send-Key 0x76 0x41 # copy
    Send-Key 0x24 0x147 # Home selects folder
    Send-Key 0x0d 0x1c
    Confirm-Probe 'destination' '3/3 .*focus=false'
    [AtlasGpuiProbe]::Click($hwnd,$app.Id,164,33)
    Start-Sleep -Milliseconds 200
    foreach ($unit in '.txt'.ToCharArray()) {
        [AtlasGpuiProbe]::Post($hwnd, $app.Id, 0x102, [int]$unit, 1)
    }
    Confirm-Probe 'filter destination' '1/3 \| \.txt \| .*focus=false'
    Send-Key 0x0d 0x1c # enter returns focus to files
    Send-Key 0x24 0x147 # select leaf.txt
    Send-Key 0x77 0x42 # paste
    Confirm-Probe 'paste preserves filter and selection' '2/4 \| \.txt \| .*shell=ready .*hidden=false .*selected=1\b'
    $target=Join-Path $inner.FullName 'atlas-check.txt'
    if ([IO.File]::ReadAllText($target) -ne 'Atlas transfer check' -or
        [IO.File]::ReadAllText((Join-Path $folder 'atlas-check.txt')) -ne 'Atlas transfer check' -or
        [IO.File]::ReadAllText((Join-Path $inner.FullName 'note.md')) -ne 'original' -or
        [IO.File]::ReadAllText((Join-Path $inner.FullName 'stay.md')) -ne 'original' -or
        [IO.File]::ReadAllText((Join-Path $inner.FullName 'leaf.txt')) -ne 'child') { throw 'File content mismatch' }
    Write-Host "PASS file focus and direct paste"
    [AtlasGpuiProbe]::Click($hwnd,$app.Id,82,525)
    Confirm-Probe 'expanded terminal' "size=$($cols)x(?!$rows\b)\d+ .*hidden=false"
    [AtlasGpuiProbe]::Click($hwnd,$app.Id,720,474)
    Confirm-Probe 'return focus to terminal' 'shell=ready .*focus=true'
    Confirm-Size 'enlarge' 3
    if ($steps[$steps.Count-1].title -notmatch 'size=\d+x(\d+)' -or [int]$Matches[1] -le $rows) {throw 'Expected more rows'}
    [AtlasGpuiProbe]::Click($hwnd,$app.Id,122,380)
    Confirm-Probe 'request end' 'confirm=true'
    [AtlasGpuiProbe]::Click($hwnd,$app.Id,122,380)
    Confirm-Probe 'stop' 'shell=closed'
    [AtlasGpuiProbe]::Click($hwnd,$app.Id,145,98)
    Confirm-Probe 'new terminal after full stop' 'shell=ready .*hidden=false'
    [AtlasGpuiProbe]::Click($hwnd,$app.Id,243,98)
    Confirm-Probe 'analysis with terminal open' 'analysis=ready .*method=目录扫描'
    Send-Key 0x1b 0x01
    Confirm-Probe 'return from analysis with shell alive' 'shell=ready .*hidden=false'

    # A shell in a hidden tab must never capture the new tab's keystrokes.
    [AtlasGpuiProbe]::Click($hwnd,$app.Id,720,690)
    Start-Sleep -Milliseconds 300
    Send-Line 'sleep 1.5 && cd ..'
    [AtlasGpuiProbe]::Click($hwnd,$app.Id,720,181)
    Send-Key 0x7b 0x58
    Confirm-Probe 'new tab in child directory' '4/4 .*shell=closed.*tabs=2'
    Start-Sleep -Milliseconds 2200
    Send-Key 0x70 0x3b
    Confirm-Probe 'hidden shell cannot steal zoom keystroke' '4/4 .*shell=closed.*zoom=1'
    Send-Key 0x72 0x3d
    Confirm-Probe 'shell tab followed cd to parent' '2/2 .*shell=ready'
}
