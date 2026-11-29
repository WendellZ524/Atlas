using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Threading;
using Atlas;
using Atlas.Scan;

internal static class Program
{
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool CreateHardLinkW(string link, string target, IntPtr reserved);

    private static void Check(bool ok, string message)
    {
        if (!ok) throw new Exception(message);
    }

    [STAThread]
    private static int Main()
    {
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        int result = 0;
        app.Dispatcher.InvokeAsync(async () =>
        {
            try { await Run(); }
            catch (Exception ex) { Console.Error.WriteLine(ex); result = 1; }
            finally { app.Shutdown(); }
        });
        app.Run();
        return result;
    }

    private static async Task Run()
    {
        Check(MftVolume.EligibleDrive(@"\\server\share\") == null && MftVolume.EligibleDrive(@"C:\Windows") == null
            && MftVolume.EligibleDrive("C:") == null, "only an explicit local drive root qualifies for MFT");
        int normalLimit = Math.Clamp(Environment.ProcessorCount, 2, 4);
        Check(ScanConcurrency.WorkerCount(1) == 1, "seek penalty uses one worker");
        Check(ScanConcurrency.WorkerCount(0) == Math.Clamp(Environment.ProcessorCount, 2, 8),
            "no seek penalty uses up to eight workers");
        Check(ScanConcurrency.WorkerCount(null) == normalLimit && ScanConcurrency.WorkerCount(2) == normalLimit,
            "unreported and unexpected seek penalty keep conservative concurrency");
        string checkRoot = Path.GetFullPath(AppContext.BaseDirectory);
        string root = Path.Combine(checkRoot, "scan-check-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(root);
        string junction = Path.Combine(root, "loop");
        try
        {
            var empty = new SpaceScanner();
            var initial = await empty.ScanAsync(root, default);
            Check(empty.FileCount == 0 && initial.Root.Bytes == 0, "empty directory");

            string large = Path.Combine(root, "图集.bin");
            File.WriteAllBytes(large, new byte[12345]);
            Check(CreateHardLinkW(Path.Combine(root, "hard.bin"), large, IntPtr.Zero), "create hard link");
            long expected = 24690;
            const int sample = 1536;
            for (int i = 0; i < sample; i++)
            {
                string folder = Path.Combine(root, $"folder-{i % 48:00}");
                Directory.CreateDirectory(folder);
                File.WriteAllBytes(Path.Combine(folder, $"data-{i}.bin"), new byte[i % 128 + 1]);
                expected += i % 128 + 1;
            }
            var baseline = Stopwatch.StartNew();
            long baselineBytes = Directory.EnumerateFiles(root, "*", SearchOption.AllDirectories)
                .Sum(path => new FileInfo(path).Length);
            baseline.Stop();
            Check(baselineBytes == expected, "independent enumeration");

            await CreateFixtureJunction(junction, root);

            var scanner = new SpaceScanner();
            var found = await scanner.ScanAsync(root, default);
            Check(found.Root.Bytes == expected && scanner.FileCount == sample + 2, "logical size incl. hard link");
            Check(scanner.DirectoryCount == 49 && scanner.SkippedLinks == 1 && scanner.ErrorCount == 0, "junction skipped");
            Check(found.Root.Children[0].Bytes == 12345 && found.Largest.Length == 100, "ranking");
            Check(found.Largest[0].Bytes == 12345 && found.Largest[1].Bytes == 12345, "top files");
            var expectedTop = Enumerable.Range(0, sample)
                .Select(i => (Name: $"data-{i}.bin", Bytes: (long)(i % 128 + 1)))
                .Append(("图集.bin", 12345L)).Append(("hard.bin", 12345L))
                .OrderByDescending(item => item.Item2).ThenBy(item => item.Item1, StringComparer.OrdinalIgnoreCase)
                .Take(100).Select(item => item.Item1);
            Check(found.Largest.Select(node => node.Name).SequenceEqual(expectedTop), "global top 100 with tied sizes");
            var subdir = found.Root.Children.First(node => node.Name.StartsWith("folder-"));
            var readers = await Task.WhenAll(Enumerable.Range(0, 8)
                .Select(_ => Task.Run(() => subdir.Children)));
            Check(readers.All(items => ReferenceEquals(items, readers[0])) &&
                readers[0].SequenceEqual(readers[0].OrderByDescending(node => node.Bytes)
                    .ThenBy(node => node.Name, StringComparer.OrdinalIgnoreCase)), "concurrent first drilldown");
            var tiles = TreemapLayout.Compute(found.Root, 600, 400);
            double area = tiles.Sum(tile => tile.Rect.Width * tile.Rect.Height);
            Check(Math.Abs(area - 240000) < 4 && tiles.Count <= 48, "treemap area conservation");
            Check(tiles.Any(tile => tile.IsAggregate), "small cells grouped");
            var linkScanner = new SpaceScanner();
            Check((await linkScanner.ScanAsync(junction, default)).Root.IsSkipped && linkScanner.FileCount == 0, "junction root");
            bool canceled = false;
            try { await new SpaceScanner().ScanAsync(root, new CancellationToken(true)); }
            catch (OperationCanceledException) { canceled = true; }
            Check(canceled, "cancelled");
            bool missing = false;
            try { await new SpaceScanner().ScanAsync(Path.Combine(root, "missing"), default); }
            catch (FileNotFoundException) { missing = true; }
            catch (DirectoryNotFoundException) { missing = true; }
            Check(missing, "missing path");
            Console.WriteLine($"Fixture: {sample + 2} files, 48 ordinary subdirectories, {expected} bytes. Baseline enumerate + sum {baseline.Elapsed.TotalMilliseconds:F1} ms; Atlas scan + sort + top 100 (incl. one extra junction) {found.Elapsed.TotalMilliseconds:F1} ms.");

            var restricted = Directory.CreateDirectory(Path.Combine(root, "restricted"));
            File.WriteAllText(Path.Combine(restricted.FullName, "private.txt"), "sample");
            var limited = restricted.GetAccessControl();
            var denyList = new FileSystemAccessRule(WindowsIdentity.GetCurrent().User!,
                FileSystemRights.ListDirectory, AccessControlType.Deny);
            limited.AddAccessRule(denyList);
            try
            {
                restricted.SetAccessControl(limited);
                var retained = new SpaceScanner();
                var partial = await retained.ScanAsync(root, default);
                Check(partial.Root.Bytes == expected && retained.ErrorCount == 1, "denied subtree retained partial results");
                Check(partial.Root.Children.Single(child => child.Name == "restricted").ReadError, "unreadable row");
            }
            finally
            {
                limited.RemoveAccessRuleSpecific(denyList);
                restricted.SetAccessControl(limited);
            }

            var ui = new ScanView();
            int mftCalls = 0;
            var mftUi = new ScanView(_ => 'D', (_, _, _) =>
            {
                if (++mftCalls == 2) throw new System.ComponentModel.Win32Exception(1223);
                return Task.FromResult(new MftSnapshot(found, scanner.FileCount, scanner.DirectoryCount, 1, 0));
            });
            await mftUi.ScanAsync(root);
            var mftStatus = (TextBlock)mftUi.FindName("State");
            Check(mftStatus.Text.Contains("主文件表（MFT）") &&
                ((DataGrid)mftUi.FindName("Rows")).Items.Count == found.Root.Children.Length, "MFT view binds scan result");
            await mftUi.ScanAsync(root);
            Check(mftStatus.Text.Contains("目录扫描") && mftStatus.Text.Contains("未获管理员授权"), "declined UAC falls back visibly");
            ((ComboBox)mftUi.FindName("ScanMethod")).SelectedIndex = 1;
            await mftUi.ScanAsync(root);
            Check(mftCalls == 2 && !mftStatus.Text.Contains("授权"), "explicit directory mode stays unprivileged");
            var window = new Window { Content = ui, Width = 900, Height = 520, ShowInTaskbar = false, ShowActivated = false, Opacity = 0 };
            window.Show();
            await ui.ScanAsync(root);
            var map = (Canvas)ui.FindName("Map");
            var grid = (DataGrid)ui.FindName("Rows");
            Check(map.Children.Count > 0 && grid.Items.Count == 52, "scan view results");
            var dirTile = map.Children.OfType<Button>().First(b => b.Tag is Tile t && !t.IsAggregate && t.Node.IsDirectory);
            dirTile.RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
            Check(grid.Items.Count == 32, "map drilldown");
            ((Button)ui.FindName("UpButton")).RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
            Check(grid.Items.Count == 52, "map up");
            ((RadioButton)ui.FindName("TopMode")).IsChecked = true;
            Check(grid.Items.Count == 100, "UI largest files");
            string? selected = null;
            ui.RevealRequested += path => selected = path;
            grid.SelectedIndex = 0;
            ((Button)ui.FindName("RevealButton")).RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
            Check(selected != null && File.Exists(selected) && new FileInfo(selected).Length == 12345, "UI reveal payload");
            var inflight = ui.ScanAsync(root);
            ui.Cancel();
            await inflight;
            Check(((TextBlock)ui.FindName("State")).Text.Contains("已取消"), "UI cancellation");
            window.Close();
            await CheckBatchesAndTotals();
            CheckAdaptiveDecision();
            await CheckBucketTree(Path.Combine(root, "分桶目录"));
            await CheckWideQueue(Path.Combine(root, "宽分支"));
            await CheckStaleDirectory(Path.Combine(root, "anchor-check"));
            Console.WriteLine("Scan checks passed, including WPF drilldown, reveal and cancellation.");

            async Task CheckBatchesAndTotals()
            {
                string branch = Path.Combine(root, "逐层汇总");
                string leaf = branch;
                const int depth = 18, wide = 384;
                for (int j = 0; j < depth; j++)
                {
                    Directory.CreateDirectory(leaf);
                    File.WriteAllBytes(Path.Combine(leaf, "depth.bin"), new byte[j + 1]);
                    leaf = Path.Combine(leaf, $"级{j}");
                }
                Directory.CreateDirectory(leaf);
                string longName = new string('云', 100);
                for (int j = 0; j < wide; j++)
                    File.WriteAllBytes(Path.Combine(leaf, $"{longName}{j:D3}.bin"), new byte[(j % 7) + 1]);
                long leafBytes = Enumerable.Range(0, wide).Sum(j => j % 7 + 1);
                var deepScanner = new SpaceScanner();
                var deep = await deepScanner.ScanAsync(branch, default);
                long treeBytes = leafBytes + depth * (depth + 1) / 2;
                Check(deep.Root.Bytes == treeBytes && deepScanner.Bytes == treeBytes &&
                    deepScanner.FileCount == depth + wide && deepScanner.DirectoryCount == depth,
                    "multi-batch and long Unicode names");
                var cursor = deep.Root;
                for (int j = 0; j < depth; j++)
                {
                    Check(cursor.Bytes == treeBytes, "nested subtree total");
                    treeBytes -= j + 1;
                    cursor = cursor.Children.Single(x => x.IsDirectory);
                }
                Check(cursor.Children.Length == wide && cursor.Bytes == leafBytes && cursor.FullPath == leaf, "wide leaf total");
                using var stop = new CancellationTokenSource();
                int visited = 0;
                bool interrupted = false;
                try
                {
                    DirectoryReader.Read(@"\\?\" + leaf, new byte[DirectoryReader.BufferSize], (_, _, _) =>
                    {
                        if (++visited == 5) stop.Cancel();
                    }, stop.Token);
                }
                catch (OperationCanceledException) { interrupted = true; }
                Check(interrupted && visited == 5, "cancel midway through a buffered directory");
            }
        }
        finally
        {
            if (Path.GetDirectoryName(root) + Path.DirectorySeparatorChar != Path.TrimEndingDirectorySeparator(checkRoot) + Path.DirectorySeparatorChar ||
                !Path.GetFileName(root).StartsWith("scan-check-", StringComparison.Ordinal))
                throw new IOException("Unexpected test path: " + root);
            if (Directory.Exists(junction)) Directory.Delete(junction);
            Directory.Delete(root, true);
        }
    }

    private static void CheckAdaptiveDecision()
    {
        var first = new DiskReadCounter.Sample(512, 10, 100);
        var idle = new DiskReadCounter.Sample(512, 20, 200);
        bool Hot(DiskReadCounter.Sample? last, long leaves = 96, long visited = 96,
            int backlog = 8, long directories = 120, long files = 120) =>
            AdaptiveSample.IsHot(first, last, leaves, visited, backlog, directories, files);

        Check(Hot(idle with { Reads = 514 }) && !Hot(idle with { Reads = 515 }),
            "strict disk-read cutoff at one read per 32 sparse leaves");
        Check(Hot(idle, 90, 100) && !Hot(idle, 89, 100) && !Hot(idle, 0, 0) && !Hot(idle, 100, 99),
            "sparse sample covers at least 90 percent and cannot exceed the number visited");
        Check(!Hot(idle, backlog: 7) && !Hot(idle, directories: 119), "backlog and file density gate retirement");
        Check(!Hot(null) && !AdaptiveSample.IsHot(null, idle, 96, 96, 8, 120, 120) &&
            !Hot(idle with { Reads = 511 }) && !Hot(idle with { ProviderTime = first.ProviderTime }) &&
            !Hot(idle with { CollectionTime = first.CollectionTime - 1 }), "missing, stale or reset samples keep eight workers");
    }

    private static async Task CheckBucketTree(string path)
    {
        const int groups = 20, buckets = 256, populated = 14;
        const string fileName = "缓存.bin", leaderName = "largest.bin";
        Directory.CreateDirectory(path);
        File.WriteAllBytes(Path.Combine(path, leaderName), new byte[17]);
        string Group(int g) => $"组{g:D2}";
        string Bucket(int b) => $"桶{b:D3}";

        // Enough sibling batches stay queued to sample during a real scan. Equal-size,
        // identically named files from different workers cross the Top 100 boundary.
        for (int g = groups - 1; g >= 0; g--)
        {
            string groupPath = Path.Combine(path, Group(g));
            for (int b = buckets - 1; b >= 0; b--)
            {
                var leaf = Directory.CreateDirectory(Path.Combine(groupPath, Bucket(b)));
                if (b < populated) File.WriteAllBytes(Path.Combine(leaf.FullName, fileName), [42]);
            }
        }
        var expectedTop = Enumerable.Range(0, populated)
            .SelectMany(b => Enumerable.Range(0, groups).Select(g => Path.Combine(path, Group(g), Bucket(b), fileName)))
            .Prepend(Path.Combine(path, leaderName)).Take(100).ToArray();
        foreach (var (mode, delta, retired) in new (string, uint?, int)[]
                 { ("hot", 0, 4), ("cold", 10_000, 0), ("unavailable", null, 0) })
        {
            int calls = 0;
            DiskReadCounter.Sample? ReadCounter()
            {
                int call = Interlocked.Increment(ref calls);
                if (delta == null) return null;
                return new(100u + (call == 1 ? 0u : delta.Value), call, (ulong)call);
            }
            var tuning = new AdaptiveSample('C', minLeaves: 64, minWindowMs: 0, injectedRead: ReadCounter);
            var scanner = new SpaceScanner(tuning);
            var result = await scanner.ScanAsync(path, default).WaitAsync(TimeSpan.FromSeconds(20));
            Check(calls == (delta.HasValue ? 2 : 1) && tuning.Retired == retired,
                $"{mode} volume sampling, observed {calls} readings and {tuning.Retired} worker exits");
            int files = groups * populated + 1, directories = groups * (buckets + 1);
            long bytes = groups * populated + 17;
            Check(scanner.FileCount == files && scanner.DirectoryCount == directories &&
                scanner.Bytes == bytes && result.Root.Bytes == bytes && scanner.ErrorCount == 0 &&
                scanner.SkippedLinks == 0, "all bucket jobs accounted for, including empty leaves");
            Check(result.Largest.Select(item => item.FullPath).SequenceEqual(expectedTop),
                "global Top 100 ties resolved across workers by parent and grandparent");
            var rows = result.Root.Children.ToDictionary(node => node.Name);
            Check(rows.Count == groups + 1 && rows[leaderName].Bytes == 17, "mixed root files and subtrees");
            for (int g = 0; g < groups; g++)
            {
                var group = rows[Group(g)];
                var leaves = group.Children.ToDictionary(node => node.Name);
                Check(group.IsDirectory && group.Bytes == populated && leaves.Count == buckets, "branch subtotal");
                for (int b = 0; b < buckets; b++)
                {
                    var leaf = leaves[Bucket(b)];
                    int expected = b < populated ? 1 : 0;
                    Check(leaf.IsDirectory && !leaf.ReadError && !leaf.IsSkipped && leaf.Bytes == expected &&
                        leaf.Children.Length == expected, "empty and singleton leaves preserved");
                    if (expected == 1)
                    {
                        var only = leaf.Children[0];
                        Check(!only.IsDirectory && only.Bytes == 1 && ReferenceEquals(only.Parent, leaf) &&
                            only.FullPath == Path.Combine(path, Group(g), Bucket(b), fileName), "singleton file identity");
                    }
                }
            }
        }
        Console.WriteLine("PASS hot/cold/unavailable volume counters, 4/0/0 worker exits, complete bucket tree and cross-worker Top 100 ties");
    }

    private static async Task CheckWideQueue(string path)
    {
        // The root spans its eager prefix, a full batch and a tail. The final group
        // spans two more 192-directory slices, interleaved with ordinary file rows.
        const int groups = 329, normalLeaves = 11, wideLeaves = 391;
        int LeafCount(int g) => g == groups - 1 ? wideLeaves : normalLeaves;
        for (int g = 0; g < groups; g++)
            for (int b = 0; b < LeafCount(g); b++)
            {
                string folder = Path.Combine(path, g.ToString("D3"), b.ToString("D3"));
                Directory.CreateDirectory(folder);
                if (b == 0 || b == LeafCount(g) - 1)
                    File.WriteAllBytes(Path.Combine(folder, "item"), new byte[g + 1]);
            }
        string wideGroup = Path.Combine(path, (groups - 1).ToString("D3"));
        foreach (string name in new[] { "000-note", "195-note", "zzz" })
            File.WriteAllBytes(Path.Combine(wideGroup, name), []);

        var expectedTop = Enumerable.Range(0, groups).Reverse().SelectMany(g =>
            new[] { 0, LeafCount(g) - 1 }.Select(b => Path.Combine(path, g.ToString("D3"), b.ToString("D3"), "item")))
            .Take(100).ToArray();
        using var deadline = new CancellationTokenSource(TimeSpan.FromSeconds(25));
        var scanner = new SpaceScanner();
        var result = await scanner.ScanAsync(path, deadline.Token).WaitAsync(TimeSpan.FromSeconds(30));
        long bytes = groups * (groups + 1);
        int directories = groups + (groups - 1) * normalLeaves + wideLeaves;
        Check(scanner.DirectoryCount == directories && scanner.FileCount == 2 * groups + 3 &&
            scanner.Bytes == bytes && result.Root.Bytes == bytes && scanner.ErrorCount == 0 &&
            scanner.SkippedLinks == 0, "wide queue completes all sibling slices including the final partial slice");
        Check(result.Root.Children.Length == groups && result.Root.Children.All(group =>
            group.Bytes == 2 * (int.Parse(group.Name) + 1) &&
            group.Children.Count(child => child.IsDirectory) == LeafCount(int.Parse(group.Name))),
            "wide queue aggregate and leaf count in every branch");
        Check(result.Largest.Select(file => file.FullPath).SequenceEqual(expectedTop), "wide queue Top 100 paths");
        Console.WriteLine($"PASS {directories:N0}-directory tree, mixed sibling slices and final partial batches");
    }

    private static async Task CreateFixtureJunction(string link, string target)
    {
        var psi = new ProcessStartInfo("powershell.exe") { UseShellExecute = false, CreateNoWindow = true };
        psi.ArgumentList.Add("-NoProfile");
        psi.ArgumentList.Add("-Command");
        psi.ArgumentList.Add("New-Item -ItemType Junction -Path $env:ATLAS_LINK -Target $env:ATLAS_SCAN_ROOT -ErrorAction Stop | Out-Null");
        psi.Environment["ATLAS_LINK"] = link;
        psi.Environment["ATLAS_SCAN_ROOT"] = target;
        using var proc = Process.Start(psi)!;
        await proc.WaitForExitAsync();
        Check(proc.ExitCode == 0, "create fixture junction");
    }

    private static async Task CheckStaleDirectory(string fixture)
    {
        // A saved, ordinary directory entry and its current replacement are separate
        // fixed states of the same relative path. No thread timing is involved.
        var previous = Directory.CreateDirectory(Path.Combine(fixture, "earlier-entry"));
        var selected = Directory.CreateDirectory(Path.Combine(fixture, "selected"));
        var outside = Directory.CreateDirectory(Path.Combine(fixture, "outside-selection"));
        previous.CreateSubdirectory(Path.Combine("branch", "inner", "leaf"));
        var oldBranch = previous.EnumerateDirectories().Single();
        var oldInner = oldBranch.EnumerateDirectories().Single();
        var oldLeaf = oldInner.EnumerateDirectories().Single();
        Check(!oldBranch.Attributes.HasFlag(FileAttributes.ReparsePoint) &&
            !oldInner.Attributes.HasFlag(FileAttributes.ReparsePoint), "captured ordinary ancestor entries");
        string sentinelName = "outside-only.bin";
        var externalLeaf = outside.CreateSubdirectory(Path.Combine(oldInner.Name, oldLeaf.Name));
        File.WriteAllBytes(Path.Combine(externalLeaf.FullName, sentinelName), new byte[8191]);
        var localLeaf = selected.CreateSubdirectory(Path.Combine("control", oldInner.Name, oldLeaf.Name));
        File.WriteAllBytes(Path.Combine(localLeaf.FullName, "inside.bin"), new byte[17]);
        string link = Path.Combine(selected.FullName, oldBranch.Name);
        try
        {
            await CreateFixtureJunction(link, outside.FullName);
            Check(File.GetAttributes(link).HasFlag(FileAttributes.ReparsePoint), "replacement is a reparse point");
            using var anchor = DirectoryReader.OpenDirectory(@"\\?\" + selected.FullName);
            Check(!anchor.IsInvalid, "open selected root by handle");
            using var relative = new RelativeDirectory(anchor);
            var visited = new List<(string Name, long Bytes)>();
            using (var control = relative.OpenChild(Path.Combine("control", oldInner.Name), oldLeaf.Name, out int error))
            {
                Check(control != null && !control.IsInvalid && error == 0, "rooted positive control opens");
                int read = DirectoryReader.Read(control!, new byte[DirectoryReader.BufferSize],
                    (name, _, bytes) => visited.Add((name, bytes)), default);
                Check(read == 0 && visited.SequenceEqual([("inside.bin", 17L)]),
                    "rooted positive control enumerates the expected file");
            }
            // The exact pending path is branch\inner\leaf; its first component now redirects.
            string staleParent = Path.Combine(oldBranch.Name, oldInner.Name);
            for (int attempt = 0; attempt < 2; attempt++)
            {
                using var refused = relative.OpenChild(staleParent, oldLeaf.Name, out int error);
                Check(refused == null && error != 0, "stale entry cannot open through a replaced ancestor");
            }
            using (var refused = relative.OpenChild("", oldBranch.Name, out int error))
                Check(refused == null && error != 0, "stale directory that is now a junction cannot open as final component");

            var scanner = new SpaceScanner();
            var result = await scanner.ScanAsync(selected.FullName, default);
            Check(scanner.FileCount == 1 && result.Root.Bytes == 17 && scanner.Bytes == 17 &&
                scanner.SkippedLinks == 1 && scanner.ErrorCount == 0 && result.Largest.Single().Name == "inside.bin" &&
                result.Root.Children.Single(row => row.Name == oldBranch.Name) is { IsSkipped: true, ChildCount: 0 },
                "selection retains its control file and excludes the out-of-selection sentinel");
            var linkScan = new SpaceScanner();
            var linkResult = await linkScan.ScanAsync(link, default);
            Check(linkResult.Root.IsSkipped && linkResult.Root.Bytes == 0 && linkScan.FileCount == 0 &&
                linkResult.Largest.Length == 0, "replacement selected as root stays skipped");
            Console.WriteLine("PASS stale directory entry rejected at both the ancestor and leaf, external sentinel excluded");
        }
        finally
        {
            // Delete only this fixture's junction itself before the normal private-tree cleanup.
            if (Directory.Exists(link))
            {
                Check(Path.GetDirectoryName(Path.GetFullPath(link)) == selected.FullName &&
                    Path.GetFileName(link) == "branch" && File.GetAttributes(link).HasFlag(FileAttributes.ReparsePoint),
                    "known local test junction before cleanup");
                Directory.Delete(link, recursive: false);
            }
        }
    }
}
