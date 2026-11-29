using System.Buffers.Binary;
using System.ComponentModel;
using System.Diagnostics;
using System.IO.Pipes;
using System.Security.Principal;
using Atlas.Scan;

if (args is ["fixture", var nonceArg, var pidArg, var mode])
{
    try
    {
        return await MftPipe.ServeAsync('D', nonceArg, int.Parse(pidArg), (visit, token) =>
        {
            if (mode == "error") throw new IOException("预设的元数据读取故障");
            for (int i = 0; mode is "endless" || i < 9000; i++)
            {
                token.ThrowIfCancellationRequested();
                visit(Record(i));
                if (mode == "endless" && i % 100 == 0) Thread.Sleep(1);
            }
        });
    }
    catch { return 3; }
}

if (args is ["disappearing-parent"])
{
    await MftPipe.FetchAsync('D', nonce =>
    {
        var worker = Start("fixture", nonce, Environment.ProcessId.ToString(), "endless");
        Console.WriteLine(worker.Id);
        Console.Out.Flush();
        return worker;
    }, false, records =>
    {
        foreach (var _ in records) Environment.Exit(23);
        return 0;
    }, default);
    return 1;
}

TestWire();
TestArgs();
int childId = 0;
Process Child(string nonce, string mode = "records")
{
    var child = Start("fixture", nonce, Environment.ProcessId.ToString(), mode);
    childId = child.Id;
    return child;
}

int count = await MftPipe.FetchAsync('D', nonce => Child(nonce), false, rows =>
{
    int i = 0;
    foreach (var row in rows)
    {
        var expected = Record(i++);
        Check(row.Reference == expected.Reference && row.BaseReference == expected.BaseReference &&
            row.IsReparse == expected.IsReparse && row.IsDirectory == expected.IsDirectory &&
            row.DataLength == expected.DataLength && row.Names.SequenceEqual(expected.Names), "stream fields");
    }
    return i;
}, default);
Check(count == 9000 && childId != Environment.ProcessId, "authenticated two-process multi-frame roundtrip");
await Gone(childId);

await Expect<IOException>(() => MftPipe.FetchAsync('D', n => Child(n, "error"), false, rows => rows.Count(), default),
    e => e.Message.Contains("预设的元数据读取故障"));
await Gone(childId);
using (var cancel = new CancellationTokenSource())
{
    await Expect<OperationCanceledException>(() => MftPipe.FetchAsync('D', n => Child(n, "endless"), false, rows =>
    {
        int n = 0;
        foreach (var _ in rows) if (++n == 300) cancel.Cancel();
        return n;
    }, cancel.Token));
    await Gone(childId);
}

await Expect<Win32Exception>(() => MftPipe.FetchAsync<int>('D', _ => throw new Win32Exception(1223),
    true, rows => rows.Count(), default), ex => ex.NativeErrorCode == 1223);
using (var canceledLaunch = new CancellationTokenSource())
using (var modal = new ManualResetEventSlim())
{
    var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
    var late = new TaskCompletionSource<int>(TaskCreationOptions.RunContinuationsAsynchronously);
    var job = MftPipe.FetchAsync('D', nonce =>
    {
        started.SetResult();
        modal.Wait();
        var child = Child(nonce);
        late.SetResult(child.Id);
        return child;
    }, false, rows => rows.Count(), canceledLaunch.Token);
    await started.Task.WaitAsync(TimeSpan.FromSeconds(5));
    canceledLaunch.Cancel();
    await Expect<OperationCanceledException>(() => job.WaitAsync(TimeSpan.FromSeconds(2)));
    modal.Set();
    await Gone(await late.Task, 15);
}

await PeerFailure("wrong-server-pid");
await PeerFailure("wrong-drive");
using (var identity = WindowsIdentity.GetCurrent())
{
    if (!new WindowsPrincipal(identity).IsInRole(WindowsBuiltInRole.Administrator))
    {
        await Expect<UnauthorizedAccessException>(() => MftPipe.FetchAsync('D', n => Child(n), true, rows => rows.Count(), default),
            ex => ex.Message.Contains("未获得管理员授权"));
        await Gone(childId);
        Check(await MftBroker.RunWorkerAsync(["--mft-worker", "D", Guid.NewGuid().ToString("N"), "4"]) == 2,
            "unprivileged production worker refused");
    }
}

using (var intermediary = StartWithOutput("disappearing-parent"))
{
    string? line = await intermediary.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(8));
    int orphan = int.Parse(line!);
    await intermediary.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(8));
    Check(intermediary.ExitCode == 23, "intermediary exited mid-stream");
    await Gone(orphan);
}
Console.WriteLine("PASS bounded framing, arguments, mutual Windows PID/identity, upload gate, split-token requirement, consent/cancellation, parent death and worker cleanup");
return 0;

static MftRecord Record(int i) => new((ulong)i, (ulong)(i / 200), i % 3 == 0, i % 7 == 0, i % 5 == 0 ? null : i,
    [new(5, "文🚀" + i, 3), new(6, "a\ud800b", 0)]);

static void TestWire()
{
    using var output = new MemoryStream();
    MftWire.Send(output, (visit, token) => visit(Record(1)), default);
    byte[] data = output.ToArray();
    void Bad(byte[] bytes)
    {
        try { _ = MftWire.Read(new MemoryStream(bytes), default).ToList(); }
        catch (Exception ex) when (ex is IOException or InvalidDataException) { return; }
        throw new Exception("accepted invalid frame");
    }
    Bad(data[..^1]);
    byte[] wrongCount = (byte[])data.Clone();
    wrongCount[^8]++;
    Bad(wrongCount);
    byte[] invalidFlags = (byte[])data.Clone();
    invalidFlags[4 + 16] = 4;
    Bad(invalidFlags);
    byte[] huge = new byte[4];
    BinaryPrimitives.WriteInt32LittleEndian(huge, 3 * 1024 * 1024);
    Bad(huge);
    BinaryPrimitives.WriteInt32LittleEndian(huge, int.MinValue);
    Bad(huge);
    using var failed = new MemoryStream();
    try { MftWire.Send(failed, (_, _) => throw new IOException(new string('界', 10000)), default); } catch (IOException) { }
    Check(failed.Length < 4096, "bounded error");
    Bad(failed.ToArray());
}

static void TestArgs()
{
    string id = Guid.NewGuid().ToString("N");
    bool Valid(params string[] args) => MftBroker.ParseWorker(args, out _, out _, out _);
    Check(Valid("--mft-worker", "D", id, "4"), "exact worker args");
    Check(!Valid("--mft-worker", "D:\\file", id, "4") && !Valid("--mft-worker", "D", "../pipe", "4") &&
        !Valid("--mft-worker", "D", id, Environment.ProcessId.ToString()) && !Valid("--mft-worker", "D", id, "-1") &&
        !Valid("--mft-worker", "D", id, "4", "extra"), "reject paths, malformed identity and arguments");
}

static async Task PeerFailure(string mode)
{
    string nonce = Guid.NewGuid().ToString("N");
    using var server = MftPeer.CreateServer(nonce);
    int pid = mode == "wrong-server-pid" ? 4 : Environment.ProcessId;
    using var child = Start("fixture", nonce, pid.ToString(), "records");
    using var limit = new CancellationTokenSource(TimeSpan.FromSeconds(8));
    await server.WaitForConnectionAsync(limit.Token);
    if (mode == "wrong-drive")
    {
        // Authenticated worker must not send even the frame header before a matching handshake.
        using var noData = new CancellationTokenSource(TimeSpan.FromMilliseconds(200));
        await Expect<OperationCanceledException>(() => server.ReadAsync(new byte[1], noData.Token).AsTask());
        try { MftPeer.Authenticate(server, Environment.ProcessId, false); throw new Exception("bad client pid accepted"); }
        catch (UnauthorizedAccessException) { }
        await server.WriteAsync(MftWire.Hello('C'), limit.Token);
    }
    await child.WaitForExitAsync(limit.Token);
    Check(child.ExitCode == 3 && await server.ReadAsync(new byte[1], limit.Token) == 0, "refused before metadata output");
}

static Process Start(params string[] args) => Launch(false, args);
static Process StartWithOutput(params string[] args) => Launch(true, args);
static Process Launch(bool output, string[] args)
{
    var info = new ProcessStartInfo(Environment.ProcessPath!) { UseShellExecute = false, RedirectStandardOutput = output };
    foreach (string arg in args) info.ArgumentList.Add(arg);
    return Process.Start(info)!;
}
static async Task Gone(int pid, int seconds = 5)
{
    try
    {
        using var child = Process.GetProcessById(pid);
        await child.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(seconds));
    }
    catch (ArgumentException) { }
}
static async Task Expect<T>(Func<Task> action, Func<T, bool>? predicate = null) where T : Exception
{
    try { await action(); }
    catch (T ex) when (predicate == null || predicate(ex)) { return; }
    throw new Exception("Expected " + typeof(T).Name);
}
static void Check(bool ok, string message) { if (!ok) throw new Exception(message); }
