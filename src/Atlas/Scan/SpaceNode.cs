using System.IO;

namespace Atlas.Scan;

public sealed record SpaceResult(SpaceNode Root, SpaceNode[] Largest, TimeSpan Elapsed);

public sealed class SpaceNode(string name, SpaceNode? parent, bool isDirectory)
{
    public string Name { get; } = name;
    public SpaceNode? Parent { get; } = parent;
    public bool IsDirectory { get; } = isDirectory;
    private SpaceNode[] children = [];
    private bool sorted;
    internal int ChildCount => children.Length;

    public SpaceNode[] Children
    {
        get
        {
            if (children.Length > 1 && !Volatile.Read(ref sorted))
            {
                // The finished scan never replaces this array. A concurrent drilldown or
                // exporter observes the same fully ordered snapshot from its first access.
                lock (children)
                {
                    if (!sorted)
                    {
                        Array.Sort(children, BySize);
                        Volatile.Write(ref sorted, true);
                    }
                }
            }
            return children;
        }
        internal set
        {
            children = value;
            sorted = false;
        }
    }
    internal long LogicalBytes;
    public long Bytes => LogicalBytes;
    public string DisplaySize => FormatSize(Bytes);
    public string Kind => ReadError ? "读取不完整" : IsSkipped ? "已跳过" : IsDirectory ? "文件夹" : "文件";
    public bool IsSkipped { get; internal set; }
    public bool ReadError { get; internal set; }

    public string FullPath
    {
        get
        {
            if (Parent == null) return Name;
            var parts = new Stack<string>();
            for (SpaceNode? node = this; node != null; node = node.Parent)
                parts.Push(node.Name);
            return Path.Combine(parts.ToArray());
        }
    }

    public static string FormatSize(long bytes)
    {
        int index = 0;
        double amount = bytes;
        while (amount >= 1024 && index < units.Length - 1)
        {
            amount /= 1024;
            index++;
        }
        return index == 0 ? $"{bytes:N0} B" : $"{amount:0.##} {units[index]}";
    }

    private static readonly string[] units = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];

    internal static int BySize(SpaceNode left, SpaceNode right)
    {
        int order = right.Bytes.CompareTo(left.Bytes);
        if (order != 0) return order;
        order = StringComparer.OrdinalIgnoreCase.Compare(left.Name, right.Name);
        return order != 0 ? order : string.CompareOrdinal(left.Name, right.Name);
    }

    // Break equal-size/name ties using ancestors without allocating absolute paths.
    internal static int ByRank(SpaceNode left, SpaceNode right)
    {
        int order = BySize(left, right);
        if (order != 0) return order;
        SpaceNode? a = left.Parent, b = right.Parent;
        while (a != b && a != null && b != null)
        {
            order = string.CompareOrdinal(a.Name, b.Name);
            if (order != 0) return order;
            a = a.Parent;
            b = b.Parent;
        }
        return a == null && b != null ? -1 : a != null && b == null ? 1 : 0;
    }
}
