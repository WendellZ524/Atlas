using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using Atlas;

var root = Directory.CreateTempSubdirectory("AtlasRoboChecks-").FullName;
var links = new List<string>();
try
{
    string source = Directory.CreateDirectory(Path.Combine(root, "样本 文档")).FullName;
    string target = Directory.CreateDirectory(Path.Combine(root, "输出")).FullName;
    string output = Path.Combine(target, Path.GetFileName(source));
    string empty = Directory.CreateDirectory(Path.Combine(source, "空目录")).Name;
    string sample = Path.Combine(source, "a & (v1).txt");
    File.WriteAllText(sample, "first");
    File.WriteAllText(Path.Combine(source, "只有目录模式选择.txt"), "other");
    string copied = Path.Combine(output, Path.GetFileName(sample));
    Task<RoboResult> Run(string[] sources, string dest, bool differential = false, bool restartable = false, int retries = 0) =>
        RobocopyEngine.RunAsync(new(sources, dest, differential, restartable, 8, retries), _ => { }, default);
    var result = await Run([source], target);
    Pass(result, 1);
    Require(File.ReadAllText(copied) == "first" && Directory.Exists(Path.Combine(output, empty)), "文件/空目录复制异常");
    Require(result.Notes.Any(x => x.Contains("退出码 1")), "缺少实际退出码");
    File.WriteAllText(sample, "second content");
    result = await Run([source], target);
    Pass(result, 1);
    Require(result.NoCopyBatches == 1 && File.ReadAllText(copied) == "first", "默认模式覆盖了同名目标");
    result = await Run([source], target, true, true);
    Pass(result, 1);
    Require(File.ReadAllText(copied) == "second content", "差异/可续传模式未更新");
    Require((await Run([source], target, false, true)).Errors > 0, "续传与跳过不兼容，应提示");
    Console.WriteLine("PASS /MT folder, empty directory, Unicode, default skip, differential /Z, root exit codes");

    string singleDest = Directory.CreateDirectory(Path.Combine(root, "单文件列表")).FullName;
    string another = Path.Combine(source, "b [2].dat");
    File.WriteAllText(another, "selection");
    result = await Run([sample, another], singleDest);
    Pass(result, 1);
    Require(Directory.GetFiles(singleDest).Length == 2 && !Directory.EnumerateDirectories(singleDest).Any(), "复制了未选项目");
    Require((await Run([Path.Combine(source, "*.txt")], singleDest)).Errors > 0, "接受了通配符");
    string dashFile = Path.Combine(source, "-MT");
    File.WriteAllText(dashFile, "literal filename");
    Require((await Run([dashFile], singleDest)).Errors == 1, "短横线文件被解释为开关");
    string duplicate = Path.Combine(root, Path.GetFileName(sample));
    File.WriteAllText(duplicate, "another");
    result = await Run([sample, duplicate], singleDest, true);
    Require(result.Errors == 1 && !result.Changed && File.ReadAllText(Path.Combine(singleDest, Path.GetFileName(sample))) == "second content", "重复目标未经预检");
    Require((await Run([source], Path.Combine(source, empty))).Errors == 1, "子目录目标未拒绝");
    Require((await Run([source], root)).Errors == 1, "复制到自身未拒绝");
    Console.WriteLine("PASS explicit selected files only, duplicate names, wildcard and overlapping paths");
    await CheckFileBatches(root);

    string outside = Directory.CreateDirectory(Path.Combine(root, "外部")).FullName;
    string keep = Path.Combine(outside, "keep.txt");
    File.WriteAllText(keep, "sentinel");
    if (new DriveInfo(Path.GetPathRoot(root)!).DriveFormat == "NTFS")
    {
        string sourceLink = Path.Combine(source, "junction");
        MakeJunction(sourceLink, outside);
        links.Add(sourceLink);
        result = await Run([source], target);
        Pass(result, 1);
        Require(!Directory.Exists(Path.Combine(output, "junction")), "目录链接被复制");
        Require((await Run([Path.Combine(sourceLink, "keep.txt")], target)).Errors == 1, "单文件根的链接祖先未拒绝");
        string targetLink = Path.Combine(output, "dest-link");
        MakeJunction(targetLink, outside);
        links.Add(targetLink);
        Require((await Run([source], target, true)).Errors == 1 && File.ReadAllText(keep) == "sentinel", "目标树链接未拒绝");
        string linkTarget = Path.Combine(singleDest, "hard.txt");
        Require(CreateHardLinkW(linkTarget, keep, 0), "无法建立硬链接样本");
        string hardSource = Path.Combine(source, "hard.txt");
        File.WriteAllText(hardSource, "different content");
        result = await Run([hardSource], singleDest, true);
        Require(result.Errors == 1 && File.ReadAllText(keep) == "sentinel" && !result.Changed, "差异模式修改了其他硬链名称");
        Console.WriteLine("PASS source junction skipped, linked source ancestors and destination trees rejected, hard-linked destination protected");
    }

    string lockFile = Path.Combine(source, "locked.bin");
    File.WriteAllText(lockFile, "after retry");
    string lockOut = Path.Combine(singleDest, "locked.bin");
    using (File.Open(lockFile, FileMode.Open, FileAccess.ReadWrite, FileShare.None))
    {
        result = await Run([lockFile], singleDest);
        Require(result.Errors == 1 && result.Notes.Any(x => x.Contains("退出码") && x.Split('\n').Skip(1).Any(s => s.Contains("0x", StringComparison.OrdinalIgnoreCase))), "原生读取错误缺少系统诊断");
    }
    using (var held = File.Open(lockFile, FileMode.Open, FileAccess.ReadWrite, FileShare.None))
    {
        var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var retry = RobocopyEngine.RunAsync(new([lockFile], singleDest, true, true, 2, 3),
            p => { if (p.Phase.Contains("运行中")) started.TrySetResult(); }, default);
        await started.Task.WaitAsync(TimeSpan.FromSeconds(5));
        await Task.Delay(400);
        held.Close();
        Pass(await retry, 1);
        Require(File.ReadAllText(lockOut) == "after retry", "有界重试后内容异常");
    }
    File.Delete(lockOut);
    using (File.Open(lockFile, FileMode.Open, FileAccess.ReadWrite, FileShare.None))
    using (var cancel = new CancellationTokenSource())
    {
        var job = RobocopyEngine.RunAsync(new([lockFile], singleDest, true, true, 1, 5),
            p => { if (p.Phase.Contains("运行中")) cancel.CancelAfter(180); }, cancel.Token);
        result = await job.WaitAsync(TimeSpan.FromSeconds(5));
        Require(result.Canceled, "运行中的 Robocopy 未确认取消");
    }
    await Task.Delay(1100);
    Require(!File.Exists(lockOut), "取消后子进程仍继续写入");
    Console.WriteLine("PASS actual failure exit/diagnostic, bounded retry after releasing locked file, in-flight cancel without continuing process");
    if (args.Contains("--resume")) await CheckRestart(root);
}
finally
{
    string parent = Path.GetFullPath(Path.TrimEndingDirectorySeparator(Path.GetTempPath()));
    if (string.Equals(Path.GetDirectoryName(root), parent, StringComparison.OrdinalIgnoreCase)
        && Path.GetFileName(root).StartsWith("AtlasRoboChecks-", StringComparison.Ordinal))
    {
        foreach (var link in links)
            if (link.StartsWith(root + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase)
                && new DirectoryInfo(link).Attributes.HasFlag(FileAttributes.ReparsePoint)) Directory.Delete(link);
        Directory.Delete(root, true);
    }
}

static void Pass(RoboResult result, int batches) =>
    Require(result.CompletedBatches == batches && result.TotalBatches == batches && result.Errors == 0 && !result.Canceled,
        string.Join("\n", result.Notes));
static async Task CheckFileBatches(string root)
{
    string source = Directory.CreateDirectory(Path.Combine(root, "批次来源")).FullName;
    string destination = Directory.CreateDirectory(Path.Combine(root, "批次目标")).FullName;
    string[] files = Enumerable.Range(0, 300).Select(i => Path.Combine(source, $"报告 {i:D3} (表).txt")).ToArray();
    foreach (string file in files) File.WriteAllText(file, Path.GetFileName(file));
    File.WriteAllText(Path.Combine(source, "未选择.txt"), "excluded");
    string retained = Path.Combine(destination, Path.GetFileName(files[0]));
    File.WriteAllText(retained, "preserve");
    var events = new List<RoboUpdate>();
    var mixed = await RobocopyEngine.RunAsync(new(files[..60], destination), events.Add, default);
    Pass(mixed, 1);
    Require(mixed.NoCopyBatches == 0 && File.ReadAllText(retained) == "preserve", "混合批次错误标记或覆盖");
    Require(events.Count(e => e.Phase.Contains("运行中")) == 1 && events.Last().CompletedBatches == 1,
        "典型多选未使用一次原生命令或进度未按批次统计");
    events.Clear();
    var split = await RobocopyEngine.RunAsync(new(files, destination), events.Add, default);
    Pass(split, 2);
    Require(events.Count(e => e.Phase.Contains("运行中")) == 2
        && Directory.GetFiles(destination).Length == files.Length && !File.Exists(Path.Combine(destination, "未选择.txt")),
        "超过单批上限的精确选择异常");
    foreach (string file in files.Skip(1))
        Require(File.ReadAllText(Path.Combine(destination, Path.GetFileName(file))) == Path.GetFileName(file), "目标内容错误");

    var longNames = Enumerable.Range(0, 180).Select(i => new RobocopyRoot(
        Path.Combine(source, $"{i:D3}" + new string('字', 180)), Path.Combine(destination, $"{i:D3}"), false)).ToList();
    var budgeted = RobocopyBatch.Create(longNames, default);
    Require(budgeted.Count >= 2 && budgeted.Sum(x => x.FileNames.Length) == 180, "UTF-16 参数长度拆分异常");

    using var hold = File.Open(files[1], FileMode.Open, FileAccess.ReadWrite, FileShare.None);
    string failingTarget = Directory.CreateDirectory(Path.Combine(root, "故障批次")).FullName;
    var failed = await RobocopyEngine.RunAsync(new(files[..3], failingTarget, Retries: 0), _ => { }, default);
    Require(failed.Errors == 1 && failed.CompletedBatches == 0 && failed.Changed
        && failed.Notes.Any(x => x.Contains("退出码") && x.Contains("0x") && x.Contains(Path.GetFileName(files[1])))
        && File.Exists(Path.Combine(failingTarget, Path.GetFileName(files[0]))), "单批部分失败位置或诊断丢失");
    Console.WriteLine("PASS 60 explicit sibling files in 1 invocation, 300 in 2; mixed skip/copy preserves data, exact content, command budget and failed-batch diagnostic");
}

static async Task CheckRestart(string root)
{
    string parent = Directory.CreateDirectory(Path.Combine(root, "restart-input")).FullName;
    string dest = Directory.CreateDirectory(Path.Combine(root, "restart-output")).FullName;
    string file = Path.Combine(parent, "large.bin");
    string output = Path.Combine(dest, "large.bin");
    byte[] chunk = new byte[1024 * 1024];
    var random = new Random(17);
    using (var stream = File.Create(file))
        for (int i = 0; i < 128; i++)
        {
            random.NextBytes(chunk);
            stream.Write(chunk);
        }
    byte[] Hash(string path) { using var stream = File.OpenRead(path); return SHA256.HashData(stream); }
    byte[] expected = Hash(file);
    using var cancel = new CancellationTokenSource();
    using var watcher = new FileSystemWatcher(dest, "large.bin");
    watcher.Created += (_, _) => cancel.Cancel();
    watcher.EnableRaisingEvents = true;
    var request = new RoboRequest([file], dest, Differential: true, Restartable: true, Retries: 1);
    var partial = await RobocopyEngine.RunAsync(request, _ => { }, cancel.Token);
    Require(partial.Canceled && File.Exists(output) && !expected.SequenceEqual(Hash(output)),
        "该次验证未观察到目标未完成时的中断");
    watcher.EnableRaisingEvents = false;
    Pass(await RobocopyEngine.RunAsync(request, _ => { }, default), 1);
    Require(expected.SequenceEqual(Hash(output)), "重提相同 /Z 任务后文件校验不符");
    Console.WriteLine("PASS 128 MiB /Z interrupted with a real incomplete destination, same request retried and final SHA-256 matched");
}
static void Require(bool result, string message)
{
    if (!result) throw new InvalidOperationException(message);
}
static void MakeJunction(string link, string target)
{
    var start = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, @"WindowsPowerShell\v1.0\powershell.exe"))
    { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true };
    start.ArgumentList.Add("-NoProfile");
    start.ArgumentList.Add("-Command");
    start.ArgumentList.Add("$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:ATLAS_LINK -Target $env:ATLAS_DIR | Out-Null");
    start.Environment["ATLAS_LINK"] = link;
    start.Environment["ATLAS_DIR"] = target;
    using var process = Process.Start(start)!;
    process.WaitForExit();
    Require(process.ExitCode == 0, "无法建立 junction 样本");
}
[DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
static extern bool CreateHardLinkW(string link, string existing, nint security);
