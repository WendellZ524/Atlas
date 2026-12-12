using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace Atlas;

internal static class NativeTransfer
{
    private delegate uint CopyCallback(long total, long copied, long streamSize, long streamCopied,
        uint streamNumber, uint reason, nint source, nint target, nint context);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true, ExactSpelling = true)]
    private static extern bool CopyFileExW(string source, string target, CopyCallback callback,
        nint context, nint cancel, uint flags);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true, ExactSpelling = true)]
    private static extern SafeFileHandle CreateFileW(string path, uint access, uint share,
        nint security, uint disposition, uint flags, nint template);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true, ExactSpelling = true)]
    private static extern uint GetFinalPathNameByHandleW(SafeFileHandle handle, StringBuilder path,
        uint length, uint flags);

    [StructLayout(LayoutKind.Sequential)]
    private struct FileIdentity
    {
        public uint Attributes;
        public System.Runtime.InteropServices.ComTypes.FILETIME Created, Accessed, Modified;
        public uint Volume, SizeHigh, SizeLow, Links, IndexHigh, IndexLow;
    }

    [DllImport("kernel32.dll", SetLastError = true, ExactSpelling = true)]
    private static extern bool GetFileInformationByHandle(SafeFileHandle handle, out FileIdentity identity);

    private static string LongPath(string path)
    {
        if (path.StartsWith(@"\\?\")) return path;
        return path.StartsWith(@"\\") ? @"\\?\UNC\" + path[2..] : @"\\?\" + path;
    }

    internal static void CheckAncestors(string path)
    {
        for (string? current = path; current != null; current = Path.GetDirectoryName(current))
        {
            if ((File.GetAttributes(current) & FileAttributes.ReparsePoint) != 0)
                throw new IOException($"路径包含链接或重解析点，已跳过 {current}");
        }
    }

    // An open directory handle without FILE_SHARE_DELETE also pins its name during publication.
    internal static SafeFileHandle OpenDirectory(string path) => OpenForIdentity(path, 3);

    // Keep the complete current directory chain pinned while processing siblings. This
    // avoids per-file ancestor probes and prevents switching a parent to a junction.
    internal sealed class DirectoryAnchor : IDisposable
    {
        private readonly List<(string Path, SafeFileHandle Handle)> chain = [];

        internal void Hold(string path)
        {
            if (chain.Count > 0 && chain[^1].Path == path) return;
            var needed = new Stack<string>();
            for (string? part = path; part != null; part = Path.GetDirectoryName(part)) needed.Push(part);
            int shared = 0;
            while (shared < chain.Count && needed.TryPeek(out var next)
                   && next == chain[shared].Path)
            {
                needed.Pop();
                shared++;
            }
            ReleaseAfter(shared);
            while (needed.TryPop(out var component))
            {
                var handle = OpenForIdentity(component, 3, 0x02200000); // OPEN_REPARSE_POINT | BACKUP_SEMANTICS
                if (!GetFileInformationByHandle(handle, out var info) ||
                    ((FileAttributes)info.Attributes & (FileAttributes.Directory | FileAttributes.ReparsePoint)) != FileAttributes.Directory)
                {
                    handle.Dispose();
                    throw new IOException($"路径包含重解析点或非目录项 {component}");
                }
                chain.Add((component, handle));
            }
        }

        public void Dispose() => ReleaseAfter(0);

        private void ReleaseAfter(int shared)
        {
            for (int i = chain.Count - 1; i >= shared; i--) chain[i].Handle.Dispose();
            chain.RemoveRange(shared, chain.Count - shared);
        }
    }

    private static SafeFileHandle OpenForIdentity(string path, uint share = 7, uint flags = 0x02000000)
    {
        var handle = CreateFileW(LongPath(path), 0, share, 0, 3, flags, 0);
        if (!handle.IsInvalid) return handle;
        var error = Marshal.GetLastWin32Error();
        handle.Dispose();
        throw new IOException($"{path} · {new Win32Exception(error).Message}");
    }

    [DllImport("kernel32.dll")]
    private static extern bool GetFileInformationByHandleEx(SafeFileHandle handle, int infoClass,
        out uint flags, uint size);

    internal static StringComparer TargetComparer(string directory)
    {
        using var handle = OpenDirectory(directory);
        const int FileCaseSensitiveInfo = 23;
        const uint FileCsFlagCaseSensitiveDir = 1;
        // Treat unsupported volumes conservatively.
        return GetFileInformationByHandleEx(handle, FileCaseSensitiveInfo, out var flags, sizeof(uint))
            && (flags & FileCsFlagCaseSensitiveDir) != 0
            ? StringComparer.Ordinal : StringComparer.OrdinalIgnoreCase;
    }

    internal static string FinalPath(string path)
    {
        using var handle = OpenForIdentity(path);
        var result = new StringBuilder(512);
        uint count = GetFinalPathNameByHandleW(handle, result, (uint)result.Capacity, 0);
        if (count >= result.Capacity)
        {
            result.EnsureCapacity(checked((int)count + 1));
            count = GetFinalPathNameByHandleW(handle, result, (uint)result.Capacity, 0);
        }
        if (count == 0 || count >= result.Capacity)
            throw new IOException($"无法识别路径 {path} · {new Win32Exception(Marshal.GetLastWin32Error()).Message}");
        return Path.TrimEndingDirectorySeparator(result.ToString());
    }

    internal static bool SameFile(SafeFileHandle source, string destination)
    {
        using var other = OpenForIdentity(destination);
        if (!GetFileInformationByHandle(source, out var a) || !GetFileInformationByHandle(other, out var b))
            throw new IOException($"无法识别目标文件 {destination}");
        return (a.IndexLow != 0 || a.IndexHigh != 0) &&
            (a.Volume, a.IndexHigh, a.IndexLow) == (b.Volume, b.IndexHigh, b.IndexLow);
    }

    internal static void Copy(string source, string temporary, Action<long> report, CancellationToken token)
    {
        nint cancel = Marshal.AllocHGlobal(sizeof(int));
        try
        {
            Marshal.WriteInt32(cancel, 0);
            using var registration = token.Register(() => Marshal.WriteInt32(cancel, 1));
            CopyCallback callback = (_, copied, _, _, _, _, _, _, _) =>
            {
                report(copied);
                return token.IsCancellationRequested ? 1u : 0u;
            };
            if (!CopyFileExW(LongPath(source), LongPath(temporary), callback, 0, cancel, 0))
            {
                int error = Marshal.GetLastWin32Error();
                token.ThrowIfCancellationRequested();
                throw new IOException(new Win32Exception(error).Message);
            }
        }
        finally
        {
            Marshal.FreeHGlobal(cancel);
        }
    }
}

// Conservative overlap protection is independent of case-sensitive selection.
internal sealed class SourceOverlap
{
    private readonly HashSet<string> names;
    private readonly string[] sorted;

    internal SourceOverlap(IEnumerable<string> sources)
    {
        names = sources.ToHashSet(StringComparer.OrdinalIgnoreCase);
        sorted = names.Order(StringComparer.OrdinalIgnoreCase).ToArray();
    }

    internal bool ContainsAncestor(string target)
    {
        for (string? path = target; path != null; path = Path.GetDirectoryName(path))
            if (names.Contains(path)) return true;
        return false;
    }

    internal bool ContainsChild(string target)
    {
        string prefix = Path.EndsInDirectorySeparator(target) ? target : target + Path.DirectorySeparatorChar;
        int index = Array.BinarySearch(sorted, prefix, StringComparer.OrdinalIgnoreCase);
        if (index >= 0) return true;
        index = ~index;
        return index < sorted.Length && sorted[index].StartsWith(prefix, StringComparison.OrdinalIgnoreCase);
    }
}
