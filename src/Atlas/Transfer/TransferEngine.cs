using System.IO;
using System.Security.Cryptography;

namespace Atlas;

internal sealed record CopyRequest(string[] Sources, string Destination, bool Overwrite, bool Verify);
internal sealed record CopyUpdate(string Phase, string Path, long CopiedBytes, long TotalBytes,
    long AccountedBytes, int Files, int Skipped, int Errors, double BytesPerSecond);
internal sealed record CopyResult(int Files, int Skipped, int Errors, long Bytes, bool Changed,
    bool Canceled, IReadOnlyList<string> Notes);

internal static class TransferEngine
{
    private sealed record Entry(string Source, string Target, bool Directory, long Length);

    internal static Task<CopyResult> RunAsync(CopyRequest request, Action<CopyUpdate> progress,
        CancellationToken token, int smallFileWorkers = 4) => Task.Run(() => Run(request, progress, token, smallFileWorkers));

    private static CopyResult Run(CopyRequest request, Action<CopyUpdate> progress, CancellationToken token, int smallFileWorkers)
    {
        var plan = new List<Entry>();
        var status = new TransferProgress(progress);
        bool canceled = false;

        try
        {
            token.ThrowIfCancellationRequested();
            string destination = Normalize(request.Destination);
            NativeTransfer.CheckAncestors(destination);
            using var destinationHandle = NativeTransfer.OpenDirectory(destination);
            if (!Directory.Exists(destination)) throw new IOException("目标须为已有文件夹");
            string destinationFinal = NativeTransfer.FinalPath(destination);
            var roots = new List<(string Source, string Target)>();
            var sourceNames = new HashSet<string>(StringComparer.Ordinal);
            foreach (var input in request.Sources)
            {
                token.ThrowIfCancellationRequested();
                try
                {
                    string source = Normalize(input);
                    string name = Path.GetFileName(source);
                    if (name.Length == 0) throw new IOException("请选择驱动器内的文件或文件夹");
                    NativeTransfer.CheckAncestors(source);
                    string actual = NativeTransfer.FinalPath(source);
                    if (!sourceNames.Add(actual)) continue;
                    roots.Add((source, Path.Combine(destination, name)));
                }
                catch (Exception ex) when (IsFileError(ex)) { status.Note(input, ex.Message, true); }
            }
            if (request.Sources.Length == 0) throw new IOException("请选择至少一个来源");
            var overlapNames = sourceNames.ToHashSet(StringComparer.OrdinalIgnoreCase);
            var sortedSources = overlapNames.Order(StringComparer.OrdinalIgnoreCase).ToArray();
            // Check every root before writing; aliases such as short names resolve through file handles.
            var targets = new HashSet<string>(NativeTransfer.TargetComparer(destination));
            foreach (var root in roots)
            {
                // Exact duplicate targets still follow the requested skip/overwrite order.
                if (!targets.Add(root.Target) && targets.TryGetValue(root.Target, out var prior) && prior != root.Target)
                    throw new IOException($"目标不区分大小写：{prior} / {root.Target}");
                var targetAttrs = AttributesOrMissing(root.Target);
                if (targetAttrs.HasValue && (targetAttrs.Value & FileAttributes.ReparsePoint) != 0)
                    throw new IOException($"目标包含重解析点 {root.Target}");
                string actualTarget = targetAttrs.HasValue
                    ? NativeTransfer.FinalPath(root.Target)
                    : Path.Combine(destinationFinal, Path.GetFileName(root.Target));
                if (OverlapsSource(actualTarget, overlapNames, sortedSources))
                    throw new IOException($"复制目标与来源重叠 {root.Target}");
            }

            status.Report("枚举中", destination, force: true);
            var pending = new Stack<(string Source, string Target)>();
            using var sourceFolders = new NativeTransfer.DirectoryAnchor();
            using var targetFolders = new NativeTransfer.DirectoryAnchor();
            foreach (var root in roots.AsEnumerable().Reverse())
                pending.Push((root.Source, root.Target));
            while (pending.TryPop(out var item))
            {
                token.ThrowIfCancellationRequested();
                try
                {
                    var attributes = File.GetAttributes(item.Source);
                    if ((attributes & FileAttributes.ReparsePoint) != 0)
                    {
                        status.Note(item.Source, "已跳过重解析点", false);
                        continue;
                    }
                    bool dir = (attributes & FileAttributes.Directory) != 0;
                    long length = dir ? 0 : new FileInfo(item.Source).Length;
                    plan.Add(new(item.Source, item.Target, dir, length));
                    status.AdjustTotal(length);
                    status.Report("枚举中", item.Source);
                    if (dir)
                    {
                        sourceFolders.Hold(item.Source);
                        foreach (var child in Directory.EnumerateFileSystemEntries(item.Source))
                        {
                            token.ThrowIfCancellationRequested();
                            pending.Push((child, Path.Combine(item.Target, Path.GetFileName(child))));
                        }
                    }
                }
                catch (Exception ex) when (IsFileError(ex)) { status.Note(item.Source, ex.Message, true); }
            }

            status.Report("复制中", destination, force: true);
            Execute(plan, request, smallFileWorkers, sourceFolders, targetFolders, status, token);
            status.Report("完成", destination, force: true);
        }
        catch (OperationCanceledException) { canceled = true; }
        catch (Exception ex) when (IsFileError(ex)) { status.Note("任务", ex.Message, true); }
        return status.Result(canceled);
    }

    private static void Execute(List<Entry> plan, CopyRequest request, int smallFileWorkers,
        NativeTransfer.DirectoryAnchor sourceFolders, NativeTransfer.DirectoryAnchor targetFolders,
        TransferProgress status, CancellationToken token)
    {
        var options = new ParallelOptions
        {
            CancellationToken = token,
            MaxDegreeOfParallelism = Math.Clamp(smallFileWorkers, 1, 8),
        };
        var drives = new Dictionary<string, bool>(StringComparer.OrdinalIgnoreCase);
        bool LocalFixed(string path)
        {
            var root = Path.GetPathRoot(path)!;
            if (!drives.TryGetValue(root, out bool local))
                drives[root] = local = !root.StartsWith(@"\\\\") && new DriveInfo(root).DriveType == DriveType.Fixed;
            return local;
        }

        for (int index = 0; index < plan.Count;)
        {
            token.ThrowIfCancellationRequested();
            var entry = plan[index];
            int end = index + 1;
            string parent = Path.GetDirectoryName(entry.Target)!;
            try
            {
                targetFolders.Hold(parent);
                if (entry.Directory)
                {
                    var existing = AttributesOrMissing(entry.Target);
                    if (existing == null)
                    {
                        Directory.CreateDirectory(entry.Target);
                        status.DirectoryCreated();
                    }
                    else if ((existing & FileAttributes.ReparsePoint) != 0)
                        status.Note(entry.Target, "已跳过目标重解析点", false);
                    else if ((existing & FileAttributes.Directory) == 0)
                        status.Note(entry.Target, "已有同名文件，无法创建文件夹", true);
                    continue;
                }

                string sourceParent = Path.GetDirectoryName(entry.Source)!;
                sourceFolders.Hold(sourceParent);
                // Run siblings from the same source and destination together while both directory
                // chains are pinned. Preserve plan order across directories, aliases and collisions.
                if (options.MaxDegreeOfParallelism > 1 && SmallFile(entry)
                    && LocalFixed(sourceParent) && LocalFixed(parent))
                {
                    var names = new HashSet<string>(StringComparer.OrdinalIgnoreCase) { Path.GetFileName(entry.Target) };
                    while (end < plan.Count && SmallFile(plan[end]) &&
                           sourceParent == Path.GetDirectoryName(plan[end].Source) &&
                           parent == Path.GetDirectoryName(plan[end].Target) &&
                           names.Add(Path.GetFileName(plan[end].Target)))
                    {
                        token.ThrowIfCancellationRequested();
                        end++;
                    }
                }
                if (end - index >= 8)
                    Parallel.For(index, end, options, i => CopyFile(plan[i], request, status, token));
                else
                    for (int i = index; i < end; i++) CopyFile(plan[i], request, status, token);
            }
            catch (Exception ex) when (IsFileError(ex))
            {
                status.Note(entry.Source, ex.Message, true);
                if (!entry.Directory) status.FinishFile(entry.Length, 0, false);
            }
            finally { index = end; }
        }
    }

    private static bool SmallFile(Entry entry) =>
        !entry.Directory && entry.Length <= 1024 * 1024 && !Path.GetFileName(entry.Target).Contains('~');

    private static void CopyFile(Entry entry, CopyRequest request, TransferProgress status, CancellationToken token)
    {
        long length = entry.Length, sent = 0;
        bool published = false;
        try
        {
            token.ThrowIfCancellationRequested();
            var existing = AttributesOrMissing(entry.Target);
            if (existing.HasValue)
            {
                if ((existing.Value & FileAttributes.ReparsePoint) != 0)
                {
                    status.Note(entry.Target, "已跳过目标重解析点", false);
                    return;
                }
                if ((existing.Value & FileAttributes.Directory) != 0)
                    throw new IOException("目标位置已有同名文件夹");
                if (!request.Overwrite)
                {
                    status.Note(entry.Target, "已跳过同名文件", false);
                    return;
                }
            }
            using var sourceLock = File.OpenHandle(entry.Source, FileMode.Open, FileAccess.Read, FileShare.Read);
            if ((File.GetAttributes(entry.Source) & FileAttributes.ReparsePoint) != 0)
                throw new IOException("来源已变为重解析点");
            if (existing.HasValue && NativeTransfer.SameFile(sourceLock, entry.Target))
                throw new IOException("来源与目标指向同一文件");
            length = RandomAccess.GetLength(sourceLock);
            status.AdjustTotal(length - entry.Length);
            string parent = Path.GetDirectoryName(entry.Target)!;
            string temporary = Path.Combine(parent, $".atlas-{Guid.NewGuid():N}.partial");
            using (File.Open(temporary, FileMode.CreateNew, FileAccess.Write, FileShare.None)) { }
            try
            {
                void ReportBytes(long bytes)
                {
                    long current = Math.Clamp(bytes, sent, length);
                    status.Sent(current - sent, entry.Source);
                    sent = current;
                }
                status.StartNative();
                try
                {
                    NativeTransfer.Copy(entry.Source, temporary, ReportBytes, token);
                    ReportBytes(length);
                }
                finally { status.EndNative(); }
                if (request.Verify)
                {
                    void VerifyProgress() => status.Report("校验中", entry.Source);
                    VerifyProgress();
                    if (!Hash(entry.Source, token, VerifyProgress).AsSpan().SequenceEqual(Hash(temporary, token, VerifyProgress)))
                        throw new IOException("SHA-256 校验失败");
                }
                token.ThrowIfCancellationRequested();
                File.Move(temporary, entry.Target, request.Overwrite);
                published = true;
            }
            finally
            {
                if (File.Exists(temporary))
                {
                    File.SetAttributes(temporary, FileAttributes.Normal);
                    File.Delete(temporary);
                }
            }
        }
        catch (Exception ex) when (IsFileError(ex)) { status.Note(entry.Source, ex.Message, true); }
        finally { status.FinishFile(length, sent, published); }
    }

    private static bool IsFileError(Exception ex) =>
        ex is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException
            or System.Security.SecurityException;

    private static FileAttributes? AttributesOrMissing(string path)
    {
        try { return File.GetAttributes(path); }
        catch (FileNotFoundException) { return null; }
        catch (DirectoryNotFoundException) { return null; }
    }

    private static bool OverlapsSource(string target, HashSet<string> sourceNames, string[] sortedSources)
    {
        for (string? path = target; path != null; path = Path.GetDirectoryName(path))
            if (sourceNames.Contains(path)) return true;
        string prefix = Path.EndsInDirectorySeparator(target) ? target : target + Path.DirectorySeparatorChar;
        int index = Array.BinarySearch(sortedSources, prefix, StringComparer.OrdinalIgnoreCase);
        if (index >= 0) return true;
        index = ~index;
        return index < sortedSources.Length && sortedSources[index].StartsWith(prefix, StringComparison.OrdinalIgnoreCase);
    }

    private static string Normalize(string input)
    {
        if (!Path.IsPathFullyQualified(input)) throw new IOException($"请输入完整路径 {input}");
        if (input.StartsWith(@"\\?\UNC\", StringComparison.OrdinalIgnoreCase)) input = @"\\" + input[8..];
        else if (input.StartsWith(@"\\?\") && input.Length >= 7 && input[5] == ':') input = input[4..];
        else if (input.StartsWith(@"\\?\") || input.StartsWith(@"\\.\"))
            throw new IOException("请选择磁盘或网络共享上的文件系统路径");
        string full = Path.TrimEndingDirectorySeparator(Path.GetFullPath(input));
        if (full.AsSpan(Path.GetPathRoot(full)!.Length).Contains(':'))
            throw new IOException("请选择完整文件，附加数据流会随文件一起复制");
        return full;
    }

    private static byte[] Hash(string path, CancellationToken token, Action pulse)
    {
        using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read, 1,
            FileOptions.SequentialScan);
        var buffer = System.Buffers.ArrayPool<byte>.Shared.Rent(256 * 1024);
        try
        {
            int read;
            while ((read = stream.Read(buffer)) > 0)
            {
                token.ThrowIfCancellationRequested();
                hash.AppendData(buffer, 0, read);
                pulse();
            }
            return hash.GetHashAndReset();
        }
        finally { System.Buffers.ArrayPool<byte>.Shared.Return(buffer); }
    }
}
