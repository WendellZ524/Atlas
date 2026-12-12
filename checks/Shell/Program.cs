using Atlas;
using System.Collections.Concurrent;

var root = Directory.CreateTempSubdirectory("AtlasShell").FullName;
try
{
    if (ShellSession.Available.Count == 0) throw new Exception("No engines");
    foreach (var engine in ShellSession.Available)
    {
        Console.WriteLine(engine);
        using var session = new ShellSession(engine, root);
        var paths = new ConcurrentQueue<string>();
        var exit = new TaskCompletionSource<int>();
        session.Exited += code => exit.TrySetResult(code);
        var output = new ConcurrentQueue<string>();
        session.Output += output.Enqueue;
        session.DirectoryChanged += paths.Enqueue;
        session.Start(96, 25);
        void Until(Func<bool> test)
        {
            if (!SpinWait.SpinUntil(test, 15000)) throw new Exception("Timeout: " + string.Join(",", paths));
        }
        Until(() => session.IsIdle && string.Equals(paths.LastOrDefault(),root,StringComparison.OrdinalIgnoreCase));
        session.Resize(120, 30);
        session.Write("\u001b[O");
        session.Write("\u001b[I");
        if (!session.IsIdle) throw new Exception("focus notifications changed prompt state");
        var sub = Directory.CreateDirectory(Path.Combine(root, "路径 a' b[2] $x & !")).FullName;
        if (!session.TryNavigate(sub)) throw new Exception("navigate");
        Until(() => session.IsIdle && paths.Last() == sub);
        session.Write(engine.Contains("Bash") ? "cd " : "Set-Location -LiteralPath ");
        if (session.TryNavigate(sub) || !session.TryInsertPaths([root])) throw new Exception("editing");
        session.Write("\r");
        Until(() => session.IsIdle && paths.Last() == root);
        var bash = engine.Contains("Bash");
        session.Write(bash ? "sleep 0.4\r" : "Start-Sleep -Milliseconds 400\r");
        if (session.TryNavigate(sub) || session.TryInsertPaths([sub])) throw new Exception("busy");
        session.Write("echo ");
        await Task.Delay(1100);
        if (session.IsIdle || session.TryNavigate(sub)) throw new Exception("typeahead lost");
        session.Write("中文\r");
        Until(() => session.IsIdle);
        if (session.TryNavigate(@"\\invalid\share")) throw new Exception("network");
        if (!session.TryNavigate(Path.Combine(root, "missing"))) throw new Exception("missing");
        Until(() => session.IsIdle && paths.Count == 4 && paths.Last() == root);
        if (engine == "WSL Bash")
        {
            session.Write("cd /tmp\r");
            Until(() => session.IsIdle && paths.Last().StartsWith(@"\\wsl.localhost\"));
            if (!session.TryNavigate(root)) throw new Exception("return");
            Until(() => session.IsIdle && paths.Last() == root);
        }
        if (!bash)
        {
            var count = paths.Count;
            session.Write("cd Env:\r");
            Until(() => session.IsIdle);
            Until(() => paths.Count > count && paths.Last() == "");
            count = paths.Count;
            if (!session.TryNavigate(root)) throw new Exception("provider");
            Until(() => session.IsIdle && paths.Count > count);
        }
        session.Write(bash ? "echo a\rsleep 1\r" : "echo a\rStart-Sleep -Seconds 1\r");
        await Task.Delay(400);
        if (session.IsIdle) throw new Exception("second command still running");
        Until(() => session.IsIdle);
        if (!string.Concat(output).Contains("中文")) throw new Exception("output encoding");
        session.Write(bash ? "printf '\\033]9;9;C:/\\007'\r" : "Write-Host ([char]27 + ']9;9;C:/' + [char]7)\r");
        Until(() => session.IsIdle);
        if (paths.Last() != root) throw new Exception("untrusted OSC");
        session.Write(bash ? "sleep 5\r" : "Start-Sleep 5\r");
        await Task.Delay(400);
        session.Write("\x03");
        if (!SpinWait.SpinUntil(() => session.IsIdle, 3000) || !session.TryNavigate(root))
            throw new Exception("foreground interrupt did not restore prompt");
        Until(() => session.IsIdle);
        session.Write("echo draft");
        await Task.Delay(150);
        session.Write("\x03");
        Until(() => session.IsIdle);
        session.Write("echo one\recho two\r");
        await Task.Delay(35);
        session.Write("\x03");
        session.Write(bash ? "sleep 1\r" : "Start-Sleep 1\r");
        await Task.Delay(350);
        if (session.IsIdle || session.TryNavigate(sub)) throw new Exception("stale prompt after interrupt");
        session.Write("exit 17\r");
        if (await exit.Task.WaitAsync(TimeSpan.FromSeconds(10)) != 17) throw new Exception("exit");
        using var closed = new ShellSession(engine, root);
        var stopped = new TaskCompletionSource<int>();
        closed.Exited += code => stopped.TrySetResult(code);
        closed.Start(96, 25);
        Until(() => closed.IsIdle);
        closed.Write(bash ? "sleep 10\r" : "Start-Sleep 10\r");
        await Task.Delay(150);
        var write = Task.Run(() => closed.Write(new string('x', 200000)));
        if (await Task.WhenAny(write, Task.Delay(500)) != write) throw new Exception("blocked writer");
        closed.Dispose();
        await stopped.Task.WaitAsync(TimeSpan.FromSeconds(4));
    }
}
finally { SpinWait.SpinUntil(() => { try { Directory.Delete(root, true); return true; } catch (IOException) { return false; } }, 3000); }
