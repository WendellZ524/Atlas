using System.Diagnostics;
using System.Runtime.InteropServices;
using Atlas;

var testRoot = Directory.CreateTempSubdirectory("Atlas-transfer-checks-").FullName;
var links = new List<string>();
try
{
    string source = Directory.CreateDirectory(Path.Combine(testRoot, "来源")).FullName;
    string destination = Directory.CreateDirectory(Path.Combine(testRoot, "目标")).FullName;
    string sourceFile = Path.Combine(source, "文 件.txt");
    string output = Path.Combine(destination, "来源", "文 件.txt");
    Directory.CreateDirectory(Path.Combine(source, "空目录"));
    File.WriteAllText(sourceFile, "first");
    bool ntfs = new DriveInfo(Path.GetPathRoot(testRoot)!).DriveFormat == "NTFS";
    if (ntfs) File.WriteAllText(sourceFile + ":atlas-test", "named stream");

    Task<CopyResult> Run(string[] paths, string target, bool overwrite = false, bool verify = true) =>
        TransferEngine.RunAsync(new(paths, target, overwrite, verify), _ => { }, default);
    var result = await Run([source], destination);
    Require(result.Files == 1 && result.Errors == 0 && result.Changed, string.Join("\n", result.Notes));
    Require(File.ReadAllText(output) == "first", "Recursive copy data");
    Require(Directory.Exists(Path.Combine(destination, "来源", "空目录")), "Empty folder");
    if (ntfs) Require(File.ReadAllText(output + ":atlas-test") == "named stream", "Alternate stream");
    Console.WriteLine("PASS recursive verified Unicode copy, empty directories, streams on NTFS");

    File.WriteAllText(sourceFile, "second");
    result = await Run([source], destination);
    Require(result.Skipped == 1 && File.ReadAllText(output) == "first", "Skip conflict");
    result = await Run([source], destination, true);
    Require(result.Files == 1 && File.ReadAllText(output) == "second", "Commit replacement");
    result = await Run([sourceFile, Path.Combine(source, "missing.txt")], destination);
    Require(result.Files == 1 && result.Errors == 1, "Continue past missing root");
    Console.WriteLine("PASS skip, replace, partial failure");

    result = await Run([source], Path.Combine(source, "空目录"), true);
    Require(result.Errors == 1 && !result.Changed, "Nested destination");
    result = await Run([sourceFile], source, true);
    Require(result.Errors == 1 && File.ReadAllText(sourceFile) == "second", "Same file");
    Console.WriteLine("PASS self-copy and nested destination");

    if (ntfs)
    {
        string hardLinkFolder = Directory.CreateDirectory(Path.Combine(testRoot, "hard-link-target")).FullName;
        string hardLink = Path.Combine(hardLinkFolder, Path.GetFileName(sourceFile));
        Require(NativeChecks.CreateHardLinkW(hardLink, sourceFile, 0), "Create hard link fixture");
        result = await Run([sourceFile], hardLinkFolder, true);
        Require(result.Errors == 1 && !result.Changed && File.ReadAllText(sourceFile) == "second", "Hard-link identity");
        result = await Run([sourceFile + ":atlas-test"], destination, true);
        Require(result.Errors == 1 && !result.Changed, "Explicit stream path");
        Console.WriteLine("PASS hard-link identity and explicit stream path");
        string alias = Path.Combine(testRoot, "junction");
        var info = new ProcessStartInfo("powershell.exe") { UseShellExecute = false, CreateNoWindow = true };
        info.ArgumentList.Add("-NoProfile");
        info.ArgumentList.Add("-NonInteractive");
        info.ArgumentList.Add("-Command");
        info.ArgumentList.Add("$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:ATLAS_LINK -Target $env:ATLAS_TARGET | Out-Null");
        info.Environment["ATLAS_LINK"] = alias;
        info.Environment["ATLAS_TARGET"] = source;
        using var helper = Process.Start(info)!;
        await helper.WaitForExitAsync();
        Require(helper.ExitCode == 0, "Create junction fixture");
        links.Add(alias);
        result = await Run([source], Path.Combine(alias, "空目录"), true);
        Require(result.Errors == 1 && !result.Changed, "Alias to nested destination");
        result = await Run([Path.Combine(alias, "文 件.txt")], destination, true);
        Require(result.Errors == 1 && !result.Changed, "Source with junction ancestor");
        Console.WriteLine("PASS source and destination junction ancestor checks");
    }

    string large = Path.Combine(source, "large.bin");
    string oldTarget = Path.Combine(destination, "large.bin");
    using (var file = File.Create(large)) file.SetLength(128 * 1024L * 1024);
    File.WriteAllText(oldTarget, "keep");
    using var cts = new CancellationTokenSource();
    using var watcher = new FileSystemWatcher(destination, ".atlas-*.partial");
    watcher.Created += (_, _) => cts.Cancel();
    watcher.EnableRaisingEvents = true;
    result = await TransferEngine.RunAsync(new([large], destination, true, true), _ => { }, cts.Token);
    Require(result.Canceled && File.ReadAllText(oldTarget) == "keep", "Cancel during staging");
    Require(!Directory.EnumerateFiles(destination, "*.partial").Any(), "Canceled staging cleanup");
    Console.WriteLine("PASS in-flight cancellation preserves original and clears staging");
    await CheckSmallFileWorkers(testRoot);

    // Exploratory warm local measurement; avoid adding throughput assertions tied to this machine.
    var sw = Stopwatch.StartNew();
    result = await Run([large], destination, true, false);
    sw.Stop();
    Require(result.Files == 1 && result.Bytes == new FileInfo(large).Length, "Large transfer");
    Console.WriteLine($"PASS native copy of 128 MiB in {sw.Elapsed.TotalMilliseconds:F0} ms, verify off");
    if (args.Contains("--benchmark")) await Benchmark(testRoot);
}
finally
{
    foreach (var link in links) Directory.Delete(link);
    var full = Path.GetFullPath(testRoot);
    if (Path.GetDirectoryName(full) == Path.TrimEndingDirectorySeparator(Path.GetFullPath(Path.GetTempPath()))
        && Path.GetFileName(full).StartsWith("Atlas-transfer-checks-", StringComparison.Ordinal))
        Directory.Delete(full, true);
}

static void Require(bool condition, string message)
{
    if (!condition) throw new InvalidOperationException(message);
}

static async Task CheckSmallFileWorkers(string root)
{
    string a = Directory.CreateDirectory(Path.Combine(root, "source-a")).FullName;
    string b = Directory.CreateDirectory(Path.Combine(root, "source-b")).FullName;
    string destination = Directory.CreateDirectory(Path.Combine(root, "batch-dest")).FullName;
    string[] inputs = new[] { a, b }.SelectMany(dir => Enumerable.Range(0, 12).Select(i =>
    {
        string file = Path.Combine(dir, $"part-{i}.txt");
        File.WriteAllText(file, Path.GetFileName(dir));
        return file;
    })).ToArray();
    var result = await TransferEngine.RunAsync(new(inputs, destination, false, true), _ => { }, default);
    Require(result.Files == 12 && result.Skipped == 12 && result.Errors == 0 &&
        Directory.EnumerateFiles(destination).All(p => File.ReadAllText(p) == "source-a"), "First wins on skip");
    result = await TransferEngine.RunAsync(new(inputs, destination, true, true), _ => { }, default);
    Require(result.Files == 24 && result.Errors == 0 && Directory.EnumerateFiles(destination)
        .All(p => File.ReadAllText(p) == "source-b"), "Last wins on overwrite");
    Console.WriteLine("PASS parallel siblings with duplicate destinations preserve skip and overwrite ordering");

    using (File.Open(inputs[0], FileMode.Open, FileAccess.Read, FileShare.None))
    {
        result = await TransferEngine.RunAsync(new([a], destination, true, true), _ => { }, default);
        Require(result.Errors == 1 && result.Files == 11, "Locked sibling isolates failure");
    }

    string group = Directory.CreateDirectory(Path.Combine(root, "cancel-siblings")).FullName;
    string output = Directory.CreateDirectory(Path.Combine(destination, Path.GetFileName(group))).FullName;
    byte[] content = new byte[1024 * 1024];
    new Random(22).NextBytes(content);
    for (int i = 0; i < 64; i++)
    {
        File.WriteAllBytes(Path.Combine(group, $"{i}.bin"), content);
        File.WriteAllText(Path.Combine(output, $"{i}.bin"), "keep");
    }
    using var cancel = new CancellationTokenSource();
    using var watcher = new FileSystemWatcher(output, ".atlas-*.partial");
    watcher.Created += (_, _) =>
    {
        if (Directory.EnumerateFiles(output, ".atlas-*.partial").Take(2).Count() == 2) cancel.Cancel();
    };
    watcher.EnableRaisingEvents = true;
    result = await TransferEngine.RunAsync(new([group], destination, true, true), _ => { }, cancel.Token);
    watcher.EnableRaisingEvents = false;
    Require(result.Canceled && result.Errors == 0, "Cancel during multiple active staging writes");
    Require(!Directory.EnumerateFiles(output, "*.partial").Any(), "Clean all parallel staging");
    int complete = 0;
    foreach (string path in Directory.EnumerateFiles(output))
    {
        if (new FileInfo(path).Length == 4) Require(File.ReadAllText(path) == "keep", "Original preserved");
        else
        {
            Require(File.ReadAllBytes(path).AsSpan().SequenceEqual(content), "Committed result complete");
            complete++;
        }
    }
    Require(result.Files == complete, "Concurrent completed-file count");
    Console.WriteLine("PASS parallel verified copy isolates a locked file, cancels active writes, preserves complete outputs");
}

static async Task Benchmark(string root)
{
    string source = Directory.CreateDirectory(Path.Combine(root, "benchmark-source")).FullName;
    var random = new Random(1729);
    byte[] block = new byte[1024 * 1024];
    using (var stream = File.Create(Path.Combine(source, "video.bin")))
    {
        for (int i = 0; i < 128; i++)
        {
            random.NextBytes(block);
            stream.Write(block);
        }
    }
    for (int folder = 0; folder < 8; folder++)
    {
        string dir = Directory.CreateDirectory(Path.Combine(source, $"batch-{folder}")).FullName;
        for (int file = 0; file < 64; file++)
            File.WriteAllBytes(Path.Combine(dir, $"{file}.bin"), block.AsSpan(file, 8192));
    }
    string[] engines = ["Atlas-1", "Atlas-4", "Atlas-8", "Robocopy",
        "Robocopy", "Atlas-8", "Atlas-4", "Atlas-1", "Atlas-8", "Atlas-1", "Robocopy", "Atlas-4"];
    for (int i = 0; i < engines.Length; i++)
    {
        string destination = Directory.CreateDirectory(Path.Combine(root, $"bench-{i}")).FullName;
        string output = Path.Combine(destination, Path.GetFileName(source));
        var timer = Stopwatch.StartNew();
        if (engines[i].StartsWith("Atlas-"))
        {
            int workers = int.Parse(engines[i].Split('-')[1]);
            var result = await TransferEngine.RunAsync(new([source], destination, false, false), _ => { }, default, workers);
            Require(result.Errors == 0 && result.Files == 513, "Benchmark Atlas");
        }
        else
        {
            var info = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "robocopy.exe"))
            {
                UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true,
            };
            foreach (string arg in new[]{source, output, "/E", "/MT:8", "/R:0", "/W:0", "/NJH", "/NJS", "/NFL", "/NDL", "/NP"})
                info.ArgumentList.Add(arg);
            using var proc = Process.Start(info)!;
            var log = proc.StandardOutput.ReadToEndAsync();
            await proc.WaitForExitAsync();
            Require(proc.ExitCode < 8, await log);
        }
        timer.Stop();
        var outputs = new DirectoryInfo(output).EnumerateFiles("*", SearchOption.AllDirectories).ToArray();
        Require(outputs.Length == 513 && outputs.Sum(f => f.Length) == 132 * 1024L * 1024, "Benchmark output");
        Console.WriteLine($"BENCH {i + 1} {engines[i]} 132 MiB, 513 files, {timer.Elapsed.TotalMilliseconds:F0} ms");
    }
}

internal static class NativeChecks
{
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    internal static extern bool CreateHardLinkW(string link, string existing, nint attributes);
}
