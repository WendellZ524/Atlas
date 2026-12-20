#Requires -Version 7.2
# Cross-process Windows clipboard check. Only the explicit switch can replace an
# existing clipboard. No backup/restore of arbitrary objects or delayed formats.
[CmdletBinding()]
param(
    [string]$Gpui = '.scratch/modern-ui/target/release/atlas-gpui.exe',
    [switch]$ReplaceClipboard,
    [ValidateRange(5,90)][int]$TimeoutSeconds = 30
)
. (Join-Path $PSScriptRoot 'Input.ps1') -Gpui $Gpui

if (-not ('AtlasClipboardPeer' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
using System.Threading;

// The independent writer needs a non-null clipboard owner with a running message
// loop. Otherwise a second publisher can block sending WM_DESTROYCLIPBOARD.
public sealed class AtlasClipboardPeer : IDisposable {
    const uint UnicodeText = 13, FileDrop = 15;
    const string Marker = "ATLAS_中文📁";
    [DllImport("user32.dll", CharSet=CharSet.Unicode)]
    static extern IntPtr CreateWindowEx(uint ex, string cls, string name, uint style, int x, int y,
        int w, int h, IntPtr parent, IntPtr menu, IntPtr instance, IntPtr param);
    [DllImport("user32.dll")] static extern bool DestroyWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] static extern int GetMessageW(IntPtr msg, IntPtr hwnd, uint min, uint max);
    [DllImport("user32.dll")] static extern IntPtr DispatchMessageW(IntPtr msg);
    [DllImport("user32.dll")] static extern bool PostThreadMessageW(uint thread, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] static extern bool OpenClipboard(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool CloseClipboard();
    [DllImport("user32.dll")] static extern bool EmptyClipboard();
    [DllImport("user32.dll")] static extern IntPtr GetClipboardOwner();
    [DllImport("user32.dll")] static extern uint GetClipboardSequenceNumber();
    [DllImport("user32.dll", SetLastError=true)] static extern int CountClipboardFormats();
    [DllImport("user32.dll")] static extern IntPtr GetClipboardData(uint format);
    [DllImport("user32.dll")] static extern IntPtr SetClipboardData(uint format, IntPtr handle);
    [DllImport("kernel32.dll")] static extern IntPtr GlobalAlloc(uint flags, UIntPtr size);
    [DllImport("kernel32.dll")] static extern IntPtr GlobalLock(IntPtr handle);
    [DllImport("kernel32.dll")] static extern bool GlobalUnlock(IntPtr handle);
    [DllImport("kernel32.dll")] static extern UIntPtr GlobalSize(IntPtr handle);
    [DllImport("kernel32.dll")] static extern IntPtr GlobalFree(IntPtr handle);
    [DllImport("shell32.dll", CharSet=CharSet.Unicode)]
    static extern uint DragQueryFile(IntPtr drop, uint index, StringBuilder path, uint length);

    readonly Thread thread;
    IntPtr window, owner;
    uint sequence;
    bool ours;

    public AtlasClipboardPeer() {
        using var ready = new ManualResetEventSlim();
        thread = new Thread(() => {
            window = CreateWindowEx(0, "STATIC", "AtlasClipboardPeer", 0, 0, 0, 0, 0,
                new IntPtr(-3), IntPtr.Zero, IntPtr.Zero, IntPtr.Zero); // HWND_MESSAGE
            ready.Set();
            if (window == IntPtr.Zero) return;
            var msg = Marshal.AllocHGlobal(64);
            try {
                while (GetMessageW(msg, IntPtr.Zero, 0, 0) > 0) DispatchMessageW(msg);
            } finally { Marshal.FreeHGlobal(msg); DestroyWindow(window); }
        }) { IsBackground = true };
        thread.Start();
        ready.Wait();
        Require(window != IntPtr.Zero, "Clipboard peer window unavailable.");
    }
    static void Require(bool ok, string message) {
        if (!ok) throw new InvalidOperationException(message);
    }
    void Open() {
        for (int i=0; i<25; i++) {
            if (OpenClipboard(window)) return;
            Thread.Sleep(20);
        }
        throw new InvalidOperationException("Clipboard busy.");
    }
    public bool Begin(bool replace) {
        Open();
        try {
            int formats = CountClipboardFormats();
            Require(formats != 0 || Marshal.GetLastWin32Error() == 0, "Cannot count formats.");
            if (formats != 0 && !replace) return false;
            sequence = GetClipboardSequenceNumber();
            owner = GetClipboardOwner();
            Require(sequence != 0, "Clipboard sequence unavailable.");
            return true;
        } finally { CloseClipboard(); }
    }
    bool Unchanged() => GetClipboardSequenceNumber() == sequence && GetClipboardOwner() == owner;
    public void AssertUnchanged() {
        Open();
        try { Require(Unchanged(), "Clipboard changed outside the probe. Stopping."); }
        finally { CloseClipboard(); }
    }
    // Only compare the known number of UTF-16 code units. Never return raw data.
    static bool Matches(string expected) {
        var block = GetClipboardData(UnicodeText);
        if (block == IntPtr.Zero || GlobalSize(block).ToUInt64() < (ulong)(expected.Length+1)*2) return false;
        var ptr = GlobalLock(block);
        if (ptr == IntPtr.Zero) return false;
        try {
            for (int i=0; i<expected.Length; i++)
                if ((ushort)Marshal.ReadInt16(ptr,2*i) != expected[i]) return false;
            return Marshal.ReadInt16(ptr,2*expected.Length) == 0;
        } finally { GlobalUnlock(block); }
    }
    static bool MatchesFile(string expected) {
        var drop = GetClipboardData(FileDrop);
        if (drop == IntPtr.Zero || DragQueryFile(drop,uint.MaxValue,null,0) != 1 ||
            DragQueryFile(drop,0,null,0) != expected.Length) return false;
        var path = new StringBuilder(expected.Length+1);
        return DragQueryFile(drop,0,path,(uint)path.Capacity) == expected.Length &&
            String.Equals(path.ToString(), expected, StringComparison.OrdinalIgnoreCase);
    }
    public void VerifyAndReplace(IntPtr atlas, uint published, string file) {
        Open();
        try {
            var source = GetClipboardOwner();
            // GPUI opens text with NULL owner. A file drop has an actual HWND.
            Require(published != 0 && published != sequence && published == GetClipboardSequenceNumber()
                && (source == atlas || (file.Length == 0 && source == IntPtr.Zero)),
                "Unexpected publisher or sequence. Stopping.");
            Require(file.Length == 0 ? Matches("ATLAS_SELECTED") : MatchesFile(file),
                "Published format or test value did not match.");
            Require(source == GetClipboardOwner() && published == GetClipboardSequenceNumber(),
                "Clipboard changed during validation.");
            var data = Encoding.Unicode.GetBytes(Marker + "\0");
            var block = GlobalAlloc(2,(UIntPtr)data.Length);
            Require(block != IntPtr.Zero, "GlobalAlloc failed.");
            try {
                var ptr = GlobalLock(block);
                Require(ptr != IntPtr.Zero, "GlobalLock failed.");
                try { Marshal.Copy(data,0,ptr,data.Length); } finally { GlobalUnlock(block); }
                Require(EmptyClipboard(), "Could not replace the confirmed test item.");
                Require(SetClipboardData(UnicodeText,block) != IntPtr.Zero, "Setting marker failed.");
                block = IntPtr.Zero; // ownership transferred to Windows
                owner = window;
                sequence = GetClipboardSequenceNumber();
                ours = true;
            } finally { if (block != IntPtr.Zero) GlobalFree(block); }
        } finally { CloseClipboard(); }
        AssertUnchanged();
    }
    public void Dispose() {
        try {
            if (ours) {
                Open();
                try {
                    if (Unchanged() && Matches(Marker) && Unchanged())
                        Require(EmptyClipboard(), "Could not clear our test marker.");
                } finally { CloseClipboard(); }
            }
        } finally {
            uint id = GetWindowThreadProcessId(window, out _);
            if (id != 0) PostThreadMessageW(id, 0x12, IntPtr.Zero, IntPtr.Zero); // WM_QUIT
            thread.Join(1000);
        }
    }
}
'@
}

$peer = [AtlasClipboardPeer]::new()
try {
    if (-not $peer.Begin($ReplaceClipboard.IsPresent)) {
        Write-Host '[SKIP] Clipboard is not empty. Leave it intact unless explicitly running with -ReplaceClipboard.'
        return
    }
    $folder = New-ProbeFolder 'clipboardcheck'
    $sub = New-Item -ItemType Directory -Path (Join-Path $folder '目标')
    $source = Join-Path $folder '复制 sample.txt'
    $leaf = Join-Path $sub.FullName 'original.txt'
    [IO.File]::WriteAllText($source, 'source')
    [IO.File]::WriteAllText($leaf, 'original')
    $options = @{
        grid=$false; find=$false; terminalCheck=$true; systemClipboard=$true
        method='Windows CF_UNICODETEXT + CF_HDROP via independent process and real Git Bash. Known fixture data only.'
    }
    Invoke-GpuiProbe $Gpui $folder $options {
        param($app,$hwnd,$clock,$steps)
        function Send-ProbeKey([int]$vk,[int]$scan) {
            [AtlasGpuiProbe]::Key($hwnd,$app.Id,$vk,$scan)
            Start-Sleep -Milliseconds 140
        }
        function Send-ProbeLine([string]$line) {
            foreach ($unit in $line.ToCharArray()) {
                [AtlasGpuiProbe]::Post($hwnd,$app.Id,0x102,[int]$unit,1)
            }
            Send-ProbeKey 0x0d 0x1c
        }
        function Wait-ClipboardStep([string]$stage,[string]$pattern) {
            $limit = $clock.ElapsedMilliseconds + 5000
            do {
                if ($app.HasExited) { throw "Window closed during $stage" }
                $title = [AtlasGpuiProbe]::Caption($hwnd,$app.Id)
                if ($title -match 'shell=failed') { throw "Shell exited during $stage" }
                if ($title -match $pattern) {
                    # No clipboard contents, handles, or window titles in the report.
                    $steps.Add([ordered]@{step=$stage;elapsedMs=$clock.ElapsedMilliseconds})
                    Write-Host "PASS $stage"
                    return $title
                }
                Start-Sleep -Milliseconds 40
            } while ($clock.ElapsedMilliseconds -lt $limit -and $clock.Elapsed.TotalSeconds -lt $TimeoutSeconds)
            throw "Timeout during $stage"
        }

        $null = Wait-ClipboardStep 'system clipboard probe' '2/2 .*shell=ready .*focus=true .*pubseq=0\b'
        Send-ProbeLine "printf 'ATLAS_%s\n' SELECTED"
        $title = Wait-ClipboardStep 'known output' 'out=ATLAS_SELECTED \| hit='
        if ($title -notmatch 'hit=(\d+),(\d+),(\d+)') { throw 'Missing terminal hit coordinates' }
        $start = [int]$Matches[1] -bor ([int]$Matches[2] -shl 16)
        $end = [int]$Matches[3] -bor ([int]$Matches[2] -shl 16)
        [AtlasGpuiProbe]::Post($hwnd,$app.Id,0x200,0,$start)
        [AtlasGpuiProbe]::Post($hwnd,$app.Id,0x201,1,$start)
        [AtlasGpuiProbe]::Post($hwnd,$app.Id,0x200,1,$end)
        [AtlasGpuiProbe]::Post($hwnd,$app.Id,0x202,0,$end)
        $null = Wait-ClipboardStep 'select marker' 'out=ATLAS_SELECTED .*sel=14\b'
        $peer.AssertUnchanged()
        [AtlasGpuiProbe]::Post($hwnd,$app.Id,0x204,2,$end)
        [AtlasGpuiProbe]::Post($hwnd,$app.Id,0x205,0,$end)
        $title = Wait-ClipboardStep 'right click published' 'pubseq=[1-9]\d*'
        if ($title -notmatch 'pubseq=(\d+)') { throw 'Missing text publication sequence' }
        $published = [uint32]$Matches[1]
        $peer.VerifyAndReplace($hwnd,$published,'')
        $steps.Add([ordered]@{step='peer confirmed CF_UNICODETEXT';elapsedMs=$clock.ElapsedMilliseconds})

        # Bash read consumes the paste as data. No clipboard string is interpolated
        # into an executed command. GPUI also accepts only the fixed marker here.
        Send-ProbeLine 'echo ATLAS_"WAIT"; read -r v && [[ "$v" == $''ATLAS_\u4e2d\u6587\U0001f4c1'' ]] && echo ATLAS_"PASTED"'
        $null = Wait-ClipboardStep 'Bash waiting for data' 'focus=true .*out=ATLAS_WAIT '
        $peer.AssertUnchanged()
        Send-ProbeKey 0x77 0x42 # F8 -> GPUI Ctrl+V
        Send-ProbeKey 0x0d 0x1c
        $null = Wait-ClipboardStep 'Unicode and emoji read back exactly' 'out=ATLAS_PASTED '

        Send-ProbeKey 0x78 0x43 # collapse
        $null = Wait-ClipboardStep 'file focus' 'hidden=true .*focus=false'
        Send-ProbeKey 0x23 0x14f # End, only file
        $null = Wait-ClipboardStep 'selected source' 'selected=1\b'
        $peer.AssertUnchanged()
        Send-ProbeKey 0x76 0x41 # F7 -> GPUI Ctrl+C
        $title = Wait-ClipboardStep 'file published' "pubseq=(?!$published\b)[1-9]\d* .*rejected=false"
        if ($title -notmatch 'pubseq=(\d+)') { throw 'Missing file publication sequence' }
        $peer.VerifyAndReplace($hwnd,[uint32]$Matches[1],$source)
        $steps.Add([ordered]@{step='peer confirmed CF_HDROP and replaced it with text';elapsedMs=$clock.ElapsedMilliseconds})
        Send-ProbeKey 0x24 0x147 # Home, only folder
        Send-ProbeKey 0x0d 0x1c
        $null = Wait-ClipboardStep 'destination before stale paste' '1/1 .*focus=false .*rejected=false'
        $peer.AssertUnchanged()
        Send-ProbeKey 0x77 0x42
        $null = Wait-ClipboardStep 'reject stale file clipboard' '1/1 .*rejected=true'
        $peer.AssertUnchanged()
        if ([IO.File]::ReadAllText($source) -ne 'source' -or [IO.File]::ReadAllText($leaf) -ne 'original' -or
            [IO.Directory]::GetFileSystemEntries($sub.FullName).Length -ne 1) {
            throw 'Files changed after stale paste.'
        }
    }
} finally {
    $peer.Dispose()
}
