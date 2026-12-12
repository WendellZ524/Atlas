using System.Diagnostics;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;

[JsonUnmappedMemberHandling(JsonUnmappedMemberHandling.Disallow)]
record Request(string cwd, string command, string engine = "bash", int timeoutMs = 30000, int maxBytes = 1048576, bool compat = false);
record Result(string engine, string executable, string stdout, string stderr, int? exitCode, string? finalCwd,
    bool timedOut, bool cancelled, bool truncated);

static class Runner
{
    public static async Task<Result> Run(JsonElement input, CancellationToken cancel)
    {
        var r = input.Deserialize<Request>() ?? throw new ArgumentException("Missing arguments");
        if (string.IsNullOrWhiteSpace(r.command) || r.command.Contains('\0') ||
            !Path.IsPathFullyQualified(r.cwd) || !Path.IsPathRooted(r.cwd) ||
            r.cwd[1] != ':' || !Directory.Exists(r.cwd))
            throw new ArgumentException("Expected command and existing absolute local cwd");

        if (r.timeoutMs is < 1 or > 3600000 || r.maxBytes is < 1 or > 4194304)
            throw new ArgumentException("Invalid timeoutMs or maxBytes");
        if (r.compat)
        {
            var command = (r.engine, r.command) switch
            {
                ("powershell" or "pwsh", "pwd") => "(Get-Location).ProviderPath",
                ("powershell" or "pwsh", "ls") => "Get-ChildItem -Name",
                _ => throw new ArgumentException("Compatibility accepts only pwd or ls on PowerShell")
            };
            r = r with { command = command };
        }
        cancel.ThrowIfCancellationRequested();
        var marker = Guid.NewGuid().ToString("N");
        var info = new ProcessStartInfo
        {
            WorkingDirectory = r.cwd, RedirectStandardInput = true, RedirectStandardOutput = true,
            RedirectStandardError = true, CreateNoWindow = true
        };
        info.Environment["WSL_UTF8"] = "1";
        info.Environment.Remove("BASH_ENV");
        info.FileName = r.engine switch
        {
            "bash" => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), @"Git\bin\bash.exe"),
            "powershell" => Path.Combine(Environment.SystemDirectory, @"WindowsPowerShell\v1.0\powershell.exe"),
            "pwsh" => (Environment.GetEnvironmentVariable("PATH") ?? "").Split(';')
                .Where(Path.IsPathFullyQualified).Select(p => Path.Combine(p, "pwsh.exe"))
                .FirstOrDefault(File.Exists) ?? throw new FileNotFoundException("pwsh unavailable"),
            "wsl" => Path.Combine(Environment.SystemDirectory, "wsl.exe"),
            "sill" => Environment.GetEnvironmentVariable("ATLAS_SILL_BASH") ?? "",
            _ => throw new ArgumentException("Unknown engine")
        };
        if (!Path.IsPathFullyQualified(info.FileName) || !File.Exists(info.FileName))
            throw new FileNotFoundException($"Missing {r.engine} executable");
        var pwd = r.engine == "bash" ? "$(builtin pwd -W)" : "$PWD";
        var script = $"trap 'printf \"{marker}%s\\n\" \"{pwd}\" >&2' EXIT\n" + r.command;
        var ps = $$"""
            [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
            try {
                {{r.command}}
                if (!$?) { exit 1 }
            } catch {
                [Console]::Error.WriteLine($_.Exception.Message)
                exit 1
            } finally {
                if ($PWD.Provider.Name -eq 'FileSystem') { [Console]::Error.WriteLine('{{marker}}' + $PWD.ProviderPath) }
            }
            """;
        string[] arguments = r.engine switch
        {
            "powershell" or "pwsh" => ["-NoLogo", "-NonInteractive", "-NoProfile", "-Command", ps],
            "sill" => ["-c", script],
            "wsl" => ["--cd", r.cwd, "--exec", "/bin/bash", "--noprofile", "--norc", "-c", script],
            _ => ["--noprofile", "--norc", "-c", script]
        };
        foreach (var arg in arguments) info.ArgumentList.Add(arg);

        using var process = Process.Start(info)!;
        using var job = ProcessJob.Attach(process);
        process.StandardInput.Close();
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        deadline.CancelAfter(r.timeoutMs);
        var output = Capture(process.StandardOutput.BaseStream, r.maxBytes, null, deadline.Token);
        var errors = Capture(process.StandardError.BaseStream, r.maxBytes, marker, deadline.Token);
        bool interrupted = false;
        try
        {
            await Task.WhenAll(output, errors, process.WaitForExitAsync(deadline.Token)).WaitAsync(deadline.Token);
        }
        catch (OperationCanceledException)
        {
            interrupted = true;
        }
        finally
        {
            ProcessJob.Stop(job);
        }
        var stdout = await output;
        var stderr = await errors;
        var directory = stderr.directory;
        if (r.engine != "wsl") directory = directory?.Replace('/', '\\');
        return new(r.engine, info.FileName, stdout.text, stderr.text, interrupted ? null : process.ExitCode,
            directory, interrupted && !cancel.IsCancellationRequested, interrupted && cancel.IsCancellationRequested,
            stdout.truncated || stderr.truncated);
    }

    // Drain both pipes continuously. Keep a separate bounded suffix for the exit report.
    static async Task<(string text, bool truncated, string? directory)> Capture(
        Stream stream, int limit, string? marker, CancellationToken token)
    {
        var buffer = new byte[16384];
        var tail = new byte[marker == null ? 0 : 131072];
        using var prefix = new MemoryStream();
        long length = 0;
        try
        {
            while (await stream.ReadAsync(buffer, token) is int count && count > 0)
            {
                prefix.Write(buffer, 0, Math.Min(count, limit - (int)prefix.Length));
                if (tail.Length > 0)
                {
                    var offset = (int)(length % tail.Length);
                    var first = Math.Min(count, tail.Length - offset);
                    buffer.AsSpan(0, first).CopyTo(tail.AsSpan(offset));
                    buffer.AsSpan(first, count - first).CopyTo(tail);
                }
                length += count;
            }
        }
        catch (OperationCanceledException) when (token.IsCancellationRequested) { }
        string? directory = null;
        if (marker != null)
        {
            var offset = (int)(length % tail.Length);
            byte[] suffix = length < tail.Length ? tail[..offset] : [..tail[offset..], ..tail[..offset]];
            int index = suffix.AsSpan().LastIndexOf(Encoding.ASCII.GetBytes(marker));
            if (index >= 0)
            {
                directory = Encoding.UTF8.GetString(suffix.AsSpan(index + marker.Length)).TrimEnd('\r', '\n');
                length -= suffix.Length - index;
            }
        }
        return (Encoding.UTF8.GetString(prefix.GetBuffer(), 0, (int)Math.Min(length, limit)), length > limit, directory);
    }
}
