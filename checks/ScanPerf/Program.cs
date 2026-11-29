using System.Diagnostics;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using Atlas.Scan;

if (args.Length != 2) throw new ArgumentException("Specify scan, volume, oracle or fixture followed by a directory.");
string root = Path.GetFullPath(args[1]);
switch (args[0])
{
    case "fixture":
        MakeFixture(root);
        return;
    case "oracle":
        WriteJson(Summarize(ReferenceEntries(new DirectoryInfo(root), "")));
        return;
    case "scan":
    case "volume":
        break;
    default:
        throw new ArgumentException("Unknown mode.");
}

using var process = Process.GetCurrentProcess();
var scanner = new SpaceScanner();
long initialAllocated = GC.GetTotalAllocatedBytes(true);
long start = Stopwatch.GetTimestamp();
var result = await scanner.ScanAsync(root, CancellationToken.None);
var firstPage = result.Root.Children;
var largest = result.Largest;
int rootEntries = firstPage.Length, topEntries = largest.Length;
double scanMs = Stopwatch.GetElapsedTime(start).TotalMilliseconds;
long allocated = GC.GetTotalAllocatedBytes(true) - initialAllocated;
process.Refresh();
long peak = process.PeakWorkingSet64;
long privateBytes = process.PrivateMemorySize64;
WriteJson(new { ready = true, scanMs, allocated, peak, privateBytes, rootEntries, topEntries });

// Access the first, size-sorted subdirectory just as a user drilling down would.
var next = firstPage.FirstOrDefault(n => n.IsDirectory && !n.IsSkipped);
long drillAllocStart = GC.GetAllocatedBytesForCurrentThread();
long drillStart = Stopwatch.GetTimestamp();
var drillRows = next?.Children;
double firstDrillMs = Stopwatch.GetElapsedTime(drillStart).TotalMilliseconds;
long drillAllocated = GC.GetAllocatedBytesForCurrentThread() - drillAllocStart;
if (args[0] == "volume")
{
    // On a live volume avoid an additional full-tree materialization for verification.
    // Publish only aggregate metadata. Per-file names and the first error are private.
    var sizes = largest.Select(n => n.Bytes).ToArray();
    if (result.Root.Bytes != scanner.Bytes || !sizes.SequenceEqual(sizes.OrderByDescending(n => n)))
        throw new Exception("Root total or largest-file ordering mismatch.");
    WriteJson(new { firstDrillMs, drillAllocated, firstDrillEntries = drillRows?.Length ?? 0,
        files = scanner.FileCount, directories = scanner.DirectoryCount, bytes = scanner.Bytes,
        skipped = scanner.SkippedLinks, errors = scanner.ErrorCount, topEntries });
    return;
}

var rows = new List<Row>();
var directories = new Stack<(SpaceNode Node, string Relative)>();
directories.Push((result.Root, ""));
while (directories.TryPop(out var item))
{
    var children = item.Node.Children;
    for (int i = 0; i < children.Length; i++)
    {
        var child = children[i];
        if (i > 0 && children[i - 1].Bytes < child.Bytes) throw new Exception("Directory order mismatch.");
        string rel = Path.Combine(item.Relative, child.Name);
        rows.Add(new(rel, child.IsDirectory, child.Bytes, child.IsSkipped, child.ReadError));
        if (child.IsDirectory && !child.IsSkipped) directories.Push((child, rel));
    }
}
var summary = Summarize(rows);
var expectedTop = rows.Where(r => !r.Directory && !r.Skipped).OrderByDescending(r => r.Bytes).Take(100).Select(r => r.Bytes);
if (!expectedTop.SequenceEqual(largest.Select(x => x.Bytes))) throw new Exception("Top 100 sizes mismatch.");
if (summary.Bytes != result.Root.Bytes || summary.Bytes != scanner.Bytes || scanner.FileCount != summary.Files ||
    scanner.DirectoryCount != summary.Directories || scanner.SkippedLinks != summary.Skipped || scanner.ErrorCount != summary.Errors)
    throw new Exception("Scanner counters differ from returned tree.");
WriteJson(new { firstDrillMs, drillAllocated,
    firstDrillEntries = drillRows?.Length ?? 0, summary });

static void WriteJson(object value) => Console.WriteLine(JsonSerializer.Serialize(value));

static Summary Summarize(List<Row> rows)
{
    rows.Sort((a,b) => StringComparer.Ordinal.Compare(a.Path,b.Path));
    using var sha = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
    foreach (var row in rows)
    {
        string value = $"{row.Path}\0{row.Directory}\0{row.Bytes}\0{row.Skipped}\0{row.Error}\n";
        sha.AppendData(Encoding.UTF8.GetBytes(value));
    }
    return new(rows.Count(x => !x.Directory && !x.Skipped), rows.Count(x => x.Directory),
        rows.Where(x => !x.Directory && !x.Skipped).Sum(x => x.Bytes), rows.Count(x => x.Skipped),
        rows.Count(x => x.Error), Convert.ToHexString(sha.GetHashAndReset()));
}

static List<Row> ReferenceEntries(DirectoryInfo root, string relative)
{
    // The benchmark targets are readable, stable trees. Fail loudly if the independent
    // metadata traversal encounters an error rather than blessing a partial oracle.
    var result = new List<Row>();
    long Visit(DirectoryInfo directory, string rel)
    {
        long bytes = 0;
        foreach (var child in directory.EnumerateFileSystemInfos("*", new EnumerationOptions
                 { AttributesToSkip = 0, IgnoreInaccessible = false }))
        {
            string name = Path.Combine(rel, child.Name);
            bool isDir = child is DirectoryInfo;
            bool skipped = (child.Attributes & FileAttributes.ReparsePoint) != 0;
            long size = skipped ? 0 : child is DirectoryInfo sub ? Visit(sub, name) : ((FileInfo)child).Length;
            result.Add(new(name, isDir, size, skipped, false));
            bytes += size;
        }
        return bytes;
    }
    Visit(root, relative);
    return result;
}

static void MakeFixture(string root)
{
    if (Directory.Exists(root) || File.Exists(root) || !Path.GetFileName(root).StartsWith("AtlasScanFixture-",StringComparison.Ordinal))
        throw new ArgumentException("Use a fresh AtlasScanFixture-* destination.");
    Directory.CreateDirectory(root);
    int index = 0;
    void Files(string dir, int count)
    {
        Directory.CreateDirectory(dir);
        for (int i = 0; i < count; i++)
        {
            using var file = new FileStream(Path.Combine(dir, $"条目-{i:D5}.bin"), FileMode.CreateNew);
            file.SetLength(1 + index++ % 4091);
        }
    }
    Files(Path.Combine(root, "wide"), 8192);
    for (int group = 0; group < 64; group++)
        for (int package = 0; package < 28; package++)
            Files(Path.Combine(root, $"module-{group:D2}", $"src-{package:D2}"), 20);
    string path = Path.Combine(root, "deep");
    for (int depth = 1; depth <= 32; depth++)
    {
        path = Path.Combine(path, "层");
        Files(path, 16);
    }
    Directory.CreateDirectory(Path.Combine(root, "empty"));
    WriteJson(new { createdFiles = index });
}

internal sealed record Row(string Path, bool Directory, long Bytes, bool Skipped, bool Error);
internal sealed record Summary(long Files, long Directories, long Bytes, long Skipped, long Errors, string Digest);
