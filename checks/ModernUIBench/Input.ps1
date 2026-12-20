#Requires -Version 7.2
# Window-local keyboard and Unicode tests. No system keystrokes or IME settings.
[CmdletBinding()]
param(
    [Alias('Exe')][string]$Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe',
    [switch]$ClickOnly,
    [ValidateRange(1,1000)][int]$RightDip = 164,
    [ValidateRange(1,1000)][int]$TopDip = 33
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

# Shared by the input and thumbnail probes. Never look up a target by title alone.
if (-not ('AtlasGpuiProbe' -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class AtlasGpuiProbe {
    private delegate bool EnumProc(IntPtr handle, IntPtr param);
    [StructLayout(LayoutKind.Sequential)] private struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumProc callback, IntPtr param);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, SetLastError=true)] private static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wparam, IntPtr lparam);
    [DllImport("user32.dll")] private static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] private static extern bool GetClientRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll", SetLastError=true)] private static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int cx, int cy, uint flags);
    public static void ResizeBy(IntPtr handle, int pid, int widthDeltaDip) {
        Rect outer;
        if (!Owns(handle, pid) || !Caption(handle, pid).StartsWith("Atlas GPUI | ") || !GetWindowRect(handle, out outer))
            throw new InvalidOperationException("Probe window identity changed");
        int width = outer.Right - outer.Left + (int)Math.Round(widthDeltaDip * GetDpiForWindow(handle) / 96.0);
        const uint noMove = 2, noZOrder = 4, noActivate = 16;
        if (!SetWindowPos(handle, IntPtr.Zero, 0, 0, width, outer.Bottom - outer.Top, noMove | noZOrder | noActivate))
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
    }
    [DllImport("user32.dll")] private static extern bool ShowWindowAsync(IntPtr hwnd, int cmd);
    public static void DisplayWithoutActivation(IntPtr handle, int pid) {
        if (!Owns(handle, pid)) throw new InvalidOperationException();
        ShowWindowAsync(handle, 4);
    }
    private static bool Owns(IntPtr handle, int pid) {
        uint owner;
        return GetWindowThreadProcessId(handle, out owner) != 0 && owner == (uint)pid;
    }
    public static string Caption(IntPtr handle, int pid) {
        if (!Owns(handle, pid)) return "";
        var title = new StringBuilder(256);
        GetWindowText(handle, title, title.Capacity);
        return title.ToString();
    }
    public static IntPtr Find(int pid) {
        var target = IntPtr.Zero;
        EnumWindows((handle, p) => {
            string title = Caption(handle, pid);
            if (title == "Atlas GPUI" || title.StartsWith("Atlas GPUI | ")) {
                target = handle;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return target;
    }
    public static void Post(IntPtr handle, int pid, uint msg, int w, int l) {
        if (!Owns(handle, pid) || !Caption(handle, pid).StartsWith("Atlas GPUI | "))
            throw new InvalidOperationException("Probe window identity changed");
        if (!PostMessage(handle, msg, (IntPtr)w, (IntPtr)l))
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
    }
    public static void Click(IntPtr handle, int pid, int rightDip, int topDip) {
        Rect area;
        if (!Owns(handle, pid) || !GetClientRect(handle, out area)) throw new InvalidOperationException();
        double scale = GetDpiForWindow(handle) / 96.0;
        int x = area.Right - (int)Math.Round(rightDip * scale);
        int y = (int)Math.Round(topDip * scale);
        if (x <= 0 || y <= 0 || x >= area.Right || y >= area.Bottom)
            throw new ArgumentOutOfRangeException("Filter click outside client bounds");
        int lp = x | (y << 16);
        Post(handle, pid, 0x200, 0, lp);
        Post(handle, pid, 0x201, 1, lp);
        Post(handle, pid, 0x202, 0, lp);
    }
    public static void Key(IntPtr handle, int pid, int vkey, int scan) {
        int flags = (scan << 16) | 1;
        Post(handle, pid, 0x100, vkey, flags);
        Post(handle, pid, 0x101, vkey, flags | unchecked((int)0xc0000000));
    }
}
"@
}

function New-ProbeFolder([string]$name) {
    $base = Join-Path $PSScriptRoot "../../.scratch/modern-ui/$name"
    $path = Join-Path $base ('{0:yyyyMMdd-HHmmss-fff}-{1}' -f (Get-Date), $PID)
    (New-Item -ItemType Directory -Path (Join-Path $path 'fixture')).FullName
}

function Invoke-GpuiProbe([string]$exe, [string]$fixture, [hashtable]$settings, [scriptblock]$check) {
    $exePath = (Resolve-Path -LiteralPath $exe).Path
    if ((Split-Path -Leaf $exePath) -notmatch '^atlas(?:-gpui(?:[-_].+)?)?\.exe$') {
        throw "Expected the Atlas GPUI prototype executable, got $exePath"
    }
    $start = [Diagnostics.ProcessStartInfo]::new($exePath)
    $start.UseShellExecute = $false
    $start.WindowStyle = [Diagnostics.ProcessWindowStyle]::Hidden
    $start.CreateNoWindow = $true
    $initialDirectory = if ($settings.ContainsKey('source')) { $settings.source } else { $fixture }
    $start.ArgumentList.Add($initialDirectory)
    if ($settings.ContainsKey('desktopCheck')) { $start.ArgumentList.Add('--desktop-check') }
    if ($settings.ContainsKey('terminalCheck')) { $start.ArgumentList.Add('--terminal-check') }
    if ($settings.grid) { $start.ArgumentList.Add('--grid') }
    $start.Environment['ATLAS_GPUI_PROBE'] = '1'
    $start.Environment['ATLAS_GPUI_SYSTEM_CLIPBOARD'] = if ($settings.ContainsKey('systemClipboard') -and $settings.systemClipboard) { '1' } else { '0' }
    $start.Environment['ATLAS_GPUI_PROBE_FIND'] = if ($settings.find) { '1' } else { '0' }
    $steps = [Collections.Generic.List[object]]::new()
    $report = [ordered]@{
        exe = $exePath
        sha256 = (Get-FileHash -LiteralPath $exePath -Algorithm SHA256).Hash
        fixture = $fixture
        settings = $settings
        startedUtc = [DateTime]::UtcNow.ToString('o')
        passed = $false
        steps = $steps
    }
    $record = Join-Path (Split-Path -Parent $fixture) 'result.json'
    $hwnd = [IntPtr]::Zero
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $app = [Diagnostics.Process]::Start($start)
    try {
        $report.childPid = $app.Id
        do {
            if ($app.HasExited) { throw "Prototype exited with code $($app.ExitCode)" }
            $hwnd = [AtlasGpuiProbe]::Find($app.Id)
            if ($hwnd -ne [IntPtr]::Zero) { break }
            Start-Sleep -Milliseconds 20
        } while ($clock.ElapsedMilliseconds -lt 12000)
        if ($hwnd -eq [IntPtr]::Zero) { throw "No GPUI probe window for child $($app.Id)" }
        # A fully hidden GPUI swap chain does not repaint.
        [AtlasGpuiProbe]::DisplayWithoutActivation($hwnd, $app.Id)
        & $check $app $hwnd $clock $steps
        $report.passed = $true
    } catch {
        $report.failure = $_.Exception.Message
        throw
    } finally {
        if (-not $app.HasExited) {
            if ($hwnd -ne [IntPtr]::Zero) {
                try { [AtlasGpuiProbe]::Post($hwnd, $app.Id, 0x10, 0, 0) } catch { Write-Warning $_ }
            }
            if (-not $app.WaitForExit(2000)) { $app.Kill(); $app.WaitForExit() }
        }
        $app.Dispose()
        $report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $record -Encoding utf8
        Write-Host "Report $record"
    }
}

# Thumbnails.ps1 dot-sources only the shared functions and HWND wrapper above.
if ($MyInvocation.InvocationName -eq '.') { return }

$folder = New-ProbeFolder 'inputcheck'
foreach ($file in '账单-2026.txt', '账本-2025.md', '账单📁-试验.txt', 'other.txt') {
    [IO.File]::WriteAllText((Join-Path $folder $file), 'fixture')
}
$inputSettings = @{
    grid = $false
    find = -not $ClickOnly
    clickFromRightTopDip = @($RightDip, $TopDip)
    method = 'Optional in-app GPUI Ctrl+F. Targeted WM_CHAR, WM_KEYDOWN/UP and click. No OS IME.'
}
Invoke-GpuiProbe $Gpui $folder $inputSettings {
    param($app, $hwnd, $clock, $steps)
    function Confirm-Query([string]$step, [int]$count, [string]$query) {
        $wanted = "Atlas GPUI | $count/4 | $query | thumbs="
        $until = $clock.ElapsedMilliseconds + 5000
        do {
            if ($app.HasExited) { throw "Prototype exited during $step" }
            $title = [AtlasGpuiProbe]::Caption($hwnd, $app.Id)
            if ($title.StartsWith($wanted, [StringComparison]::Ordinal)) {
                $steps.Add([ordered]@{ step=$step; title=$title; elapsedMs=$clock.ElapsedMilliseconds })
                Write-Host "$step -> $title"
                return
            }
            Start-Sleep -Milliseconds 40
        } while ($clock.ElapsedMilliseconds -le $until)
        throw "Step $step expected '$wanted', last title '$title'"
    }
    function Send-ProbeText([string]$value) {
        foreach ($unit in $value.ToCharArray()) {
            [AtlasGpuiProbe]::Post($hwnd, $app.Id, 0x102, [int]$unit, 1)
        }
    }
    function Send-FilterClick {
        [AtlasGpuiProbe]::Click($hwnd, $app.Id, $RightDip, $TopDip)
        Start-Sleep -Milliseconds 250
    }
    Confirm-Query 'opened' 4 ''
    Start-Sleep -Milliseconds 500
    if ($ClickOnly) { Send-FilterClick }
    Send-ProbeText '账'
    Confirm-Query $(if ($ClickOnly) { 'click + WM_CHAR' } else { 'GPUI Ctrl+F + WM_CHAR' }) 3 '账'
    Send-ProbeText '单'
    Confirm-Query 'Chinese' 2 '账单'
    Send-ProbeText '📁'
    Confirm-Query 'surrogate pair' 1 '账单📁'
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x25, 0x14b)
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x2e, 0x153)
    Confirm-Query 'left + delete' 2 '账单'
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x08, 0x0e)
    Confirm-Query 'backspace' 3 '账'
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x08, 0x0e)
    Confirm-Query 'backspace clear' 4 ''
    Send-ProbeText '单'
    Confirm-Query 'refilter' 2 '单'
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x1b, 0x01)
    Confirm-Query 'Esc clears query' 4 ''
    Start-Sleep -Milliseconds 250
    Send-ProbeText '本'
    Start-Sleep -Milliseconds 300
    Confirm-Query 'Esc leaves filter' 4 ''
    Send-FilterClick
    Send-ProbeText '本'
    Confirm-Query 'click after Esc' 1 '本'
    [AtlasGpuiProbe]::Key($hwnd, $app.Id, 0x1b, 0x01)
    Confirm-Query 'Esc after click' 4 ''
}
