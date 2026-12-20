#Requires -Version 7.2
# Probe only disposable local files, including a junction entirely inside the fixture.
[CmdletBinding()]
param([Alias('Exe')][string]$Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe')
. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Gpui

$fixture = New-ProbeFolder 'preview'
$inside = [IO.Directory]::CreateDirectory((Join-Path $fixture '02-target'))
[IO.File]::WriteAllText((Join-Path $inside.FullName 'note.txt'), 'fixture')
$null = New-Item -ItemType Junction -Path (Join-Path $fixture '01-link') -Target $inside.FullName
$note = Join-Path $fixture 'a.txt'
[IO.File]::WriteAllText($note, '中文 quick preview')
$bitmap = [Drawing.Bitmap]::new(400, 200)
try {
    $bitmap.SetPixel(4, 2, [Drawing.Color]::Blue)
    $bitmap.Save((Join-Path $fixture 'b.png'), [Drawing.Imaging.ImageFormat]::Png)
} finally { $bitmap.Dispose() }
[IO.File]::WriteAllBytes((Join-Path $fixture 'c.bin'), [byte[]](0, 1, 2, 3))
$stream = [IO.File]::Create((Join-Path $fixture 'd.txt'))
try { $stream.SetLength(65537) } finally { $stream.Dispose() }
$settings = @{
    desktopCheck = $true
    grid = $false
    find = $false
    method = 'Window-local preview keys. Text, PNG, binary, size limit, directories and junction traversal.'
}
Invoke-GpuiProbe $Gpui $fixture $settings {
    param($app, $hwnd, $clock, $steps)
    function Confirm-Preview([string]$step, [string]$prefix) {
        $deadline = $clock.ElapsedMilliseconds + 6000
        do {
            if ($app.HasExited) { throw "Atlas exited during $step" }
            $title = [AtlasGpuiProbe]::Caption($hwnd, $app.Id)
            if ($title.StartsWith("Atlas GPUI | $prefix", [StringComparison]::Ordinal)) {
                $steps.Add([ordered]@{step=$step; title=$title; elapsedMs=$clock.ElapsedMilliseconds})
                Write-Host "$step -> $title"
                Start-Sleep -Milliseconds 125
                return
            }
            Start-Sleep -Milliseconds 35
        } while ($clock.ElapsedMilliseconds -lt $deadline)
        throw "$step expected '$prefix', last title '$title'"
    }
    function Send-PreviewKey([int]$vk, [int]$scan) {
        [AtlasGpuiProbe]::Key($hwnd, $app.Id, $vk, $scan)
        Start-Sleep -Milliseconds 90
    }
    function Show-Preview([string]$step, [string]$kind) {
        Send-PreviewKey 0x20 0x39
        Confirm-Preview $step "preview=$kind"
    }
    function Close-Preview {
        Send-PreviewKey 0x1b 0x01
        Confirm-Preview 'Esc returns to listing' '6/6 |'
    }
    Confirm-Preview 'open fixture' '6/6 |'
    Send-PreviewKey 0x24 0x147
    Show-Preview 'directory properties' 'info'
    Send-PreviewKey 0x20 0x39
    Confirm-Preview 'Space toggles preview' '6/6 |'
    Send-PreviewKey 0x28 0x150
    Send-PreviewKey 0x28 0x150
    Show-Preview 'Unicode text' 'text'
    Send-PreviewKey 0x2e 0x153
    Confirm-Preview 'Delete cannot reach file commands' 'preview=text'
    Close-Preview
    Send-PreviewKey 0x28 0x150
    Show-Preview 'PNG decoded' 'image'
    Close-Preview
    Send-PreviewKey 0x28 0x150
    Show-Preview 'binary properties only' 'info'
    Close-Preview
    Send-PreviewKey 0x28 0x150
    Show-Preview 'oversized text properties only' 'info'
    Close-Preview
    Send-PreviewKey 0x24 0x147
    Send-PreviewKey 0x0d 0x1c
    Confirm-Preview 'enter fixture junction' '1/1 |'
    Send-PreviewKey 0x24 0x147
    Show-Preview 'no content read through a directory junction' 'info'
    if ([IO.File]::ReadAllText($note) -cne '中文 quick preview') { throw 'Preview modified the file' }
}
