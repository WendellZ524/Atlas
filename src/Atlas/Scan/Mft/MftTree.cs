using System.Diagnostics;
using System.IO;

namespace Atlas.Scan;

internal static class MftTree
{
    private const ulong SlotMask = (1UL << 48) - 1;
    private const ulong RootSlot = 5;
    private const int TopCount = 100;
    private const int ProgressInterval = 16_384;

    internal static MftSnapshot Scan(char drive, CancellationToken token, IProgress<MftReadProgress>? progress = null)
    {
        var builder = new Builder(drive, token, progress);
        MftReader.Read(drive, builder.Add, token);
        return builder.Finish();
    }

    internal static MftSnapshot Build(char drive, IEnumerable<MftRecord> records, CancellationToken token,
        IProgress<MftReadProgress>? progress = null)
    {
        var builder = new Builder(drive, token, progress);
        foreach (var record in records) builder.Add(record);
        return builder.Finish();
    }

    // A link belongs to one parent. Several links can share a file record and its length.
    private readonly record struct Link(ulong Reference, string Name, bool Directory, bool Reparse, long Length);

    private sealed class Builder
    {
        private readonly SpaceNode root;
        private readonly CancellationToken token;
        private readonly IProgress<MftReadProgress>? progress;
        private readonly Stopwatch timer = Stopwatch.StartNew();
        private Dictionary<ulong, MftRecord> records = [];
        private readonly Dictionary<ulong, List<Link>> children = [];
        private readonly HashSet<ulong> suppressed = [];
        private long files, directories, skipped, omitted;

        internal Builder(char drive, CancellationToken token, IProgress<MftReadProgress>? progress)
        {
            if (!char.IsAsciiLetter(drive)) throw new ArgumentException("无效的卷盘符。", nameof(drive));
            root = new SpaceNode(char.ToUpperInvariant(drive) + @":\", null, true);
            this.token = token;
            this.progress = progress;
            token.ThrowIfCancellationRequested();
        }

        internal void Add(MftRecord record)
        {
            token.ThrowIfCancellationRequested();
            if (record.Names == null || record.DataLength < 0)
                throw new InvalidDataException("MFT 记录的属性或逻辑长度无效。");
            if (!records.TryAdd(record.Reference & SlotMask, record))
                throw new InvalidDataException("MFT 同一记录槽位出现多次。");
            if (progress != null && records.Count % ProgressInterval == 0)
                progress.Report(new(records.Count, false));
        }

        internal MftSnapshot Finish()
        {
            token.ThrowIfCancellationRequested();
            if (!records.TryGetValue(RootSlot, out var rootRecord) || rootRecord.BaseReference != 0 ||
                !rootRecord.IsDirectory || rootRecord.IsReparse)
                throw new InvalidDataException("未找到有效的 NTFS 根目录记录。");
            progress?.Report(new(records.Count, true));
            BuildLinks();
            // Links now own every string that the visible tree may need. Release raw records
            // and their attributes before allocating the per-path SpaceNodes.
            records = [];
            var largest = Materialize(rootRecord.Reference);
            DiscardSuppressedBranches();
            foreach (var unreachable in children.Values)
            {
                token.ThrowIfCancellationRequested();
                omitted += unreachable.Count;
            }
            root.ReadError = omitted != 0;
            _ = root.Children;
            token.ThrowIfCancellationRequested();
            return new(new(root, largest, timer.Elapsed), files, directories, skipped, omitted);
        }

        private void BuildLinks()
        {
            var extensions = new Dictionary<ulong, List<MftRecord>>();
            foreach (var record in records.Values)
            {
                token.ThrowIfCancellationRequested();
                if (record.BaseReference == 0) continue;
                ulong baseSlot = record.BaseReference & SlotMask;
                if (baseSlot < 16) continue;
                if (!records.TryGetValue(baseSlot, out var owner) || owner.Reference != record.BaseReference ||
                    owner.BaseReference != 0)
                {
                    omitted++;
                    continue;
                }
                if (!extensions.TryGetValue(owner.Reference, out var parts))
                    extensions.Add(owner.Reference, parts = []);
                parts.Add(record);
            }
            foreach (var record in records.Values)
            {
                token.ThrowIfCancellationRequested();
                if (record.BaseReference != 0) continue;
                var slot = record.Reference & SlotMask;
                if (slot < 16)
                {
                    if (slot != RootSlot) suppressed.Add(record.Reference);
                    continue;
                }
                extensions.TryGetValue(record.Reference, out var parts);
                long? length = record.DataLength;
                bool reparse = record.IsReparse;
                if (parts != null)
                {
                    foreach (var part in parts)
                    {
                        token.ThrowIfCancellationRequested();
                        reparse |= part.IsReparse;
                        if (part.DataLength is not long extra) continue;
                        if (length.HasValue && length.Value != extra)
                            throw new InvalidDataException("MFT 基记录和扩展记录的主数据流长度冲突。");
                        length = extra;
                    }
                }
                if (record.IsDirectory && reparse) suppressed.Add(record.Reference);
                var link = new Link(record.Reference, "", record.IsDirectory, reparse, length ?? 0);
                // The common one-name record needs no per-record hash table.
                var names = record.Names.Count > 1 || parts != null ? new HashSet<(ulong, string)>() : null;
                IndexNames(record.Names, link, names);
                if (parts != null)
                    foreach (var part in parts) IndexNames(part.Names, link, names);
                if (record.Names.Count == 0 && (parts == null || parts.All(part => part.Names.Count == 0))) omitted++;
            }
        }

        private void IndexNames(IReadOnlyList<MftName> names, Link link, HashSet<(ulong, string)>? unique)
        {
            foreach (var name in names)
            {
                token.ThrowIfCancellationRequested();
                if (name.Namespace == 2) continue; // DOS-only alias; namespace 3 is a real name.
                if (name.Namespace > 3 || string.IsNullOrEmpty(name.Name) || name.Name is "." or ".." ||
                    name.Name.Length > 255 || name.Name.AsSpan().ContainsAny("\0/\\:"))
                {
                    omitted++;
                    continue;
                }
                if (unique != null && !unique.Add((name.Parent, name.Name))) continue;
                ulong parentSlot = name.Parent & SlotMask;
                if (parentSlot < 16 && parentSlot != RootSlot)
                    suppressed.Add(name.Parent);
                else if (!records.TryGetValue(parentSlot, out var parent) || parent.Reference != name.Parent ||
                         parent.BaseReference != 0 || !parent.IsDirectory)
                {
                    // Checking the full reference prevents attaching an old name to a reused slot.
                    omitted++;
                    continue;
                }
                if (!children.TryGetValue(name.Parent, out var entries))
                    children.Add(name.Parent, entries = []);
                entries.Add(link with { Name = name.Name });
            }
        }

        private SpaceNode[] Materialize(ulong rootReference)
        {
            var top = new PriorityQueue<SpaceNode, SpaceNode>(Comparer<SpaceNode>.Create((a, b) => SpaceNode.ByRank(b, a)));
            var pending = new Queue<(ulong Reference, SpaceNode Node)>();
            var seenDirectories = new HashSet<ulong> { rootReference };
            var levels = new List<SpaceNode>();
            var seenNames = new HashSet<string>(StringComparer.Ordinal);
            var ambiguous = new HashSet<string>(StringComparer.Ordinal);
            pending.Enqueue((rootReference, root));
            while (pending.TryDequeue(out var current))
            {
                token.ThrowIfCancellationRequested();
                levels.Add(current.Node);
                if (!children.Remove(current.Reference, out var links)) continue;
                seenNames.Clear();
                ambiguous.Clear();
                foreach (var link in links)
                {
                    token.ThrowIfCancellationRequested();
                    if (!seenNames.Add(link.Name)) ambiguous.Add(link.Name);
                }
                var visible = new List<SpaceNode>(links.Count);
                foreach (var link in links)
                {
                    token.ThrowIfCancellationRequested();
                    if (ambiguous.Contains(link.Name) || (link.Directory && !seenDirectories.Add(link.Reference)))
                    {
                        // NTFS does not support hard-linked directories. Keep each directory identity
                        // at most once and omit both sides of an ambiguous exact destination name.
                        omitted++;
                        current.Node.ReadError = true;
                        continue;
                    }
                    var node = new SpaceNode(link.Name, current.Node, link.Directory) { IsSkipped = link.Reparse };
                    visible.Add(node);
                    if (link.Directory) directories++;
                    if (link.Reparse) { skipped++; continue; }
                    if (link.Directory)
                    {
                        pending.Enqueue((link.Reference, node));
                        continue;
                    }
                    files++;
                    node.LogicalBytes = link.Length;
                    AddBytes(current.Node, link.Length);
                    if (top.Count < TopCount) top.Enqueue(node, node);
                    else if (SpaceNode.ByRank(node, top.Peek()) < 0) top.EnqueueDequeue(node, node);
                }
                current.Node.Children = visible.ToArray();
            }
            for (int i = levels.Count - 1; i >= 0; i--)
            {
                token.ThrowIfCancellationRequested();
                var directory = levels[i];
                if (directory.Parent != null) AddBytes(directory.Parent, directory.Bytes);
                if (directory.ChildCount > 4096) _ = directory.Children;
            }
            var result = top.UnorderedItems.Select(item => item.Element).ToArray();
            Array.Sort(result, SpaceNode.ByRank);
            return result;
        }

        private void DiscardSuppressedBranches()
        {
            // Anything still indexed below a reserved record or reparse directory is intentionally
            // outside the result. Remaining unvisited links are orphans or cycles and count as omissions.
            var pending = new Stack<ulong>(suppressed);
            while (pending.TryPop(out var reference))
            {
                token.ThrowIfCancellationRequested();
                if (!children.Remove(reference, out var links)) continue;
                foreach (var link in links)
                    if (link.Directory) pending.Push(link.Reference);
            }
        }
    }

    private static void AddBytes(SpaceNode node, long value)
    {
        if (value > long.MaxValue - node.LogicalBytes) throw new InvalidDataException("MFT 逻辑大小超出可表示范围。");
        node.LogicalBytes += value;
    }
}
