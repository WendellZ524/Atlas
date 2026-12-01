using System.Collections;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using Atlas;
using Atlas.Scan;

if (args.Length < 2) throw new ArgumentException("Specify an operation and path.");
string path = Path.GetFullPath(args[1]);
using var process = Process.GetCurrentProcess();
var timer = Stopwatch.StartNew();
(long peak, double ms) End() {
    timer.Stop();
    process.Refresh();
    return (process.PeakWorkingSet64, timer.Elapsed.TotalMilliseconds);
}
void Emit(object value) => Console.WriteLine(JsonSerializer.Serialize(value));
switch (args[0]) {
    case "browse": {
        // Use the desktop's actual default comparison. Only data binding and rendering are excluded.
        var orderType = typeof(BrowserView).GetNestedType("ItemOrder", BindingFlags.NonPublic)!;
        var order = (IComparer)Activator.CreateInstance(orderType, BindingFlags.Instance | BindingFlags.Public |
            BindingFlags.NonPublic, null, ["Name", false], null)!;
        timer.Restart();
        var listing = BrowserFiles.Read(path, true, null, CancellationToken.None);
        listing.Items.Sort((a,b) => order.Compare(a,b));
        int files = 0, directories = 0;
        long bytes = 0;
        foreach (var row in listing.Items) {
            if (row.IsFolder) directories++;
            else { files++; bytes += row.Bytes; }
        }
        var (peak, ms) = End();
        Emit(new { ms, peak, files, directories, bytes, skipped = listing.Skipped });
        break;
    }
    case "scan": {
        var scanner = new SpaceScanner();
        timer.Restart();
        var result = await scanner.ScanAsync(path, CancellationToken.None);
        var rootRows = result.Root.Children;
        var (peak, ms) = End();
        string? digest = null, rankingDigest = null;
        if (args.Contains("--digest")) {
            var rows = new List<string>();
            var dirs = new Stack<(SpaceNode node, string rel)>();
            dirs.Push((result.Root,""));
            while (dirs.TryPop(out var pair)) foreach (var entry in pair.node.Children) {
                string rel = Path.Combine(pair.rel, entry.Name);
                rows.Add($"{rel}\0{entry.IsDirectory}\0{entry.Bytes}\0{entry.IsSkipped}\0{entry.ReadError}\n");
                if (entry.IsDirectory && !entry.IsSkipped) dirs.Push((entry,rel));
            }
            rows.Sort(StringComparer.Ordinal);
            using var h = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
            foreach (var row in rows) h.AppendData(Encoding.UTF8.GetBytes(row));
            digest = Convert.ToHexString(h.GetHashAndReset());
            foreach (var file in result.Largest) {
                string rel = Path.GetRelativePath(path, file.FullPath);
                h.AppendData(Encoding.UTF8.GetBytes($"{rel}\0{file.Bytes}\n"));
            }
            rankingDigest = Convert.ToHexString(h.GetHashAndReset());
        }
        Emit(new { ms, peak, files = scanner.FileCount, directories = scanner.DirectoryCount,
            bytes = result.Root.Bytes, errors = scanner.ErrorCount, skipped = scanner.SkippedLinks,
            topEntries = result.Largest.Length, rootEntries = rootRows.Length, digest, rankingDigest });
        break;
    }
    case "copy": {
        var result = await TransferEngine.RunAsync(new([path],Path.GetFullPath(args[2]),false,args.Contains("--verify")),
            _ => {}, CancellationToken.None);
        var (peak, ms) = End();
        if (result.Canceled || result.Errors != 0 || result.Skipped != 0) throw new IOException("Copy incomplete");
        Emit(new { ms, peak, files = result.Files, bytes = result.Bytes, errors = result.Errors, skipped = result.Skipped });
        break;
    }
    case "fixture-copy":
        if (Directory.Exists(path) || File.Exists(path)) throw new IOException("Fixture already exists");
        MediaCopyBenchmark.Fixture(path, "mixed");
        Directory.CreateDirectory(Path.Combine(path,"empty"));
        break;
    case "rank-oracle": {
        var dirs = new Stack<DirectoryInfo>();
        var files = new List<(string rel, string[] parts, long length)>();
        dirs.Push(new DirectoryInfo(path));
        var options = new EnumerationOptions { IgnoreInaccessible = false, AttributesToSkip = 0 };
        while (dirs.TryPop(out var directory)) foreach (var entry in directory.EnumerateFileSystemInfos("*", options)) {
            if ((entry.Attributes & FileAttributes.ReparsePoint) != 0) continue;
            if (entry is DirectoryInfo dir) { dirs.Push(dir); continue; }
            string rel = Path.GetRelativePath(path, entry.FullName);
            files.Add((rel, [path, ..rel.Split(Path.DirectorySeparatorChar)], ((FileInfo)entry).Length));
        }
        files.Sort((a,b) => {
            int c = b.length.CompareTo(a.length);
            if (c == 0) c = StringComparer.OrdinalIgnoreCase.Compare(a.parts[^1], b.parts[^1]);
            for (int k = 1; c == 0 && k <= Math.Min(a.parts.Length, b.parts.Length); k++) {
                c = StringComparer.Ordinal.Compare(a.parts[^k], b.parts[^k]);
            }
            return c != 0 ? c : a.parts.Length.CompareTo(b.parts.Length);
        });
        using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        foreach (var row in files.Take(100)) hash.AppendData(Encoding.UTF8.GetBytes($"{row.rel}\0{row.length}\n"));
        Emit(new {rankingDigest=Convert.ToHexString(hash.GetHashAndReset()), topEntries=Math.Min(files.Count,100)});
        break;
    }
    case "manifest": {
        var rows = MediaCopyBenchmark.Manifest(path);
        var text = string.Join('\n', rows);
        Emit(new {digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(text))), entries=rows.Length});
        break;
    }
    default: throw new ArgumentException("Unknown operation");
}
