using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace Atlas.Scan;

internal static partial class NativeMethods
{
    internal const int ERROR_INVALID_FUNCTION = 1;
    internal const int ERROR_NOT_SUPPORTED = 50;
    internal const int ERROR_INVALID_PARAMETER = 87;

    [DllImport("kernel32.dll", EntryPoint = "CreateFileW", ExactSpelling = true, CharSet = CharSet.Unicode, SetLastError = true)]
    internal static extern SafeFileHandle OpenDirectory(string path, uint access, uint share,
        IntPtr security, uint disposition, uint flags, IntPtr template);

    [StructLayout(LayoutKind.Sequential)]
    internal struct UnicodeName { internal ushort Length, MaximumLength; internal nint Buffer; }

    [StructLayout(LayoutKind.Sequential)]
    internal struct ObjectAttributes
    {
        internal int Length;
        internal nint Root, Name;
        internal uint Flags;
        internal nint Security, QualityOfService;
    }

    [StructLayout(LayoutKind.Sequential)]
    internal struct IoStatus { internal nint Status; internal nuint Information; }

    [StructLayout(LayoutKind.Sequential)]
    internal struct FsDevice { internal uint DeviceType, Characteristics; }

    [DllImport("ntdll.dll", ExactSpelling = true)]
    internal static extern int NtQueryVolumeInformationFile(SafeFileHandle file, out IoStatus status,
        out FsDevice device, int length, int informationClass);

    [DllImport("kernel32.dll", ExactSpelling = true, CharSet = CharSet.Unicode)]
    internal static extern bool GetVolumeInformationByHandleW(SafeFileHandle volume, nint name, int nameLength,
        out uint serial, out uint maxComponent, out uint flags, System.Text.StringBuilder filesystem, int length);

    [DllImport("ntdll.dll", ExactSpelling = true)]
    internal static extern int NtOpenFile(out SafeFileHandle file, uint access,
        in ObjectAttributes attributes, out IoStatus status, uint share, uint options);

    [DllImport("ntdll.dll", ExactSpelling = true)]
    internal static extern int NtQueryDirectoryFile(SafeFileHandle directory, nint completionEvent,
        nint apcRoutine, nint apcContext, out IoStatus status, [Out] byte[] buffer,
        int length, int informationClass, byte returnSingleEntry, nint fileName, byte restartScan);

    [DllImport("ntdll.dll", ExactSpelling = true)]
    internal static extern int RtlNtStatusToDosError(int status);

    internal static bool Unsupported(int error) => error is ERROR_INVALID_FUNCTION or ERROR_NOT_SUPPORTED
        or ERROR_INVALID_PARAMETER or 120 /* ERROR_CALL_NOT_IMPLEMENTED */ or 124 /* ERROR_INVALID_LEVEL */;

    internal const int ERROR_FILE_NOT_FOUND = 2, ERROR_NO_MORE_FILES = 18;

    [StructLayout(LayoutKind.Sequential)]
    internal struct TagInfo { internal uint Attributes, ReparseTag; }

    [StructLayout(LayoutKind.Sequential, Size = 52)]
    internal struct ByHandleInfo { internal uint Attributes; } // BY_HANDLE_FILE_INFORMATION

    [DllImport("kernel32.dll", ExactSpelling = true, SetLastError = true)]
    internal static extern bool GetFileInformationByHandleEx(SafeFileHandle handle, int informationClass,
        out TagInfo attributes, int length);

    [DllImport("kernel32.dll", ExactSpelling = true, SetLastError = true)]
    internal static extern bool GetFileInformationByHandle(SafeFileHandle handle, out ByHandleInfo info);
}
