using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace Atlas;

internal sealed record RobocopyRoot(string Source, string Target, bool Directory);

internal static class RobocopyPlan
{
    internal static List<RobocopyRoot> Prepare(RoboRequest request, CancellationToken token)
    {
        if (request.Threads is < 1 or > 128 || request.Retries is < 0 or > 5)
            throw new ArgumentException("允许 1–128 个线程和 0–5 次重试。");
        if (request.Restartable && !request.Differential)
            throw new ArgumentException("续传需要启用差异更新，才能继续写入原任务留下的部分文件。");
        if (request.Sources.Length == 0) throw new ArgumentException("请选择至少一个来源。");
        string destination = Normalize(request.Destination);
        NativeTransfer.CheckAncestors(destination);
        if (!Directory.Exists(destination)) throw new IOException("目标须为已有文件夹。");
        string actualDestination = NativeTransfer.FinalPath(destination);
        var sourceNames = new HashSet<string>(StringComparer.Ordinal);
        var targetNames = new HashSet<string>(NativeTransfer.TargetComparer(destination));
        var plan = new List<RobocopyRoot>();
        foreach (string input in request.Sources)
        {
            token.ThrowIfCancellationRequested();
            string source = Normalize(input);
            string name = Path.GetFileName(source);
            if (name.Length == 0) throw new ArgumentException("请选择驱动器内的文件或文件夹。");
            if (name.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0) throw new ArgumentException($"不支持通配符或无效文件名：{name}");
            NativeTransfer.CheckAncestors(source);
            bool directory = File.GetAttributes(source).HasFlag(FileAttributes.Directory);
            if (!directory && name.StartsWith('-'))
                throw new IOException($"请通过父目录复制以短横线开头的文件，避免原生命令将文件名作为选项：{name}");
            string actualSource = NativeTransfer.FinalPath(source);
            if (!sourceNames.Add(actualSource)) continue;
            string target = Path.Combine(destination, name);
            var attributes = AttributesOrMissing(target);
            if (attributes.HasValue)
            {
                ValidateEntry(target, attributes.Value, request.Differential);
                if (directory != attributes.Value.HasFlag(FileAttributes.Directory))
                    throw new IOException($"目标有同名的不同类型项目：{target}");
            }
            string actualTarget = attributes.HasValue ? NativeTransfer.FinalPath(target) : Path.Combine(actualDestination, name);
            if (!targetNames.Add(actualTarget)) throw new IOException($"多个来源会写入同一目标：{target}");
            plan.Add(new(source, target, directory));
        }
        var overlapNames = sourceNames.ToHashSet(StringComparer.OrdinalIgnoreCase);
        var sortedSources = overlapNames.Order(StringComparer.OrdinalIgnoreCase).ToArray();
        foreach (string target in targetNames)
        {
            // Includes canonical paths for DOS short-name aliases and mount-point spellings.
            for (string? ancestor = target; ancestor is not null; ancestor = Path.GetDirectoryName(ancestor))
                if (overlapNames.Contains(ancestor)) throw new IOException($"复制目标与来源重叠：{target}");
            string prefix = Path.EndsInDirectorySeparator(target) ? target : target + Path.DirectorySeparatorChar;
            int firstChild = Array.BinarySearch(sortedSources, prefix, StringComparer.OrdinalIgnoreCase);
            if (firstChild < 0) firstChild = ~firstChild;
            if (firstChild < sortedSources.Length && sortedSources[firstChild].StartsWith(prefix, StringComparison.OrdinalIgnoreCase))
                throw new IOException($"目标目录包含另一个来源：{target}");
        }
        foreach (var root in plan)
            if (root.Directory && Directory.Exists(root.Target))
                CheckTargetTree(root.Target, request.Differential, token);
        return plan;
    }

    private static string Normalize(string value)
    {
        if (!Path.IsPathFullyQualified(value)) throw new ArgumentException($"请输入完整路径：{value}");
        if (value.StartsWith(@"\\?\UNC\", StringComparison.OrdinalIgnoreCase)) value = @"\\" + value[8..];
        else if (value.StartsWith(@"\\?\") && value.Length >= 7 && value[5] == ':') value = value[4..];
        else if (value.StartsWith(@"\\?\") || value.StartsWith(@"\\.\"))
            throw new ArgumentException("请选择磁盘或网络共享上的文件系统路径。");
        string path = Path.TrimEndingDirectorySeparator(Path.GetFullPath(value));
        if (path.AsSpan(Path.GetPathRoot(path)!.Length).Contains(':')) throw new ArgumentException("请选择完整文件或文件夹。");
        return path;
    }

    private static FileAttributes? AttributesOrMissing(string path)
    {
        try { return File.GetAttributes(path); }
        catch (FileNotFoundException) { return null; }
        catch (DirectoryNotFoundException) { return null; }
    }

    private static void CheckTargetTree(string root, bool differential, CancellationToken token)
    {
        var pending = new Stack<string>();
        pending.Push(root);
        while (pending.TryPop(out var path))
        {
            token.ThrowIfCancellationRequested();
            var attributes = File.GetAttributes(path);
            ValidateEntry(path, attributes, differential);
            if (attributes.HasFlag(FileAttributes.Directory))
                foreach (string child in Directory.EnumerateFileSystemEntries(path))
                {
                    token.ThrowIfCancellationRequested();
                    pending.Push(child);
                }
        }
    }

    private static void ValidateEntry(string path, FileAttributes attributes, bool differential)
    {
        if (attributes.HasFlag(FileAttributes.ReparsePoint))
            throw new IOException($"目标包含重解析点，无法直接写入：{path}");
        if (!differential || attributes.HasFlag(FileAttributes.Directory)) return;
        // Robocopy writes into the existing file. Refuse to change other names of the same file.
        using var handle = NativeTransfer.OpenDirectory(path);
        if (!GetFileInformationByHandleEx(handle, 1, out var info, (uint)Marshal.SizeOf<StandardInfo>()))
            throw new IOException($"无法核实目标硬链接：{path} · {new Win32Exception(Marshal.GetLastWin32Error()).Message}");
        if (info.Links > 1) throw new IOException($"差异更新跳过含多个硬链接的目标：{path}");
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct StandardInfo
    {
        public long AllocationSize, EndOfFile;
        public uint Links;
        public byte DeletePending, Directory;
    }

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetFileInformationByHandleEx(SafeFileHandle handle, int infoClass, out StandardInfo info, uint size);
}
