using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Text;

namespace Atlas;

internal sealed record RoboRequest(string[] Sources, string Destination, bool Differential = false,
    bool Restartable = false, int Threads = 8, int Retries = 2);
internal sealed record RoboUpdate(string Phase, string Source, int CompletedBatches, int TotalBatches);
internal sealed record RoboResult(int CompletedBatches, int TotalBatches, int Errors, bool Changed, bool Canceled,
    IReadOnlyList<string> Notes)
{
    public int NoCopyBatches { get; init; }
}

internal static class RobocopyEngine
{
    internal static Task<RoboResult> RunAsync(RoboRequest request, Action<RoboUpdate> progress, CancellationToken token) =>
        Task.Run(() => Run(request, progress, token));

    private static async Task<RoboResult> Run(RoboRequest request, Action<RoboUpdate> progress, CancellationToken token)
    {
        int total = 0, completed = 0, errors = 0, unchanged = 0, omitted = 0;
        bool changed = false, canceled = false;
        var successes = new List<string>();
        var failures = new List<string>();
        void Note(string value, bool failure = false)
        {
            var list = failure ? failures : successes;
            if (list.Count < 120) list.Add(value); else omitted++;
        }
        void Report(string phase, string source)
        {
            progress(new(phase, source, completed, total));
        }
        try
        {
            token.ThrowIfCancellationRequested();
            Report("检查路径", request.Destination);
            var batches = RobocopyBatch.Create(RobocopyPlan.Prepare(request, token), token);
            total = batches.Count;
            foreach (var batch in batches)
            {
                bool invocationStarted = false;
                try
                {
                    token.ThrowIfCancellationRequested();
                    using var sourceAnchor = new NativeTransfer.DirectoryAnchor();
                    using var targetAnchor = new NativeTransfer.DirectoryAnchor();
                    sourceAnchor.Hold(batch.Source);
                    if (batch.Directory)
                    {
                        targetAnchor.Hold(Path.GetDirectoryName(batch.Destination)!);
                        if (!Directory.Exists(batch.Destination))
                        {
                            Directory.CreateDirectory(batch.Destination);
                            changed = true;
                        }
                    }
                    targetAnchor.Hold(batch.Destination);
                    var run = await Invoke(batch, request, () =>
                    {
                        // A failed or canceled native invocation can already have written destination data.
                        invocationStarted = true;
                        Report("Robocopy 运行中", batch.Label);
                    }, token);
                    changed |= run.Canceled || batch.Directory || run.ExitCode < 0 || run.ExitCode >= 8 || (run.ExitCode & 1) != 0;
                    if (run.Canceled)
                    {
                        Note($"{batch.Label} · 已取消（退出码 {run.ExitCode}），目标可能包含部分文件。", true);
                        break;
                    }
                    if (run.ExitCode is < 0 or >= 8)
                    {
                        errors++;
                        Note($"{batch.Label} · 退出码 {run.ExitCode}，本批部分或全部文件复制失败。\n{run.Diagnostic}", true);
                    }
                    else
                    {
                        completed++;
                        bool copied = (run.ExitCode & 1) != 0;
                        if (!copied) unchanged++;
                        string details = copied ? "本批有文件已复制" : "本批未复制文件";
                        if ((run.ExitCode & 2) != 0) details += "，保留目标额外项目";
                        if ((run.ExitCode & 4) != 0) details += "，有不匹配项";
                        Note($"{batch.Label} · 退出码 {run.ExitCode}，{details}。");
                    }
                    Report("已处理批次", batch.Label);
                }
                catch (Exception ex) when (FileError(ex))
                {
                    errors++;
                    changed |= invocationStarted;
                    Note($"{batch.Label} · {ex.Message}", true);
                }
            }
        }
        catch (OperationCanceledException) when (token.IsCancellationRequested) { canceled = true; }
        catch (Exception ex) when (FileError(ex)) { errors++; Note($"任务 · {ex.Message}", true); }
        canceled |= token.IsCancellationRequested;
        var notes = failures.Concat(successes).Take(120).ToList();
        omitted += failures.Count + successes.Count - notes.Count;
        if (omitted > 0) notes.Add($"另有 {omitted} 条批次明细已省略。");
        return new(completed, total, errors, changed, canceled, notes) { NoCopyBatches = unchanged };
    }

    private static bool FileError(Exception ex) =>
        ex is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException or Win32Exception;

    private sealed record NativeResult(int ExitCode, bool Canceled, string Diagnostic);

    private static async Task<NativeResult> Invoke(RobocopyBatch batch, RoboRequest request, Action started, CancellationToken token)
    {
        string log = Path.GetTempFileName();
        try
        {
            var start = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "robocopy.exe"))
            {
                UseShellExecute = false, CreateNoWindow = true, RedirectStandardError = true, RedirectStandardOutput = true
            };
            var args = start.ArgumentList;
            args.Add(batch.Source);
            args.Add(batch.Destination);
            if (batch.Directory) args.Add("/E");
            else
            {
                foreach (string name in batch.FileNames) args.Add(name);
            }
            args.Add($"/MT:{request.Threads}");
            args.Add($"/R:{request.Retries}");
            args.Add("/W:1");
            args.Add("/COPY:DAT");
            args.Add("/NODCOPY");
            args.Add("/XJ");
            if (!request.Differential)
            {
                args.Add("/XC"); args.Add("/XN"); args.Add("/XO");
            }
            if (request.Restartable) args.Add("/Z");
            foreach (string flag in new[] { "/NFL", "/NDL", "/NJH", "/NJS", "/NP", "/BYTES" }) args.Add(flag);
            args.Add("/UNILOG:" + log);
            using var process = new Process { StartInfo = start };
            token.ThrowIfCancellationRequested();
            if (!process.Start()) throw new IOException("未能启动系统 Robocopy。");
            using var stop = token.Register(() =>
            {
                try { process.Kill(entireProcessTree: true); }
                catch (InvalidOperationException) { } // Already exited.
                catch (Win32Exception)
                {
                    try { process.Kill(); }
                    catch (Exception ex) when (ex is Win32Exception or InvalidOperationException) { }
                }
            });
            var error = process.StandardError.ReadToEndAsync();
            var output = process.StandardOutput.ReadToEndAsync();
            started();
            await process.WaitForExitAsync();
            await Task.WhenAll(error, output);
            int code = process.ExitCode;
            string details = "";
            if (code is < 0 or >= 8 && !token.IsCancellationRequested)
            {
                var lines = File.ReadLines(log, Encoding.Unicode).Where(x => !string.IsNullOrWhiteSpace(x))
                    .Take(12).Select(x => x.Trim()).ToList();
                if (lines.Count == 0) lines.Add((await error + "\n" + await output).Trim());
                details = string.Join("\n", lines);
                if (details.Length > 2000) details = details[..2000] + "…";
            }
            return new(code, token.IsCancellationRequested, details);
        }
        finally
        {
            try { File.Delete(log); }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { }
        }
    }
}
