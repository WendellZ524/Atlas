using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
public static class AtlasMetadataProbe {
    [StructLayout(LayoutKind.Sequential)]
    public struct Basic {
        public long CreationTime, LastAccessTime, LastWriteTime, ChangeTime;
        public uint FileAttributes;
    }
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern SafeFileHandle CreateFile(string path, uint access, uint share,
        IntPtr security, uint disposition, uint flags, IntPtr template);
    [DllImport("kernel32.dll", SetLastError=true)]
    static extern bool GetFileInformationByHandleEx(SafeFileHandle f, int cls,
        out Basic result, uint size);
    [DllImport("kernel32.dll", SetLastError=true)]
    static extern bool SetFileInformationByHandle(SafeFileHandle f, int cls,
        ref Basic info, uint size);
    static SafeFileHandle Open(string path, uint access) {
        var h = CreateFile(path, access, 7, IntPtr.Zero, 3, 0, IntPtr.Zero);
        if (h.IsInvalid) throw new Win32Exception(Marshal.GetLastWin32Error(), path);
        return h;
    }
    public static Basic Read(string path) {
        using var h = Open(path, 0x80); // FILE_READ_ATTRIBUTES
        if (!GetFileInformationByHandleEx(h, 0, out Basic basic, (uint)Marshal.SizeOf<Basic>()))
            throw new Win32Exception(Marshal.GetLastWin32Error(), path);
        return basic;
    }
    public static Basic[] ReadAll(string root, string[] relativePaths) {
        var snapshots = new Basic[relativePaths.Length];
        for (int i = 0; i < snapshots.Length; i++)
            snapshots[i] = Read(System.IO.Path.Combine(root, relativePaths[i]));
        return snapshots;
    }
    public static void Set(string path, Basic basic) {
        using var h = Open(path, 0x100); // FILE_WRITE_ATTRIBUTES
        if (!SetFileInformationByHandle(h, 0, ref basic, (uint)Marshal.SizeOf<Basic>()))
            throw new Win32Exception(Marshal.GetLastWin32Error(), path);
    }
}
