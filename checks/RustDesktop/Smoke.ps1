[CmdletBinding()]
param(
    [string]$Exe = (Join-Path $PSScriptRoot '../../rust/target/release/atlas-rust.exe'),
    [ValidatePattern('^[A-Za-z]$')][string]$SiblingDrive,
    [string]$ExpectedFallbackReason,
    [switch]$DirectPasteOnly,
    [switch]$ExerciseClipboard,
    [switch]$ExerciseRecycle
)
# Drive the real Win32 window by control handle. Clipboard and Recycle Bin tests
# are opt-in because both touch the interactive user's Windows shell.
# DirectPasteOnly also exercises the native clipboard. A private window station
# gives these tests their own clipboard, independent of the user's clipboard.
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path -LiteralPath $Exe).Path
if (-not ('AtlasDesktopCheck' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
public static class AtlasDesktopCheck {
    [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr parent,int id);
    [DllImport("user32.dll")] static extern int GetWindowLongW(IntPtr hwnd,int index);
    [DllImport("user32.dll")] static extern IntPtr GetParent(IntPtr hwnd);
    // Check Atlas's visibility decisions up to its top-level window. The desktop
    // itself may be noninteractive when the smoke has its own clipboard.
    public static bool IsShownInApp(IntPtr hwnd) {
        while(hwnd!=IntPtr.Zero) {
            int style=GetWindowLongW(hwnd,-16);
            if((style&0x10000000)==0)return false; // WS_VISIBLE
            if((style&0x40000000)==0)return true;  // top-level window
            hwnd=GetParent(hwnd);
        }
        return false;
    }
    [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool IsClipboardFormatAvailable(uint format);
    [DllImport("user32.dll")] public static extern bool OpenClipboard(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool CloseClipboard();
    [DllImport("user32.dll")] public static extern uint GetClipboardSequenceNumber();
    [DllImport("user32.dll")] static extern int CountClipboardFormats();
    [DllImport("user32.dll",SetLastError=true)] static extern bool EmptyClipboard();
    [DllImport("user32.dll",SetLastError=true)] static extern IntPtr SetClipboardData(uint format,IntPtr data);
    [DllImport("user32.dll")] static extern IntPtr GetClipboardData(uint format);
    [DllImport("kernel32.dll",SetLastError=true)] static extern IntPtr GlobalAlloc(uint flags,UIntPtr bytes);
    [DllImport("kernel32.dll",SetLastError=true)] static extern IntPtr GlobalLock(IntPtr memory);
    [DllImport("kernel32.dll")] static extern bool GlobalUnlock(IntPtr memory);
    [DllImport("kernel32.dll")] static extern IntPtr GlobalFree(IntPtr memory);
    [DllImport("kernel32.dll")] static extern UIntPtr GlobalSize(IntPtr memory);
    [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern IntPtr CreateWindowExW(uint ex,string cls,string title,uint style,int x,int y,int w,int h,IntPtr parent,IntPtr menu,IntPtr instance,IntPtr param);
    [DllImport("user32.dll")] static extern bool DestroyWindow(IntPtr window);
    static void OpenWithTimeout(IntPtr owner) {
        var wait=System.Diagnostics.Stopwatch.StartNew();
        while(!OpenClipboard(owner)) {
            if(wait.ElapsedMilliseconds>=1500)throw new TimeoutException("Could not acquire test clipboard within 1500 ms");
            Thread.Sleep(10);
        }
    }
    public static void WriteMarker(string marker,uint cutSequence) {
        byte[] bytes=Encoding.Unicode.GetBytes(marker+"\0");
        IntPtr owner=CreateWindowExW(0,"Static","Atlas clipboard test",0,0,0,0,0,IntPtr.Zero,IntPtr.Zero,IntPtr.Zero,IntPtr.Zero);
        if(owner==IntPtr.Zero)throw new System.ComponentModel.Win32Exception();
        IntPtr memory=IntPtr.Zero;
        try {
            memory=GlobalAlloc(2,(UIntPtr)bytes.Length);
            if(memory==IntPtr.Zero)throw new System.ComponentModel.Win32Exception();
            IntPtr buffer=GlobalLock(memory);
            if(buffer==IntPtr.Zero)throw new System.ComponentModel.Win32Exception();
            try{Marshal.Copy(bytes,0,buffer,bytes.Length);}finally{GlobalUnlock(memory);}
            OpenWithTimeout(owner);
            try {
                if(GetClipboardSequenceNumber()!=cutSequence || !IsClipboardFormatAvailable(15))
                    throw new InvalidOperationException("Original cut changed before test marker could be published");
                if(!EmptyClipboard() || SetClipboardData(13,memory)==IntPtr.Zero)throw new System.ComponentModel.Win32Exception();
                memory=IntPtr.Zero; // Windows owns the eagerly rendered data.
            } finally { CloseClipboard(); }
        } finally {
            if(memory!=IntPtr.Zero)GlobalFree(memory);
            DestroyWindow(owner);
        }
    }
    public static uint VerifyMarker(string marker,string stage) {
        OpenWithTimeout(IntPtr.Zero);
        try {
            uint sequence=GetClipboardSequenceNumber();
            IntPtr data=GetClipboardData(13);
            if(data!=IntPtr.Zero && GlobalSize(data).ToUInt64()>=(ulong)(marker.Length+1)*2) {
                IntPtr buffer=GlobalLock(data);
                if(buffer!=IntPtr.Zero) {
                    try { if(Marshal.PtrToStringUni(buffer,marker.Length+1)==marker+"\0")return sequence; }
                    finally { GlobalUnlock(data); }
                }
            }
            throw new InvalidOperationException(stage+": native marker missing or different; sequence="+sequence+", formats="+CountClipboardFormats()+", Unicode="+IsClipboardFormatAvailable(13)+", fileDrop="+IsClipboardFormatAvailable(15));
        } finally { CloseClipboard(); }
    }
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowExW(IntPtr parent,IntPtr after,string cls,string name);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd,out uint pid);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern IntPtr GetThreadDesktop(uint thread);
    delegate bool VisitWindow(IntPtr hwnd,IntPtr param);
    [DllImport("user32.dll")] static extern bool EnumDesktopWindows(IntPtr desktop,VisitWindow visit,IntPtr param);
    public static IntPtr MainWindow(int pid) {
        IntPtr main=IntPtr.Zero;
        EnumDesktopWindows(GetThreadDesktop(GetCurrentThreadId()),(hwnd,param)=>{
            uint actual;GetWindowThreadProcessId(hwnd,out actual);
            if(actual!=pid||GetDlgItem(hwnd,110)==IntPtr.Zero)return true;
            main=hwnd;return false;
        },IntPtr.Zero);
        return main;
    }
    [DllImport("user32.dll",SetLastError=true)] static extern bool AttachThreadInput(uint caller,uint app,bool attach);
    [DllImport("user32.dll",SetLastError=true)] static extern bool GetKeyboardState([Out] byte[] state);
    [DllImport("user32.dll",SetLastError=true)] static extern bool SetKeyboardState(byte[] state);
    [StructLayout(LayoutKind.Sequential)] struct GuiThreadInfo {
        public int cbSize,flags;
        public IntPtr active,focus,capture,menu,move,caret;
        public Rect caretRect;
    }
    [DllImport("user32.dll",SetLastError=true)] static extern bool GetGUIThreadInfo(uint thread,ref GuiThreadInfo info);
    public static IntPtr Focused(IntPtr window) {
        uint pid; var info=new GuiThreadInfo(); info.cbSize=Marshal.SizeOf(info);
        if(!GetGUIThreadInfo(GetWindowThreadProcessId(window,out pid),ref info))
            throw new System.ComponentModel.Win32Exception();
        return info.focus;
    }
    // Exercise the window's queued accelerator path without sending keystrokes to
    // whichever application the interactive user happens to have in front.
    public static void CtrlKey(IntPtr hwnd,int key,Func<bool> processed) {
        uint pid,thread=GetWindowThreadProcessId(hwnd,out pid),caller=GetCurrentThreadId();
        if(!AttachThreadInput(caller,thread,true))throw new System.ComponentModel.Win32Exception();
        var saved=new byte[256];
        try {
            if(!GetKeyboardState(saved))throw new System.ComponentModel.Win32Exception();
            var held=(byte[])saved.Clone(); held[0x11]=held[0xA2]=0x80;
            if(!SetKeyboardState(held))throw new System.ComponentModel.Win32Exception();
            try {
                Key(hwnd,key);
                var wait=System.Diagnostics.Stopwatch.StartNew();
                while(!processed()) {
                    if(wait.ElapsedMilliseconds>=5000)throw new TimeoutException("Atlas did not handle Ctrl+"+(char)key);
                    Thread.Sleep(10);
                }
            } finally {SetKeyboardState(saved);}
        } finally {AttachThreadInput(caller,thread,false);}
    }
    public static IntPtr ConfirmDialog(int pid,string title,int id=6) {
        IntPtr h=IntPtr.Zero;
        while ((h=FindWindowExW(IntPtr.Zero,h,"#32770",title))!=IntPtr.Zero) {
            uint actual;GetWindowThreadProcessId(h,out actual);
            if(actual==pid)return GetDlgItem(h,id);
        }
        return IntPtr.Zero;
    }
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr SendMessageW(IntPtr hwnd,uint msg,IntPtr w,IntPtr l);
    [DllImport("user32.dll", CharSet=CharSet.Unicode,EntryPoint="SendMessageW")] static extern IntPtr SendString(IntPtr hwnd,uint msg,IntPtr w,string text);
    [DllImport("user32.dll", CharSet=CharSet.Unicode,EntryPoint="SendMessageW")] static extern IntPtr ReadString(IntPtr hwnd,uint msg,IntPtr w,StringBuilder text);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr hwnd,uint msg,IntPtr w,IntPtr l);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr hwnd,out Rect rect);
    [StructLayout(LayoutKind.Sequential)] struct Rect {public int left,top,right,bottom;}
    public static int Width(IntPtr hwnd) {Rect r;GetClientRect(hwnd,out r);return r.right;}
    public static int Send(IntPtr hwnd,uint msg,int w=0,int l=0) {return (int)SendMessageW(hwnd,msg,(IntPtr)w,(IntPtr)l);}
    public static void SetText(IntPtr hwnd,string value) {SendString(hwnd,12,IntPtr.Zero,value);}
    public static string Text(IntPtr hwnd) {
        int count=Send(hwnd,14);
        var buf=new StringBuilder(count+1);
        ReadString(hwnd,13,(IntPtr)buf.Capacity,buf);
        return buf.ToString();
    }
    public static void Click(IntPtr hwnd) {PostMessageW(hwnd,0xF5,IntPtr.Zero,IntPtr.Zero);}
    public static void Mouse(IntPtr hwnd,int x,int y) {
        IntPtr pos=(IntPtr)((y<<16)|x);
        PostMessageW(hwnd,0x201,(IntPtr)1,pos); PostMessageW(hwnd,0x202,IntPtr.Zero,pos);
    }
    public static void ClickFirstRow(IntPtr list) {
        IntPtr header=SendMessageW(list,0x101f,IntPtr.Zero,IntPtr.Zero); // LVM_GETHEADER
        Rect bounds;
        if(!GetClientRect(header,out bounds))throw new System.InvalidOperationException("Missing file list header");
        Mouse(list,50,bounds.bottom+6);
    }
    public static void Key(IntPtr hwnd,int key) {
        PostMessageW(hwnd,0x100,(IntPtr)key,IntPtr.Zero);PostMessageW(hwnd,0x101,(IntPtr)key,IntPtr.Zero);
    }
}
'@
}
function Control([int]$id) { [AtlasDesktopCheck]::GetDlgItem($script:window,$id) }
function Read-Field([int]$id) { [AtlasDesktopCheck]::Text((Control $id)) }
function Set-Field([int]$id,[string]$value) { [AtlasDesktopCheck]::SetText((Control $id),$value) }
function Click([int]$id) { [AtlasDesktopCheck]::Click((Control $id)) }
function Count-Rows([int]$id) { [AtlasDesktopCheck]::Send((Control $id),0x1004) }
function Selected([int]$id) { [AtlasDesktopCheck]::Send((Control $id),0x100c,-1,2) }
function Set-Choice([int]$id,[int]$index) {
    $h = Control $id
    [void][AtlasDesktopCheck]::Send($h,0x14e,$index)
    [void][AtlasDesktopCheck]::PostMessageW($script:window,0x111,([int]0x10000+$id),$h)
}
function Wait-For([scriptblock]$condition,[string]$description,[int]$seconds=15) {
    $end = [DateTime]::UtcNow.AddSeconds($seconds)
    do {
        if ($script:app.HasExited) {throw "Atlas exited during $description (code $($script:app.ExitCode))"}
        if (& $condition) {return}
        Start-Sleep -Milliseconds 80
    } while ([DateTime]::UtcNow -lt $end)
    throw "Timeout: $description. Status: $(Read-Field 15). Scan: $(Read-Field 310). Queue: $(Read-Field 210)"
}
function Go([string]$path) {
    [void][AtlasDesktopCheck]::SendMessageW($script:window,0x28,(Control 106),[IntPtr]1)
    Set-Field 106 $path
    [AtlasDesktopCheck]::Key((Control 106),13)
    Wait-For { (Read-Field 106) -eq $path -and (Read-Field 15) -like '*个项目*' } "browse $path"
}
function Wait-Visible([int]$id) {
    Wait-For { [AtlasDesktopCheck]::IsShownInApp((Control $id)) } "visible control $id"
}
function Test-DirectPaste {
    $existing = Join-Path $target 'notes.txt'
    $sentinel = 'existing content survives ordinary paste'
    [IO.File]::WriteAllText($existing,$sentinel)
    Click 117
    Wait-Visible 207
    Set-Choice 203 1
    Wait-For { (Read-Field 211) -like '*Robocopy*' } 'select a distinct advanced engine'
    Set-Choice 204 1
    Set-Field 201 $fixture
    $advancedSources = Read-Field 200
    Click 10
    Wait-Visible 110
    Click 123
    Wait-For { [AtlasDesktopCheck]::Send((Control 110),0x1032) -eq 2 } 'select directory and file for ordinary copy'
    [AtlasDesktopCheck]::CtrlKey((Control 110),0x43,{ (Read-Field 15) -like '*已复制选区*' })
    $clipboardSequence = [AtlasDesktopCheck]::GetClipboardSequenceNumber()

    Click 101
    Wait-For { [AtlasDesktopCheck]::Send((Control 100),0x1304) -eq 2 } 'new destination tab'
    Go $target
    Wait-For { (Count-Rows 110) -eq 1 } 'existing destination document'
    [AtlasDesktopCheck]::ClickFirstRow((Control 110))
    Wait-For { (Selected 110) -eq 0 } 'destination row selected before paste'
    Wait-For { [AtlasDesktopCheck]::Focused($script:window) -eq (Control 110) } 'file list has keyboard focus before paste'
    [AtlasDesktopCheck]::CtrlKey((Control 110),0x56,{ (Count-Rows 209) -eq 1 })
    $copied = Join-Path $target '影像/图像.bin'
    Wait-For { [IO.File]::Exists($copied) -and (Count-Rows 110) -eq 2 -and (Selected 110) -eq 1 } 'background copy refreshes destination and keeps selected document'
    if ((Read-Field 106) -ne $target -or -not [AtlasDesktopCheck]::IsShownInApp((Control 110)) -or
        [AtlasDesktopCheck]::Focused($script:window) -ne (Control 110)) {throw 'Ordinary paste changed the browser location or keyboard focus'}
    if ((Get-FileHash $copied).Hash -ne (Get-FileHash $large).Hash -or [IO.File]::ReadAllText($existing) -cne $sentinel) {
        throw 'Ordinary paste copied incorrect bytes or overwrote an existing target'
    }
    if ([AtlasDesktopCheck]::GetClipboardSequenceNumber() -ne $clipboardSequence) {throw 'Ordinary paste consumed the file clipboard'}
    Click 11
    Wait-Visible 209
    if ([AtlasDesktopCheck]::IsShownInApp((Control 207))) {throw 'Progress unexpectedly opened the advanced form'}
    [AtlasDesktopCheck]::Key((Control 209),0x24)
    Wait-For { (Read-Field 210) -match '完成（含跳过）' -and (Read-Field 210) -match 'Atlas 安全复制' -and (Read-Field 210) -match '跳过 1' } 'ordinary paste reports safe route and collision'
    if ([AtlasDesktopCheck]::IsWindowEnabled((Control 208))) {throw 'A completed copy still offers cancellation'}
    Wait-Visible 212
    Click 212
    Wait-Visible 207
    if ((Read-Field 201) -ne $fixture -or (Read-Field 200) -cne $advancedSources -or
        [AtlasDesktopCheck]::Send((Control 203),0x147) -ne 1 -or [AtlasDesktopCheck]::Send((Control 204),0x147) -ne 1) {throw 'Direct paste modified the advanced draft'}
    Click 10
    Wait-Visible 110
    Click 102
    Wait-For { (Read-Field 106) -eq $source -and [AtlasDesktopCheck]::Send((Control 110),0x1032) -eq 2 } 'source tab and original multi-selection preserved'
    Write-Output 'PASS Ctrl+C/V in native browser, direct safe copy, untouched conflicting target and advanced settings, automatic refresh, focused row, clipboard and source selection.'
}
function Write-QueueEvidence([string]$operation) {
    $lines = (Read-Field 210) -split '\r?\n'
    $summary = foreach ($line in $lines) {
        if ($line -match '^(?:[A-Za-z]:\\|\\\\)') {break}
        if ($line) {$line.Trim()}
    }
    Write-Output "$SiblingDrive $operation | $($summary -join ' | ')"
}
function Test-SiblingQueue {
    if ([AtlasDesktopCheck]::Send((Control 203),0x146) -ne 3) {
        throw 'Protected desktop smoke requires the sibling-copy-lab build.'
    }
    $dest = Join-Path $fixture '同目录任务'
    [void][IO.Directory]::CreateDirectory($dest)
    $out = Join-Path $dest 'notes.txt'
    $supportsAds = [IO.DriveInfo]::new($SiblingDrive).DriveFormat -eq 'NTFS'
    if ($supportsAds) { [IO.File]::WriteAllBytes($small + ':资料',[byte[]](255,0,128)) }
    Set-Field 201 $dest
    Set-Choice 203 2
    Wait-For { (Read-Field 211) -match '同卷 NTFS SSD' } 'experimental routing policy'
    Click 207
    if ($ExpectedFallbackReason) {
        Wait-For { $text=Read-Field 210; $text -match '同目录 0    ·    原生 1' -and $text.Contains($ExpectedFallbackReason) } 'physical volume fallback reason'
        if ((Get-FileHash $small).Hash -ne (Get-FileHash $out).Hash) {throw 'Volume fallback output differs'}
        if ($supportsAds -and [Convert]::ToHexString([IO.File]::ReadAllBytes($out + ':资料')) -ne 'FF0080') {throw 'Volume fallback lost the named stream'}
        Write-QueueEvidence 'volume fallback'
        return
    }
    Wait-For { (Read-Field 210) -match '同目录 1    ·    原生 0' -and (Read-Field 210) -match '同目录安全复制（实验）' } 'new file committed via sibling staging'
    if ((Get-FileHash $small).Hash -ne (Get-FileHash $out).Hash -or
        [Convert]::ToHexString([IO.File]::ReadAllBytes($out + ':资料')) -ne 'FF0080') {throw 'Sibling output differs'}
    Write-QueueEvidence 'verified new file with ADS'
    [IO.File]::WriteAllText($out,'old fixture')
    Set-Choice 204 1
    Click 207
    Wait-For { (Read-Field 210) -match '原生 1' -and (Read-Field 210) -match '替换已有目标' } 'replacement fallback with reason'
    if ((Get-FileHash $small).Hash -ne (Get-FileHash $out).Hash) {throw 'Fallback failed to replace fixture'}
    Write-QueueEvidence 'replace existing target'
    $big = Join-Path $fixture 'cancel.bin'
    $writer = [IO.File]::Open($big,'CreateNew','Write','None')
    try { $writer.SetLength(512MB) } finally { $writer.Dispose() }
    Click 10
    Wait-Visible 110
    Set-Field 106 $big
    Click 107
    Wait-For { (Read-Field 106) -eq $fixture -and (Selected 110) -ge 0 } 'select cancel fixture'
    Click 117
    Wait-Visible 207
    if ((Read-Field 200) -notlike '*cancel.bin*') {throw 'Wrong cancel source'}
    Set-Field 201 $dest
    Click 207
    Wait-For { [IO.Directory]::GetFiles($dest,'.atlas-*.partial').Length -gt 0 } 'active owned sibling stage'
    Set-Choice 203 0
    Click 208
    Wait-For { (Read-Field 210) -match '已取消    ·    同目录安全复制（实验）' -and (Read-Field 210) -match '已提交文件    ·    同目录 0    ·    原生 0' } 'cancel active sibling task with its original selection'
    if ([IO.File]::Exists((Join-Path $dest 'cancel.bin')) -or
        [IO.Directory]::GetFiles($dest,'.atlas-*.partial').Length -ne 0) {throw 'Canceled file or stage still exists'}
    if ((Get-FileHash $small).Hash -ne (Get-FileHash $out).Hash) {throw 'Cancel modified a previously committed file'}
    Write-QueueEvidence 'cancel after stage creation (512 MiB source)'
}
if ($ExpectedFallbackReason -and !$SiblingDrive) { throw 'ExpectedFallbackReason requires SiblingDrive' }
$fixtureParent = if ($SiblingDrive) { [IO.DriveInfo]::new($SiblingDrive).RootDirectory.FullName } else { [IO.Path]::GetTempPath() }
$fixture = Join-Path $fixtureParent ("atlas-rust-gui-" + [guid]::NewGuid().ToString('N'))
$source = Join-Path $fixture '来源'
$sub = Join-Path $source '影像'
$target = Join-Path $fixture '目标'
$small = Join-Path $source 'notes.txt'
$large = Join-Path $sub '图像.bin'
$script:window = [IntPtr]::Zero
$script:app = $null
try {
    [void][IO.Directory]::CreateDirectory($sub)
    [void][IO.Directory]::CreateDirectory($target)
    [IO.File]::WriteAllBytes($small,[byte[]](1,2,3))
    [IO.File]::WriteAllBytes($large,(New-Object byte[] 4096))
    $script:app = Start-Process -FilePath $Exe -ArgumentList ('"' + $small + '"') -WindowStyle Normal -PassThru
    Wait-For { $script:window=[AtlasDesktopCheck]::MainWindow($script:app.Id); $script:window -ne [IntPtr]::Zero } 'desktop window'
    Wait-For { (Count-Rows 110) -eq 2 -and (Selected 110) -eq 1 } 'startup file selection'
    if ($DirectPasteOnly) { Test-DirectPaste; return }
    Click 117
    Wait-Visible 207
    if ((Read-Field 200) -notlike "*notes.txt*") {throw 'startup selection did not reach transfer draft'}
    Set-Field 201 $target
    Click 205
    Click 207
    Wait-For { (Read-Field 210) -match '完成' -and (Test-Path -LiteralPath (Join-Path $target 'notes.txt')) } 'verified queue copy'
    if ((Get-FileHash $small).Hash -ne (Get-FileHash (Join-Path $target 'notes.txt')).Hash) {throw 'copy content differs'}
    if ((Read-Field 210) -notmatch '原生 1' -or [AtlasDesktopCheck]::Send((Control 203),0x147) -ne 0) {throw 'Default queue route differs'}
    if ($SiblingDrive) {
        Write-QueueEvidence 'default mode'
        Test-SiblingQueue
        if ($ExpectedFallbackReason) {
            Write-Output "PASS desktop protected queue on $SiblingDrive — default native and requested experimental copy with native fallback ($ExpectedFallbackReason)."
        } else {
            Write-Output "PASS desktop protected queue on $SiblingDrive — default native, verified sibling with ADS, existing-target native fallback, active cancellation and clean target."
        }
        return
    }
    Click 207
    Wait-For { (Count-Rows 209) -eq 2 -and (Read-Field 210) -match '跳过 1' } 'existing-file skip'
    Click 10
    Wait-Visible 110
    Set-Field 109 'notes'
    Wait-For { (Count-Rows 110) -eq 1 } 'browser name filter'
    Click 101
    Wait-For { [AtlasDesktopCheck]::Send((Control 100),0x1304) -eq 2 -and (Count-Rows 110) -eq 2 } 'independent tab filter'
    Go $target
    Wait-For { (Count-Rows 110) -eq 1 } 'directory navigation'
    Click 103
    Wait-For { (Read-Field 106) -eq $source -and (Count-Rows 110) -eq 2 } 'tab back'
    Click 104
    Wait-For { (Read-Field 106) -eq $target } 'tab forward'
    Click 102
    Wait-For { (Read-Field 109) -eq 'notes' -and (Count-Rows 110) -eq 1 -and (Selected 110) -eq 0 } 'original tab filter and selection'
    Set-Field 109 ''
    Wait-For { (Count-Rows 110) -eq 2 } 'clear filter'
    Click 111
    Wait-Visible 119
    Set-Field 119 '临时文件夹'
    Click 120
    $created = Join-Path $source '临时文件夹'
    Wait-For { (Test-Path -LiteralPath $created) -and (Count-Rows 110) -eq 3 -and (Selected 110) -ge 0 } 'create folder'
    Click 112
    Wait-Visible 119
    Set-Field 119 '已重命名'
    Click 120
    $renamed = Join-Path $source '已重命名'
    Wait-For { (Test-Path -LiteralPath $renamed) -and -not (Test-Path -LiteralPath $created) -and (Read-Field 15) -like '*个项目*' } 'rename folder'
    if ($ExerciseClipboard) {
        Click 113
        Wait-For { (Read-Field 15) -like '*已剪切*' } 'cut selection'
        Click 101
        Wait-For { [AtlasDesktopCheck]::Send((Control 100),0x1304) -eq 2 } 'destination tab'
        Go $target
        Wait-For { (Count-Rows 110) -eq 1 } 'paste destination'
        Click 115
        $deadline = [DateTime]::UtcNow.AddSeconds(5)
        while ((Read-Field 15) -notlike 'Windows 正在处理*' -and [DateTime]::UtcNow -lt $deadline) { [Threading.Thread]::Sleep(1) }
        if (-not [AtlasDesktopCheck]::OpenClipboard([IntPtr]::Zero)) { throw 'could not hold clipboard during Shell operation' }
        try {
            if (-not [AtlasDesktopCheck]::IsClipboardFormatAvailable(15)) { throw 'clipboard contention test missed active cut' }
            Wait-For { (Count-Rows 110) -eq 2 -and (Test-Path -LiteralPath (Join-Path $target '已重命名')) -and -not (Test-Path -LiteralPath $renamed) } 'successful Shell move with clipboard held'
        } finally { [void][AtlasDesktopCheck]::CloseClipboard() }
        Wait-For { -not [AtlasDesktopCheck]::IsClipboardFormatAvailable(15) } 'consume original cut after clipboard becomes available'
        $retryTarget = Join-Path $fixture 'repeat-paste'
        [void][IO.Directory]::CreateDirectory($retryTarget)
        [IO.File]::WriteAllText($renamed,'replacement at original path')
        Go $retryTarget
        Wait-For { (Count-Rows 110) -eq 0 } 'empty repeat-paste target'
        Click 115
        Wait-For { (Read-Field 15) -like '*没有可粘贴*' } 'reject second paste of completed cut'
        if (-not (Test-Path -LiteralPath $renamed) -or (Test-Path -LiteralPath (Join-Path $retryTarget '已重命名'))) {throw 'repeated paste moved a different object at the old source path'}
        [IO.File]::Delete($renamed)
        # Keep the native multi-item move in flight while another application copies text.
        $moveSource = Join-Path $fixture 'clipboard-change'
        [void][IO.Directory]::CreateDirectory($moveSource)
        for ($n=0; $n -lt 256; $n++) {
            [IO.File]::WriteAllText((Join-Path $moveSource ("item-{0:D4}.txt" -f $n)), 'test')
        }
        Go $moveSource
        Wait-For { (Count-Rows 110) -eq 256 } 'replacement fixture'
        Click 123
        Wait-For { [AtlasDesktopCheck]::Send((Control 110),0x1032) -eq 256 } 'select replacement fixture'
        Click 113
        Wait-For { (Read-Field 15) -like '*已剪切*' } 'second cut'
        Go $retryTarget
        Wait-For { (Count-Rows 110) -eq 0 } 'second move destination'
        $marker = "Atlas-clipboard-" + [guid]::NewGuid().ToString('N')
        $cutSequence = [AtlasDesktopCheck]::GetClipboardSequenceNumber()
        Click 115
        $deadline = [DateTime]::UtcNow.AddSeconds(5)
        while ((Read-Field 15) -notlike 'Windows 正在处理*' -and [DateTime]::UtcNow -lt $deadline) { [Threading.Thread]::Sleep(1) }
        [AtlasDesktopCheck]::WriteMarker($marker,$cutSequence)
        $markerSequence = [AtlasDesktopCheck]::VerifyMarker($marker,'marker publication during Shell move')
        if ($markerSequence -eq $cutSequence) {throw 'marker publication did not advance the native clipboard sequence'}
        if (-not [IO.Directory]::EnumerateFiles($moveSource).GetEnumerator().MoveNext()) {throw 'clipboard replacement occurred after move completion'}
        Wait-For { (Count-Rows 110) -eq 256 } 'Shell refresh after second move' 45
        [void][AtlasDesktopCheck]::VerifyMarker($marker,"after completed Shell move (published at sequence $markerSequence)")
        Click 102
        Wait-For { (Read-Field 106) -eq $source -and (Count-Rows 110) -eq 2 } 'return to source tab refreshed by Shell'
    }
    $batch = Join-Path $fixture '批量'
    [void][IO.Directory]::CreateDirectory($batch)
    Click 123
    Wait-For { [AtlasDesktopCheck]::Send((Control 110),0x1032) -ge 2 } 'multiple source entries selected'
    if ($ExerciseClipboard) {
        Click 114
        Wait-For { (Read-Field 15) -like '*已复制选区*' } 'Shell file copy clipboard'
        Click 101
        Wait-For { [AtlasDesktopCheck]::Send((Control 100),0x1304) -eq 2 } 'batch destination tab'
        Go $batch
        Wait-For { (Count-Rows 110) -eq 0 } 'empty batch target'
        Click 115
        Wait-For { (Count-Rows 110) -eq 2 -and [IO.File]::Exists((Join-Path $batch '影像/图像.bin')) } 'toolbar paste completes and refreshes the batch destination'
        if ((Read-Field 106) -ne $batch -or -not [AtlasDesktopCheck]::IsShownInApp((Control 110))) {throw 'toolbar paste left the batch destination'}
    } else {
        Click 117
        Wait-Visible 207
        Set-Field 201 $batch
        Click 207
        Wait-For { (Read-Field 210) -match '完成' -and (Test-Path -LiteralPath (Join-Path $batch '影像/图像.bin')) } 'multi-source transfer'
    }
    if ((Get-FileHash (Join-Path $batch '影像/图像.bin')).Hash -ne (Get-FileHash $large).Hash -or -not (Test-Path -LiteralPath (Join-Path $batch 'notes.txt'))) {throw 'multi-source copy content differs'}
    Click 10
    Wait-Visible 110
    if ($ExerciseClipboard) { Click 102; Wait-For { (Read-Field 106) -eq $source } 'restore source tab after clipboard copy' }
    Click 118
    Wait-Visible 309
    Wait-For { (Read-Field 310) -match '普通目录扫描' -and (Read-Field 310) -match '2 个文件' } 'automatic directory scan'
    [AtlasDesktopCheck]::Mouse((Control 309),10,10)
    Wait-For { (Count-Rows 308) -eq 1 -and (Read-Field 310) -like "*$sub*" } 'treemap drill'
    Click 305
    Wait-For { (Count-Rows 308) -ge 2 } 'treemap parent'
    Click 307
    Wait-For { (Count-Rows 308) -eq 2 -and -not [AtlasDesktopCheck]::IsShownInApp((Control 309)) } 'largest files'
    [AtlasDesktopCheck]::Key((Control 308),0x24)
    Wait-For { (Selected 308) -eq 0 } 'select largest file'
    Click 306
    Wait-For { (Read-Field 106) -eq $sub -and (Selected 110) -eq 0 } 'reveal largest file'
    Click 117
    Wait-Visible 209
    if ((Read-Field 200) -notlike "*图像.bin*") {throw 'revealed file did not reach transfer draft'}
    Set-Choice 203 1
    Wait-For { (Read-Field 211) -like '*Robocopy*' } 'Robocopy policy'
    Set-Field 201 $target
    Click 207
    Wait-For { (Read-Field 210) -match '完成' -and (Test-Path -LiteralPath (Join-Path $target '图像.bin')) } 'Robocopy via queue' 45
    if ((Get-FileHash $large).Hash -ne (Get-FileHash (Join-Path $target '图像.bin')).Hash) {throw 'Robocopy content differs'}
    Click 10
    Wait-Visible 110
    Go $target
    Wait-For { (Count-Rows 110) -ge 2 -and (Selected 110) -lt 0 } 'sort test destination'
    $header = [AtlasDesktopCheck]::SendMessageW((Control 110),0x101f,[IntPtr]::Zero,[IntPtr]::Zero)
    # Sort the size column descending. Directories stay first.
    $headerX = 15 + [AtlasDesktopCheck]::Send((Control 110),0x101d,0) + [AtlasDesktopCheck]::Send((Control 110),0x101d,1)
    [AtlasDesktopCheck]::Mouse($header,$headerX,8)
    [AtlasDesktopCheck]::Mouse($header,$headerX,8)
    Start-Sleep -Milliseconds 180
    [AtlasDesktopCheck]::Key((Control 110),0x23)
    Wait-For { (Selected 110) -eq ((Count-Rows 110)-1) } 'last row after sorting'
    Click 117
    Wait-Visible 207
    if ((Read-Field 200) -notlike '*notes.txt*') {throw 'descending numeric size sort did not put the smallest file last'}
    $locked = Join-Path $sub 'locked.bin'
    $stream = [IO.File]::Open($locked,'CreateNew','ReadWrite','None')
    try {
        $stream.WriteByte(3)
        Click 10
        Wait-Visible 110
        Set-Field 106 $locked
        Click 107
        Wait-For { (Read-Field 106) -eq $sub -and (Count-Rows 110) -eq 2 -and (Selected 110) -ge 0 } 'locked test-file selection'
        Click 117
        Wait-Visible 207
        if ((Read-Field 200) -notlike '*locked.bin*') {throw 'unexpected source in cancel test'}
        Set-Field 201 $target
        Click 207
        Wait-For { (Read-Field 210) -match '运行中' } 'running transfer'
        Click 207
        Wait-For { (Read-Field 210) -match '等待中' } 'second job queued while first runs'
        Click 208
        Wait-For { (Read-Field 210) -match '已取消' } 'cancel pending transfer'
        [AtlasDesktopCheck]::Key((Control 209),0x23)
        [AtlasDesktopCheck]::Key((Control 209),0x26)
        Wait-For { (Read-Field 210) -match '运行中' } 'select running transfer'
        Click 208
        Wait-For { (Read-Field 210) -match '已取消' } 'cancel active native transfer'
        if (Test-Path -LiteralPath (Join-Path $target 'locked.bin')) {throw 'blocked source unexpectedly copied'}
    } finally {
        $stream.Dispose()
    }
    if ($ExerciseRecycle) {
        $recycledName = '回收-' + [guid]::NewGuid().ToString('N')
        $recycleDir = $fixture
        while ($recycleDir.Length -le 270) { $recycleDir = Join-Path $recycleDir 'long-shell-path-component' }
        [void][IO.Directory]::CreateDirectory($recycleDir)
        $recycled = Join-Path $recycleDir $recycledName
        [IO.File]::WriteAllText($recycled,'Atlas Rust GUI fixture')
        Click 10
        Wait-Visible 110
        Set-Field 106 $recycled
        Click 107
        Wait-For { (Read-Field 106) -eq $recycleDir -and (Count-Rows 110) -eq 1 -and (Selected 110) -eq 0 } 'long-path recycle fixture selected'
        Click 116
        Wait-For { [AtlasDesktopCheck]::ConfirmDialog($script:app.Id,'Atlas 文件工作台') -ne [IntPtr]::Zero } 'confirm fixture recycle'
        [AtlasDesktopCheck]::Click([AtlasDesktopCheck]::ConfirmDialog($script:app.Id,'Atlas 文件工作台',7))
        Wait-For { [AtlasDesktopCheck]::ConfirmDialog($script:app.Id,'Atlas 文件工作台') -eq [IntPtr]::Zero } 'decline recycle'
        if (([IO.File]::ReadAllText($recycled)) -ne 'Atlas Rust GUI fixture') {throw 'declining recycle modified the fixture'}
        Click 116
        Wait-For { [AtlasDesktopCheck]::ConfirmDialog($script:app.Id,'Atlas 文件工作台') -ne [IntPtr]::Zero } 'confirm recycle again'
        [AtlasDesktopCheck]::Click([AtlasDesktopCheck]::ConfirmDialog($script:app.Id,'Atlas 文件工作台'))
        Wait-For { -not (Test-Path -LiteralPath $recycled) } 'shell recycle completed'
        $bin = (New-Object -ComObject Shell.Application).Namespace(10)
        $recycledItem = @($bin.Items() | Where-Object Name -eq $recycledName) | Select-Object -First 1
        if (-not $recycledItem) {throw 'test file absent from the Recycle Bin'}
        $recycledItem.InvokeVerb('undelete')
        Wait-For { Test-Path -LiteralPath $recycled } 'restore recycled test file for fixture cleanup'
        if ([IO.File]::ReadAllText($recycled) -cne 'Atlas Rust GUI fixture') {throw 'restored long-path file content changed'}
    }
    Click 12
    Wait-Visible 300
    Set-Field 300 (Join-Path $fixture 'missing-scan-root')
    Set-Choice 302 1
    Click 303
    Wait-For { (Read-Field 310) -like '*missing-scan-root*' -and [AtlasDesktopCheck]::IsWindowEnabled((Control 303)) -and (Count-Rows 308) -eq 0 } 'failed replacement scan clears previous ranking'
    $scanFailure = Read-Field 310
    foreach ($id in 305,306,307) {
        if ([AtlasDesktopCheck]::IsWindowEnabled((Control $id))) {throw "stale scan action $id remains enabled"}
    }
    [AtlasDesktopCheck]::Mouse((Control 309),10,10)
    [void][AtlasDesktopCheck]::PostMessageW($script:window,0x111,[IntPtr]306,[IntPtr]::Zero)
    Start-Sleep -Milliseconds 180
    if (-not [AtlasDesktopCheck]::IsShownInApp((Control 300)) -or (Read-Field 310) -ne $scanFailure -or (Count-Rows 308) -ne 0) {throw 'stale scan action navigated or replaced the error message'}
    Set-Field 300 $source
    Click 303
    Wait-For { (Read-Field 310) -like '*普通目录扫描*' -and [AtlasDesktopCheck]::IsWindowEnabled((Control 306)) -and (Count-Rows 308) -gt 0 } 'successful rescan enables fresh results'
    Set-Choice 302 2
    Click 303
    Wait-For { (Read-Field 310) -like '*本地 NTFS*' } 'explicit MFT rejects folder without elevation'
    Click 13
    Wait-Visible 401
    Wait-For { (Count-Rows 401) -gt 0 -and (Read-Field 402) -match '磁盘' } 'drive inventory and physical detail' 60
    $view = Join-Path $fixture 'visibility'
    [void][IO.Directory]::CreateDirectory($view)
    [IO.File]::WriteAllText((Join-Path $view 'visible.txt'),'visible fixture')
    $hiddenFile = Join-Path $view 'hidden.txt'
    [IO.File]::WriteAllText($hiddenFile,'private fixture')
    [IO.File]::SetAttributes($hiddenFile,[IO.FileAttributes]::Hidden)
    Click 10
    Wait-Visible 110
    Go $view
    Wait-For { (Count-Rows 110) -eq 1 -and (Read-Field 106) -eq $view } 'hidden file omitted'
    Click 124
    Wait-For { (Count-Rows 110) -eq 2 } 'show hidden files'
    Click 124
    Wait-For { (Count-Rows 110) -eq 1 } 'hide files again'
    $typedPath = Join-Path $view 'HIDDEN.TXT'
    Set-Field 106 $typedPath
    Set-Field 109 'nomatch'
    Wait-For { (Count-Rows 110) -eq 0 } 'filter applied while a new address is pending'
    if ((Read-Field 106) -cne $typedPath) {throw 'Changing the filename filter overwrote the pending address'}
    Click 107
    Wait-For { (Count-Rows 110) -eq 2 -and (Read-Field 109) -eq '' -and (Selected 110) -ge 0 } 'explicit hidden file reveal'
    $revealedRow = Selected 110
    Click 117
    Wait-Visible 207
    if (-not (Read-Field 200).Contains($hiddenFile,[StringComparison]::OrdinalIgnoreCase)) {throw 'Explicit reveal selected the wrong file'}
    Click 10
    Wait-Visible 110
    Set-Field 106 (Join-Path $fixture 'not-present')
    Click 107
    Wait-For { (Read-Field 15) -like '无法打开*' } 'navigation failure'
    if ((Read-Field 106) -ne $view -or (Selected 110) -ne $revealedRow) {throw 'failed navigation discarded valid tab state'}
    $stream = [IO.File]::Open($locked,'Open','ReadWrite','None')
    try {
        Set-Field 106 $locked
        Click 107
        Wait-For { (Read-Field 106) -eq $sub -and (Selected 110) -ge 0 } 'close-test source selection'
        Click 117
        Wait-Visible 207
        Set-Field 201 $target
        Click 207
        Wait-For { (Read-Field 210) -like '运行中*' } 'transfer running at close'
        [void][AtlasDesktopCheck]::PostMessageW($script:window,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
        Wait-For { [AtlasDesktopCheck]::ConfirmDialog($script:app.Id,'Atlas 文件工作台',7) -ne [IntPtr]::Zero } 'close confirmation'
        [AtlasDesktopCheck]::Click([AtlasDesktopCheck]::ConfirmDialog($script:app.Id,'Atlas 文件工作台',7))
        Wait-For { [AtlasDesktopCheck]::ConfirmDialog($script:app.Id,'Atlas 文件工作台',7) -eq [IntPtr]::Zero } 'continue transfer without closing'
        [void][AtlasDesktopCheck]::PostMessageW($script:window,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
        Wait-For { [AtlasDesktopCheck]::ConfirmDialog($script:app.Id,'Atlas 文件工作台') -ne [IntPtr]::Zero } 'cancel and exit confirmation'
        [AtlasDesktopCheck]::Click([AtlasDesktopCheck]::ConfirmDialog($script:app.Id,'Atlas 文件工作台'))
        if (-not $script:app.WaitForExit(10000) -or $script:app.ExitCode -ne 0) {throw 'cancel and exit failed to join active work'}
        if (Test-Path -LiteralPath (Join-Path $target 'locked.bin')) {throw 'locked source copied during shutdown'}
    } finally {
        $stream.Dispose()
    }
    Write-Output "PASS Rust native desktop: file reveal, hidden files, failed navigation, verified multi-source copy, skip, independent tabs, keyboard navigation, history, filter, size sort, create/rename, treemap drill, Top 100 reveal, Robocopy, pending/active/close cancellation, MFT availability, disk inventory. Clipboard=$ExerciseClipboard; recycle=$ExerciseRecycle."
} finally {
    if ($script:app -and -not $script:app.HasExited) {
        if ($script:window -ne [IntPtr]::Zero) {
            [void][AtlasDesktopCheck]::PostMessageW($script:window,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
        }
        if (-not $script:app.WaitForExit(5000)) {$script:app.Kill(); $script:app.WaitForExit()}
    }
    $resolved = [IO.Path]::GetFullPath($fixture)
    if ([IO.Path]::GetDirectoryName($resolved).TrimEnd('\') -eq $fixtureParent.TrimEnd('\') -and (Split-Path -Leaf $resolved) -match '^atlas-rust-gui-[0-9a-f]{32}$' -and (Test-Path -LiteralPath $resolved)) {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}
