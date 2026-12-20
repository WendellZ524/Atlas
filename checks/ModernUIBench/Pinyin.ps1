#Requires -Version 7.2
# Opt-in only. Uses real Windows input on a dedicated foreground window.
[CmdletBinding()]
param(
    [string]$Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe',
    [switch]$Interactive,
    [switch]$Capture
)
if (!$Interactive) {Write-Host '[SKIP] Microsoft Pinyin needs a dedicated foreground run with -Interactive.'; return}
. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Gpui
if (-not ('AtlasPinyin' -as [type])) {
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class AtlasPinyin {
    [DllImport("imm32.dll")] public static extern IntPtr ImmGetDefaultIMEWnd(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr w);
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref Idle state);
    [StructLayout(LayoutKind.Sequential)] struct Idle {public uint size,ticks;}
    public static uint IdleTime(){Idle idle=new Idle{size=8}; return GetLastInputInfo(ref idle)? unchecked((uint)Environment.TickCount-idle.ticks):0;}
    [DllImport("user32.dll")] public static extern IntPtr GetKeyboardLayout(uint thread);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr SendMessageTimeout(IntPtr hwnd,uint msg,IntPtr w,IntPtr l,uint flags,uint timeout,out IntPtr result);
    [StructLayout(LayoutKind.Sequential)] private struct KeyPress {public uint type,align; public ushort vk,scan;public uint flags,time;public UIntPtr extra;public ulong padding;}
    [DllImport("user32.dll", SetLastError=true)] private static extern uint SendInput(uint count, KeyPress[] keys, int size);
    [DllImport("user32.dll")] private static extern short GetAsyncKeyState(int v);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] private static extern int GetWindowText(IntPtr hwnd, System.Text.StringBuilder txt, int max);
    public static void TypeOne(IntPtr h,int pid,int vk,int scan) {
        if (IntPtr.Size!=8 || !(vk==78||vk==73||vk==72||vk==65||vk==79||vk==32||vk==27))throw new InvalidOperationException();
        var text=new System.Text.StringBuilder(200); GetWindowText(h,text,200);
        uint p; GetWindowThreadProcessId(h,out p);
        var keys=new KeyPress[]{new KeyPress{type=1,vk=(ushort)vk,scan=(ushort)scan},new KeyPress{type=1,vk=(ushort)vk,scan=(ushort)scan,flags=2}};
        foreach(var mod in new int[]{1,2,16,17,18,91,92})if(GetAsyncKeyState(mod)<0)throw new InvalidOperationException("Modifier or mouse down");
        if (p!=pid||!text.ToString().StartsWith("Atlas GPUI | ")||GetForegroundWindow()!=h)throw new InvalidOperationException("Focus lost");
        if (Marshal.SizeOf<KeyPress>()!=40)throw new Exception("Bad size"); uint count=SendInput(2,keys,40); if(count!=2)throw new InvalidOperationException($"Input not sent {count}/{Marshal.GetLastWin32Error()}");
    }
    [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr w,ref XY point);
    [StructLayout(LayoutKind.Sequential)] struct XY { public int x,y; }
    public static int[] Origin(IntPtr w){XY p=new XY();ClientToScreen(w,ref p);return new int[]{p.x,p.y};}
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd, out Rect rect);
    [StructLayout(LayoutKind.Sequential)] public struct Rect {public int x,y,right,bottom;}
    public static bool NativeMode(IntPtr hwnd){
      IntPtr ime = ImmGetDefaultIMEWnd(hwnd),open,convert;
      uint p; uint tid=GetWindowThreadProcessId(hwnd,out p);IntPtr hkl=GetKeyboardLayout(tid);
      var op=SendMessageTimeout(ime,0x0283,5,0,2,300,out open);
      var cv=SendMessageTimeout(ime,0x0283,1,0,2,300,out convert);
      return GetForegroundWindow()==hwnd && (hkl.ToInt64()&0xffff)==0x804 &&
          op!=IntPtr.Zero && cv!=IntPtr.Zero && open!=IntPtr.Zero && (convert.ToInt64()&1)!=0;
    }
}
'@
}
# Allow time for the Enter key that started the script, without changing focus.
$until = [DateTime]::UtcNow.AddSeconds(5)
while ([AtlasPinyin]::IdleTime() -lt 3000) {
    if ([DateTime]::UtcNow -ge $until) {throw 'IME test needs three seconds without keyboard or mouse activity'}
    Start-Sleep -Milliseconds 150
}
$prior=[AtlasPinyin]::GetForegroundWindow()
$folder=New-ProbeFolder 'imecheck'
foreach ($f in '你好.txt','notes.txt') { [IO.File]::WriteAllText((Join-Path $folder $f),'fixture') }
$settings=@{grid=$false;find=$false;terminalCheck=$true;method='Windows Microsoft Pinyin with foreground input. Fixed test keys only.'}
Invoke-GpuiProbe $Gpui $folder $settings {
    param($app,$hwnd,$clock,$steps)
    function Confirm-Pinyin([string]$step,[string]$pattern) {
        $end=$clock.ElapsedMilliseconds+4500
        do {
            if ($app.HasExited -or [AtlasPinyin]::GetForegroundWindow() -ne $hwnd) {throw "Lost window during $step"}
            $caption=[AtlasGpuiProbe]::Caption($hwnd,$app.Id)
            if ($caption -match $pattern) {
                $steps.Add([ordered]@{step=$step;elapsedMs=$clock.ElapsedMilliseconds})
                Write-Host "PASS $step"
                return
            }
            Start-Sleep -Milliseconds 50
        } while ($clock.ElapsedMilliseconds -lt $end)
        throw "Pinyin check failed during $step"
    }
    function Save-Candidate([string]$name,[int]$x,[int]$y,[int]$width,[int]$height) {
        if (!$Capture) {return}
        if ([AtlasPinyin]::GetForegroundWindow() -ne $hwnd) {throw 'Lost focus during capture'}
        $area=[AtlasPinyin+Rect]::new()
        if (![AtlasPinyin]::GetClientRect($hwnd,[ref]$area) -or $x+$width -gt $area.right -or $y+$height -gt $area.bottom) {
            throw 'Capture would exceed the probe client area'
        }
        $at=[AtlasPinyin]::Origin($hwnd)
        $bmp=[Drawing.Bitmap]::new($width,$height)
        $g=[Drawing.Graphics]::FromImage($bmp)
        try {
            $g.CopyFromScreen(($at[0]+$x),($at[1]+$y),0,0,$bmp.Size)
            $bmp.Save((Join-Path (Split-Path $folder) "$name.png"),[Drawing.Imaging.ImageFormat]::Png)
        } finally { $g.Dispose(); $bmp.Dispose() }
    }
    function Send-Pinyin([int[]]$codes) {
        foreach ($vk in $codes) {
            $scan=@{78=49;73=23;72=35;65=30;79=24;32=57;27=1}[$vk]
            [AtlasPinyin]::TypeOne($hwnd,$app.Id,$vk,$scan)
            Start-Sleep -Milliseconds 75
        }
        Start-Sleep -Milliseconds 230
    }
    function Click-Probe([int]$x,[int]$y) {
        [AtlasGpuiProbe]::Click($hwnd,$app.Id,$x,$y)
        Start-Sleep -Milliseconds 220
    }
    function Send-Fixture([string]$s, [switch]$NoEnter) {
        if ([AtlasPinyin]::GetForegroundWindow() -ne $hwnd) {throw 'Lost focus during fixture'}
        foreach ($c in $s.ToCharArray()) { [AtlasGpuiProbe]::Post($hwnd,$app.Id,0x102,[int]$c,1) }
        if (!$NoEnter) { [AtlasGpuiProbe]::Key($hwnd,$app.Id,0x0d,0x1c) }
        Start-Sleep -Milliseconds 220
    }
    $nihao=78,73,72,65,79
    Start-Sleep -Milliseconds 1000
    try {
        if ([AtlasPinyin]::GetDpiForWindow($hwnd) -ne 96) {throw 'This desktop fixture requires 100% display scaling'}
        if ([AtlasPinyin]::IdleTime() -lt 3000) {throw 'Interrupted by keyboard or mouse activity'}
        if ([AtlasPinyin]::GetForegroundWindow() -ne $hwnd -and
            ([AtlasPinyin]::GetForegroundWindow() -ne $prior -or ![AtlasPinyin]::SetForegroundWindow($hwnd))) {
            throw 'Unable to focus the test window'
        }
        Start-Sleep -Milliseconds 450
        if (![AtlasPinyin]::NativeMode($hwnd)) {throw 'Requires Microsoft Pinyin in Chinese mode'}
        Confirm-Pinyin 'initial terminal' '2/2 .*shell=ready .*focus=true .*ime=none'
        Click-Probe 164 33
        Send-Pinyin $nihao
        Confirm-Pinyin 'filter ignores uncommitted syllables' '2/2 \|  \| .*ime=filter'
        Save-Candidate 'filter' 900 0 330 110
        Send-Pinyin 27
        Confirm-Pinyin 'Esc cancels filtering' '2/2 \|  \| .*ime=none'
        Send-Pinyin $nihao
        Confirm-Pinyin 'filter composition' 'ime=filter'
        Send-Pinyin 32
        Confirm-Pinyin 'Space commits 你好 once' '1/2 \| 你好 \| .*ime=none'
        Click-Probe 810 620
        Confirm-Pinyin 'terminal focus' 'focus=true .*ime=none'
        # Only fixed test commands reach the shell. All IME results go to read as data.
        Send-Fixture 'clear; echo ATLAS_"WAIT"; IFS= read -r v && [[ $v == 你好 ]] && echo ATLAS_"COMMIT"'
        Confirm-Pinyin 'read exact Chinese text' 'out=ATLAS_WAIT '
        Send-Pinyin $nihao
        Confirm-Pinyin 'terminal composition' 'out=ATLAS_WAIT .*ime=terminal'
        Save-Candidate 'terminal' 224 540 700 115
        Send-Pinyin 32
        Confirm-Pinyin 'terminal composition ended' 'out=ATLAS_WAIT .*ime=none'
        Send-Fixture ''
        Confirm-Pinyin 'Git Bash received only 你好' 'out=ATLAS_COMMIT '
        Send-Fixture 'echo ATLAS_"BLUR"; IFS= read -r v && [[ $v == " " ]] && echo ATLAS_"CLEAN"'
        Confirm-Pinyin 'read after focus switch' 'out=ATLAS_BLUR '
        Click-Probe 164 33
        Send-Pinyin $nihao
        Confirm-Pinyin 'filter has pending input' '1/2 \| 你好 \| .*ime=filter'
        Click-Probe 810 620
        Confirm-Pinyin 'filter loses preedit on blur' '1/2 \| 你好 \| .*focus=true .*ime=none'
        Send-Pinyin 32
        Send-Fixture ''
        Confirm-Pinyin 'Bash received a space without stale candidates' 'out=ATLAS_CLEAN '
        # Keep the same read active across blur and resize so only the actual
        # data before and after cancellation is compared, without readline.
        Send-Fixture 'clear; echo ATLAS_"CANCEL"; IFS= read -r v && [[ $v == echo-ok ]] && echo ATLAS_"DONE"'
        Confirm-Pinyin 'wait for input during resize' 'out=ATLAS_CANCEL '
        Send-Pinyin $nihao
        Confirm-Pinyin 'terminal has pending input' 'ime=terminal'
        Click-Probe 164 33
        Confirm-Pinyin 'terminal loses preedit on blur' '1/2 \| 你好 \| .*focus=false .*ime=none'
        Send-Pinyin 32
        Confirm-Pinyin 'space in filter did not select stale terminal candidate' '0/2 \| 你好  \| .*ime=none'
        Click-Probe 82 525
        Confirm-Pinyin 'enlarged' 'size=\d+x2\d .*ime=none'
        Click-Probe 720 474
        Confirm-Pinyin 'back to terminal' 'focus=true .*ime=none'
        Confirm-Pinyin 'read after panel resize' 'out=ATLAS_CANCEL '
        Send-Fixture 'echo' -NoEnter
        Send-Pinyin $nihao
        Confirm-Pinyin 'composition in enlarged terminal' 'ime=terminal'
        Save-Candidate 'enlarged' 224 392 710 128
        Send-Pinyin 27
        Confirm-Pinyin 'Esc cancels terminal composition' 'ime=none'
        Send-Fixture '-ok'
        Confirm-Pinyin 'no uncommitted characters sent' 'out=ATLAS_DONE '
    } finally {
        if ([AtlasPinyin]::GetForegroundWindow() -eq $hwnd -and $prior -and $prior -ne $hwnd) {
            [void][AtlasPinyin]::SetForegroundWindow($prior)
        }
    }
}
