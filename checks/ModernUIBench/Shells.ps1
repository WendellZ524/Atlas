#Requires -Version 7.2
# Switch shells inside the real GPUI dock. Requires Git Bash and Windows PowerShell.
[CmdletBinding()]
param([string]$Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe')
. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Gpui
$folder = New-ProbeFolder 'shellcheck'
$child = [IO.Directory]::CreateDirectory((Join-Path $folder '中文 目录'))
foreach ($file in 'leaf.txt', 'stay.md') {
    [IO.File]::WriteAllText((Join-Path $child.FullName $file), 'child')
}
$hasPwsh = (Test-Path -LiteralPath "$env:ProgramFiles\PowerShell\7\pwsh.exe") -or
    [bool](Get-Command pwsh.exe -CommandType Application -ErrorAction SilentlyContinue)
$settings = @{grid=$false;find=$false;terminalCheck=$true;method='Native GPUI shell switching with isolated ConPTY and probe clipboard'}
Invoke-GpuiProbe $Gpui $folder $settings {
    param($app, $hwnd, $clock, $steps)
    function Send-Line([string]$line) {
        foreach ($unit in $line.ToCharArray()) {
            [AtlasGpuiProbe]::Post($hwnd, $app.Id, 0x102, [int]$unit, 1)
        }
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x0d, 0x1c)
    }
    function Confirm-Probe([string]$stage, [string]$pattern, [int]$seconds=6) {
        $deadline = $clock.ElapsedMilliseconds + 1000 * $seconds
        do {
            if ($app.HasExited) {throw "Window exited during $stage"}
            $caption = [AtlasGpuiProbe]::Caption($hwnd, $app.Id)
            if ($caption -match 'shell=failed') {throw "Terminal error. $caption"}
            if ($caption -match $pattern) {
                $steps.Add([ordered]@{step=$stage;title=$caption;elapsedMs=$clock.ElapsedMilliseconds})
                Write-Host "PASS $stage"
                return
            }
            Start-Sleep -Milliseconds 40
        } while ($clock.ElapsedMilliseconds -lt $deadline)
        throw "$stage failed. $caption"
    }
    function Send-Interrupt {
        $caption = [AtlasGpuiProbe]::Caption($hwnd, $app.Id)
        if ($caption -notmatch 'prompts=(\d+)') { throw "Prompt state missing. $caption" }
        $n = [int]$Matches[1]
        # F7 maps to Ctrl+C only inside --terminal-check.
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x76, 0x41)
        Confirm-Probe 'Interrupt foreground command' "prompts=(?!$n\b)\d+"
    }
    function Select-Engine([int]$rightDip) {
        [AtlasGpuiProbe]::Click($hwnd, $app.Id, $rightDip, 525)
    }

    Confirm-Probe 'Default Git Bash' '1/1 .*shell=ready .*engine=Bash .*focus=true' 30
    Send-Line "printf 'ATLAS_%s\n' ACTIVE; sleep 30"
    Confirm-Probe 'Live Bash job' 'out=ATLAS_ACTIVE '
    Select-Engine 865
    Confirm-Probe 'Prompt before switching' 'confirm=true .*engine=Bash .*out=ATLAS_ACTIVE '
    # Check narrow layout. The rightmost buttons stay anchored to the edge.
    [AtlasGpuiProbe]::ResizeBy($hwnd, $app.Id, -400)
    Confirm-Probe 'Compact shell header' 'size=\d{2}x\d+ .*confirm=true'
    Start-Sleep -Milliseconds 150
    Select-Engine 224
    Confirm-Probe 'Cancel switch, keep job' 'confirm=false .*engine=Bash .*focus=true .*out=ATLAS_ACTIVE '
    Send-Interrupt
    [AtlasGpuiProbe]::ResizeBy($hwnd, $app.Id, 400)
    Confirm-Probe 'Restore shell header' 'size=\d{3}x\d+'
    $engines = [ordered]@{}
    if ($hasPwsh) { $engines.PowerShell = 865 }
    $engines.WindowsPowerShell = if ($hasPwsh) { 755 } else { 865 }
    foreach ($engine in $engines.Keys) {
        Select-Engine $engines[$engine]
        Confirm-Probe "Confirm before switching to $engine" 'confirm=true'
        Select-Engine 140
        Confirm-Probe "$engine started" "shell=ready .*confirm=false .*engine=$engine .*focus=true" 30
        Send-Line 'cd ''中文 目录''; ''ATLAS_'' + $PSVersionTable.PSVersion.Major'
        $version = if ($engine -eq 'PowerShell') { 7 } else { 5 }
        Confirm-Probe "$engine follows cd" "2/2 .*focus=true .*out=ATLAS_$version "
        Send-Line '$back = $pwd.ProviderPath; cd HKCU:\; ''ATLAS_''+''REGISTRY'''
        Confirm-Probe "$engine ignores registry provider" '2/2 .*out=ATLAS_REGISTRY '
        Send-Line '$null = Set-Location -LiteralPath $back; cd ..; ''ATLAS_''+''BACK'''
        Confirm-Probe "$engine returns to filesystem" '1/1 .*focus=true .*out=ATLAS_BACK '
        [AtlasGpuiProbe]::ResizeBy($hwnd, $app.Id, -100)
        Start-Sleep -Milliseconds 300
        Send-Line '''ATLAS_'' + [Console]::WindowWidth + '' '' + [Console]::WindowHeight'
        Confirm-Probe "$engine resize" 'size=(\d+)x(\d+) .*out=ATLAS_\1 \2 '
        [AtlasGpuiProbe]::ResizeBy($hwnd, $app.Id, 100)
        Start-Sleep -Milliseconds 200
        Send-Line "'ATLAS_'+'BUSY'; Start-Sleep -Seconds 30"
        Confirm-Probe "$engine foreground task" 'out=ATLAS_BUSY '
        Start-Sleep -Milliseconds 200
        Send-Interrupt
        Send-Line "'ATLAS_'+'RESUMED'"
        Confirm-Probe "$engine is usable after Ctrl+C" 'out=ATLAS_RESUMED '
    }
    Select-Engine 955
    Confirm-Probe 'Confirm before returning to Bash' 'confirm=true .*engine=WindowsPowerShell '
    Select-Engine 140
    Confirm-Probe 'Back to Git Bash' 'shell=ready .*engine=Bash .*focus=true' 30
}
