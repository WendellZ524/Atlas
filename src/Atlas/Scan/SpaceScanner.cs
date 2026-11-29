using System.Buffers;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading.Channels;
using Microsoft.Win32.SafeHandles;

namespace Atlas.Scan;

// Adapted from DriveVisualizer's directory work queue. See THIRD-PARTY-NOTICES.txt.
public sealed class SpaceScanner
{
    private readonly record struct DirectoryJob(SpaceNode Node, string ParentPath, int Depth);
    private const int LargestCount = 100;
    private long files, directories, errors, skippedLinks, bytes;
    private string? firstError;
    private readonly AdaptiveSample? injectedSample;

    public SpaceScanner() { }
    internal SpaceScanner(AdaptiveSample tuning) => injectedSample = tuning;

    public long FileCount => Interlocked.Read(ref files);
    public long DirectoryCount => Interlocked.Read(ref directories);
    public long ErrorCount => Interlocked.Read(ref errors);
    public long SkippedLinks => Interlocked.Read(ref skippedLinks);
    public long Bytes => Interlocked.Read(ref bytes);
    public string? FirstError => Volatile.Read(ref firstError);

    private sealed class WorkerState
    {
        internal readonly DirectoryScan Reader;
        internal byte[]? Buffer;
        internal readonly RelativeDirectory ParentHandle;
        internal readonly List<List<SpaceNode>> Levels = [];
        internal readonly PriorityQueue<SpaceNode, SpaceNode> Largest =
            new(Comparer<SpaceNode>.Create((a, b) => SpaceNode.ByRank(b, a)));

        internal WorkerState(SpaceScanner scanner, SafeFileHandle root, bool localNtfs)
        {
            Reader = new DirectoryScan(scanner);
            ParentHandle = new(root, localNtfs);
        }

        internal void RecordDirectory(DirectoryJob job)
        {
            if (job.Node.ChildCount == 0) return;
            while (Levels.Count <= job.Depth) Levels.Add([]);
            Levels[job.Depth].Add(job.Node);
        }
    }

    public Task<SpaceResult> ScanAsync(string path, CancellationToken token) =>
        Task.Run(() => ScanRoot(path, token), token);

    private async Task<SpaceResult> ScanRoot(string path, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        var clock = Stopwatch.StartNew();
        string rootPath = Path.GetFullPath(path);
        var attributes = File.GetAttributes(rootPath);
        if (!attributes.HasFlag(FileAttributes.Directory))
            throw new IOException("请选择文件夹或驱动器。");
        var root = new SpaceNode(rootPath, null, true);
        if (attributes.HasFlag(FileAttributes.ReparsePoint))
        {
            root.IsSkipped = true;
            Interlocked.Increment(ref skippedLinks);
            return new(root, [], clock.Elapsed);
        }

        using var anchor = DirectoryReader.OpenDirectory(Extended(rootPath));
        int rootError = anchor.IsInvalid ? Marshal.GetLastPInvokeError() : DirectoryReader.CheckDirectory(anchor);
        if (rootError != 0)
        {
            if (rootError == 681)
            {
                root.IsSkipped = true;
                Interlocked.Increment(ref skippedLinks);
            }
            else RecordError(root, rootError);
            return new(root, [], clock.Elapsed);
        }

        // A flat directory needs only one enumeration and its first-page sort. Start any
        // other workers on the first discovered subfolder, even while this level is read.
        DirectoryQueue? subdirectories = null;
        bool localNtfs = DirectoryReader.IsLocalNtfs(anchor);
        var rootState = new WorkerState(this, anchor, localNtfs);
        byte[] buffer = ArrayPool<byte>.Shared.Rent(DirectoryReader.BufferSize);
        try
        {
            rootState.Reader.Read(root, string.Empty, 0, buffer, null, child =>
            {
                if (subdirectories == null)
                {
                    var policy = ScanConcurrency.ForPath(rootPath);
                    int workers = policy.Count;
                    var tuning = injectedSample;
                    if (tuning != null) workers = 8;
                    else if (localNtfs && workers == 8 && policy.Volume is char letter)
                        tuning = new(letter);
                    subdirectories = new(this, anchor, localNtfs, workers, token, tuning);
                }
                subdirectories.AddRootChild(child);
            }, token, rootState.ParentHandle);
        }
        catch (Exception error) when (subdirectories != null)
        {
            await subdirectories.Abort(error).ConfigureAwait(false);
            throw;
        }
        finally
        {
            rootState.Reader.FlushProgress();
            ArrayPool<byte>.Shared.Return(buffer);
        }

        if (subdirectories == null)
        {
            var largest = RootCandidates(root);
            token.ThrowIfCancellationRequested();
            return new(root, largest, clock.Elapsed);
        }
        var states = await subdirectories.Finish(rootState).ConfigureAwait(false);
        return FinishTree(root, states, token, clock);
    }

    private static SpaceResult FinishTree(SpaceNode root, WorkerState[] states, CancellationToken token, Stopwatch clock)
    {
        // All direct-file totals are final. Visit only directories, deepest first, adding
        // each subtotal to its immediate parent once. No atomic updates along ancestor paths.
        int depth = states.Max(s => s.Levels.Count) - 1;
        for (; depth >= 0; depth--)
        {
            foreach (var state in states)
            {
                if (state.Levels.Count <= depth) continue;
                foreach (var node in state.Levels[depth])
                {
                    token.ThrowIfCancellationRequested();
                    if (node.Parent != null) node.Parent.LogicalBytes += node.Bytes;
                    // Keep expensive sorts, including the first screen, off the UI thread.
                    // Smaller folders are ordered on the first access to Children.
                    if (node.ChildCount > 4096) _ = node.Children;
                }
            }
        }
        // At most 100 entries per worker can qualify globally.
        var top = states.SelectMany(s => s.Largest.UnorderedItems.Select(e => e.Element)).Concat(RootCandidates(root))
            .Order(Comparer<SpaceNode>.Create(SpaceNode.ByRank)).Take(LargestCount).ToArray();
        token.ThrowIfCancellationRequested();
        return new(root, top, clock.Elapsed);
    }

    private static SpaceNode[] RootCandidates(SpaceNode root) =>
        root.Children.Where(n => !n.IsDirectory && !n.IsSkipped).Take(LargestCount).ToArray();

    private sealed class DirectoryQueue
    {
        private readonly record struct Siblings(SpaceNode[] Entries, int Start, int End, string Parent, int Depth);
        private const int BatchSize = 192, WideThreshold = 4096;
        private readonly Channel<Siblings> queue = Channel.CreateUnbounded<Siblings>();
        private readonly SpaceScanner scanner;
        private readonly CancellationToken token;
        private readonly AdaptiveSample? tuning;
        private readonly Task<WorkerState>[] workers;
        private readonly List<SpaceNode> rootBatch = [];
        private int rootPublished;
        private string? rootPath;
        private int pending = 1; // The root producer is included until it publishes its last batch.

        internal DirectoryQueue(SpaceScanner scanner, SafeFileHandle root, bool localNtfs, int workerCount,
            CancellationToken token, AdaptiveSample? tuning)
        {
            this.scanner = scanner;
            this.token = token;
            this.tuning = tuning;
            workers = new Task<WorkerState>[workerCount];
            for (int i = 1; i < workerCount; i++)
                workers[i] = Task.Run(() => DrainAsync(new WorkerState(scanner, root, localNtfs)), token);
        }

        internal void AddRootChild(DirectoryJob job)
        {
            rootPath = job.ParentPath;
            rootBatch.Add(job.Node);
            if (rootPublished < 128 || rootBatch.Count >= BatchSize) FlushRoot();
        }

        private void FlushRoot()
        {
            if (rootBatch.Count == 0) return;
            var entries = rootBatch.ToArray();
            rootBatch.Clear();
            rootPublished += entries.Length;
            Enqueue(new(entries, 0, entries.Length, rootPath!, 1));
        }

        private void Enqueue(Siblings batch)
        {
            Interlocked.Increment(ref pending);
            queue.Writer.TryWrite(batch);
        }

        private void CompleteBatch()
        {
            if (Interlocked.Decrement(ref pending) == 0) queue.Writer.TryComplete();
        }

        internal async Task<WorkerState[]> Finish(WorkerState rootState)
        {
            FlushRoot();
            CompleteBatch();
            workers[0] = DrainAsync(rootState);
            try { return await Task.WhenAll(workers).ConfigureAwait(false); }
            finally { tuning?.Dispose(); }
        }

        internal async Task Abort(Exception error)
        {
            queue.Writer.TryComplete(error);
            try { await Task.WhenAll(workers.Skip(1)).ConfigureAwait(false); }
            catch { /* The caller propagates the original root error. */ }
            finally { tuning?.Dispose(); }
        }

        private async Task<WorkerState> DrainAsync(WorkerState state)
        {
            try
            {
                while (await queue.Reader.WaitToReadAsync(token).ConfigureAwait(false))
                    if (DrainReady(state)) break;
                return state;
            }
            catch (Exception ex) { queue.Writer.TryComplete(ex); throw; }
            finally
            {
                state.ParentHandle.Dispose();
                state.Reader.FlushProgress();
                if (state.Buffer != null) ArrayPool<byte>.Shared.Return(state.Buffer);
            }
        }

        private bool DrainReady(WorkerState state)
        {
            while (queue.Reader.TryRead(out var batch))
            {
                state.Buffer ??= ArrayPool<byte>.Shared.Rent(DirectoryReader.BufferSize);
                int visited = 0, sparse = 0;
                bool observe = batch.End - batch.Start >= 32 && tuning?.Measuring == true;
                for (int i = batch.Start; i < batch.End; i++)
                {
                    var node = batch.Entries[i];
                    if (node.IsDirectory && !node.IsSkipped)
                    {
                        ProcessDirectory(state, new(node, batch.Parent, batch.Depth), batch.End - batch.Start == 1);
                        if (observe)
                        {
                            visited++;
                            if (!node.ReadError && (node.ChildCount == 0 ||
                                (node.ChildCount == 1 && !node.Children[0].IsDirectory && !node.Children[0].IsSkipped)))
                                sparse++;
                        }
                    }
                }
                if (observe) tuning!.Observe(visited, sparse, scanner, queue.Reader);
                CompleteBatch();
                if (tuning?.TryRetire() == true) return true;
            }
            return false;
        }

        private void ProcessDirectory(WorkerState state, DirectoryJob job, bool followSingle)
        {
            while (true)
            {
                token.ThrowIfCancellationRequested();
                var reader = state.Reader;
                reader.Read(job.Node, null, job.Depth, state.Buffer!, state.Largest, null, token,
                    state.ParentHandle, job.ParentPath);
                state.RecordDirectory(job);
                if (reader.Traversable == 0) return;
                string parent = reader.CurrentPath;
                int depth = job.Depth + 1;
                if (reader.Traversable == 1 && followSingle)
                {
                    job = new(reader.FirstDirectory!, parent, depth);
                    continue;
                }
                PublishChildren(reader, parent, depth);
                return;
            }
        }

        private void PublishChildren(DirectoryScan reader, string parent, int depth)
        {
            // A queue item is a slice of an existing, unsorted child array. Its worker opens
            // siblings in the filesystem's enumeration order without requeuing each leaf.
            int limit = scanner.DirectoryCount >= WideThreshold ? BatchSize :
                Math.Clamp(reader.Traversable / workers.Length, 1, BatchSize);
            var entries = reader.Entries;
            int first = -1, count = 0;
            for (int i = 0; i < entries.Length; i++)
            {
                if (!entries[i].IsDirectory || entries[i].IsSkipped) continue;
                if (first < 0) first = i;
                if (++count < limit) continue;
                Enqueue(new(entries, first, i + 1, parent, depth));
                first = -1;
                count = 0;
            }
            if (first >= 0) Enqueue(new(entries, first, entries.Length, parent, depth));
        }
    }

    private sealed class DirectoryScan
    {
        private readonly SpaceScanner scanner;
        private readonly Action<string, FileAttributes, long> visit;
        private readonly List<SpaceNode> children = [];
        private SpaceNode node = null!;
        private SpaceNode? first;
        private string? path, parentPath;
        private int depth;
        private PriorityQueue<SpaceNode, SpaceNode>? largest;
        private Action<DirectoryJob>? enqueue;
        internal SpaceNode[] Entries { get; private set; } = [];
        internal SpaceNode? FirstDirectory { get; private set; }
        internal int Traversable { get; private set; }
        internal string CurrentPath => path ??= Path.Join(parentPath, node.Name);
        private long directBytes, pendingBytes;
        private int pendingFiles, pendingDirectories, pendingLinks;

        internal DirectoryScan(SpaceScanner scanner)
        {
            this.scanner = scanner;
            visit = Visit;
        }

        internal void Read(SpaceNode directory, string? fullPath, int level, byte[] buffer,
            PriorityQueue<SpaceNode, SpaceNode>? ranking, Action<DirectoryJob>? addDirectory,
            CancellationToken token, RelativeDirectory relative, string? parent = null)
        {
            node = directory;
            path = fullPath;
            parentPath = parent;
            depth = level;
            largest = ranking;
            enqueue = addDirectory;
            first = null;
            FirstDirectory = null;
            Traversable = 0;
            directBytes = 0;
            int error = 0;
            using var childHandle = parent == null ? null : relative.OpenChild(parent, directory.Name, out error);
            if (error == 0) error = DirectoryReader.Read(childHandle ?? relative.Root, buffer, visit, token);
            if (error != 0) scanner.RecordError(directory, error);
            Entries = first == null ? [] : children.Count == 0 ? [first] : children.ToArray();
            if (Entries.Length > 0) directory.Children = Entries;
            directory.LogicalBytes = directBytes;
            children.Clear();
        }

        private void Visit(string name, FileAttributes attributes, long length)
        {
            bool isDirectory = (attributes & FileAttributes.Directory) != 0;
            var child = new SpaceNode(name, node, isDirectory);
            if (first == null) first = child;
            else
            {
                if (children.Count == 0) children.Add(first);
                children.Add(child);
            }
            if (isDirectory) pendingDirectories++;
            if ((attributes & FileAttributes.ReparsePoint) != 0)
            {
                child.IsSkipped = true;
                pendingLinks++;
            }
            else if (isDirectory)
            {
                FirstDirectory ??= child;
                Traversable++;
                enqueue?.Invoke(new(child, CurrentPath, depth + 1));
            }
            else
            {
                child.LogicalBytes = length;
                directBytes += length;
                pendingBytes += length;
                pendingFiles++;
                if (largest != null)
                {
                    if (largest.Count < LargestCount) largest.Enqueue(child, child);
                    else if (SpaceNode.ByRank(child, largest.Peek()) < 0) largest.EnqueueDequeue(child, child);
                }
            }
            if (pendingFiles + pendingDirectories + pendingLinks >= 256) FlushProgress();
        }

        internal void FlushProgress()
        {
            if (pendingFiles != 0)
            {
                Interlocked.Add(ref scanner.files, pendingFiles);
                Interlocked.Add(ref scanner.bytes, pendingBytes);
                pendingFiles = 0;
                pendingBytes = 0;
            }
            if (pendingDirectories != 0)
            {
                Interlocked.Add(ref scanner.directories, pendingDirectories);
                pendingDirectories = 0;
            }
            if (pendingLinks != 0)
            {
                Interlocked.Add(ref scanner.skippedLinks, pendingLinks);
                pendingLinks = 0;
            }
        }
    }

    private void RecordError(SpaceNode node, int error)
    {
        node.ReadError = true;
        Interlocked.Increment(ref errors);
        if (FirstError == null)
            Interlocked.CompareExchange(ref firstError, $"{node.FullPath} · {new Win32Exception(error).Message}", null);
    }

    private static string Extended(string path) =>
        path.StartsWith(@"\\?\", StringComparison.Ordinal) ? path :
        path.StartsWith(@"\\", StringComparison.Ordinal) ? @"\\?\UNC\" + path[2..] :
        @"\\?\" + path;
}
