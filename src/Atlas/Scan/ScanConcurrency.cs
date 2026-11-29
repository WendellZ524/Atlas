using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace Atlas.Scan;

internal static class ScanConcurrency
{
    private const uint StorageQueryProperty = 0x002d1400;
    private const int StorageDeviceSeekPenaltyProperty = 7;

    internal static int WorkerCount(byte? seekPenalty) => seekPenalty switch
    {
        0 => Math.Clamp(Environment.ProcessorCount, 2, 8),
        1 => 1,
        _ => Math.Clamp(Environment.ProcessorCount, 2, 4)
    };

    internal static (int Count, char? Volume) ForPath(string path)
    {
        byte? penalty = SeekPenaltyForPath(path, out var letter);
        return (WorkerCount(penalty), penalty == 0 ? letter : null);
    }

    private static byte? SeekPenaltyForPath(string path, out char? letter)
    {
        letter = null;
        // Resolve the mount point as a directory can be on a different disk from its drive letter.
        if (path.StartsWith(@"\\?\", StringComparison.Ordinal)) path = path[4..];
        if (path.Length < 3 || !char.IsAsciiLetter(path[0]) || path[1] != ':')
            return null;
        var mount = new StringBuilder(Math.Max(260, path.Length + 2));
        if (!GetVolumePathNameW(path, mount, mount.Capacity)) return null;
        var volume = new StringBuilder(64);
        if (!GetVolumeNameForVolumeMountPointW(mount.ToString(), volume, volume.Capacity))
            return null;

        // Metadata-only volume handle. Some USB bridges, shares and virtual disks omit this property.
        using var handle = CreateFileW(volume.ToString().TrimEnd('\\'), 0,
            FileShare.ReadWrite | FileShare.Delete, 0, FileMode.Open, 0, 0);
        if (handle.IsInvalid) return null;
        var query = new PropertyQuery { PropertyId = StorageDeviceSeekPenaltyProperty };
        if (!DeviceIoControl(handle, StorageQueryProperty, in query, Marshal.SizeOf<PropertyQuery>(),
                out var descriptor, Marshal.SizeOf<SeekPenalty>(), out int count, 0))
            return null;
        if (count < 9 || descriptor.Size < 9 || descriptor.Version < 9) return null;
        if (descriptor.IncursSeekPenalty == 0)
        {
            string mountPath = mount.ToString();
            if (mountPath.Length == 3 && mountPath[1] == ':' && mountPath[2] == '\\')
                letter = char.ToUpperInvariant(mountPath[0]);
            else
            {
                // A directory mount may have a completely different drive letter from the scan path.
                var names = new char[2048];
                if (GetVolumePathNamesForVolumeNameW(volume.ToString(), names, names.Length, out _))
                    foreach (string item in new string(names).Split('\0',StringSplitOptions.RemoveEmptyEntries))
                        if (item.Length == 3 && item[1] == ':' && item[2] == '\\')
                        { letter = char.ToUpperInvariant(item[0]); break; }
            }
        }
        return descriptor.IncursSeekPenalty;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PropertyQuery { public int PropertyId, QueryType; public byte AdditionalParameters; }

    [StructLayout(LayoutKind.Sequential)]
    private struct SeekPenalty { public uint Version, Size; public byte IncursSeekPenalty; }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern bool GetVolumePathNameW(string path, StringBuilder mount, int length);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern bool GetVolumeNameForVolumeMountPointW(string mount, StringBuilder volume, int length);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern bool GetVolumePathNamesForVolumeNameW(string volume, [Out] char[] names, int length, out int needed);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern SafeFileHandle CreateFileW(string path, uint access, FileShare share,
        nint security, FileMode disposition, uint flags, nint template);

    [DllImport("kernel32.dll", ExactSpelling = true)]
    private static extern bool DeviceIoControl(SafeFileHandle handle, uint control, in PropertyQuery input,
        int inputSize, out SeekPenalty output, int outputSize, out int returned, nint overlapped);
}
