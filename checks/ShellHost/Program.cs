using System.Diagnostics;
using System.Text.Json;
using System.Text;

using var fixture = new Fixture();
var cwd = fixture.Root;
var child = Directory.CreateDirectory(Path.Combine(cwd, "中文 [a]")).FullName;

Process Start(params string[] args)
{
    var info = new ProcessStartInfo(Path.Combine(AppContext.BaseDirectory, "Atlas.ShellHost.exe"))
    {
        RedirectStandardInput = true, RedirectStandardOutput = true, StandardOutputEncoding = Encoding.UTF8
    };
    foreach (var arg in args) info.ArgumentList.Add(arg);
    return Process.Start(info)!;
}

JsonElement Run(string command, params string[] options)
{
    using var p = Start(["run", "--cwd", cwd, "--command", command, ..options]);
    if (!p.WaitForExit(15000)) throw new Exception("Host hung");
    var line = p.StandardOutput.ReadToEnd();
    Console.WriteLine(line);
    return JsonSerializer.Deserialize<JsonElement>(line);
}

void Check(bool ok)
{
    if (!ok) throw new Exception("Unexpected result");
}

if (args is ["--optional", "sill" or "wsl"])
{
    CheckEngine(args[1]);
    return;
}

var bash = Run("cd '中文 [a]' && printf ok; printf err >&2; exit 7");
Check(bash.GetProperty("engine").GetString() == "bash" && bash.GetProperty("stdout").GetString() == "ok"
    && bash.GetProperty("stderr").GetString() == "err" && bash.GetProperty("exitCode").GetInt32() == 7
    && bash.GetProperty("finalCwd").GetString() == child);

foreach (var engine in new[] { "powershell", "pwsh" }) CheckEngine(engine);
if (!args.Contains("--required"))
{
    CheckEngine("sill");
    CheckEngine("wsl");
}

void CheckEngine(string engine)
{
    if (engine == "sill" && Environment.GetEnvironmentVariable("ATLAS_SILL_BASH") == null ||
        engine == "wsl" && Environment.GetEnvironmentVariable("ATLAS_TEST_WSL") != "1")
    {
        Console.WriteLine($"SKIP {engine}");
        return;
    }
    var result = Run(engine is "sill" or "wsl" ? "cd '中文 [a]'; echo 中文; exit 3"
        : "Set-Location -LiteralPath '中文 [a]'; '中文'; exit 3", "--engine", engine);
    Check(result.GetProperty("stdout").GetString()!.Trim() == "中文" &&
        result.GetProperty("exitCode").GetInt32() == 3 &&
        result.GetProperty("finalCwd").GetString()!.EndsWith("中文 [a]"));
}

var limited = Run("printf 123456; printf abcdef >&2; sleep 3", "--maxBytes","4","--timeoutMs","900");
Check(limited.GetProperty("timedOut").GetBoolean() && limited.GetProperty("truncated").GetBoolean()
    && limited.GetProperty("stdout").GetString() == "1234" && limited.GetProperty("stderr").GetString() == "abcd");
var overflow = Run("printf %100000d 1 >&2", "--maxBytes","5");
Check(overflow.GetProperty("stderr").GetString() == "     " && overflow.GetProperty("finalCwd").GetString() == cwd);

using var server = Start("mcp");
void Send(object? id, string method, object parameters)
{
    server.StandardInput.WriteLine(JsonSerializer.Serialize(new { jsonrpc="2.0", id, method, @params=parameters }));
    server.StandardInput.Flush();
}
async Task<JsonElement> Read()
{
    var line = await server.StandardOutput.ReadLineAsync().WaitAsync(TimeSpan.FromSeconds(5));
    Console.WriteLine(line);
    return JsonSerializer.Deserialize<JsonElement>(line!);
}
Send(1,"initialize",new {protocolVersion="2025-06-18"});
Check((await Read()).GetProperty("result").GetProperty("capabilities").TryGetProperty("tools", out _));
Send(2,"tools/list",new {});
Check((await Read()).GetProperty("result").GetProperty("tools")[0].GetProperty("name").GetString()=="run");
Send(3,"tools/call",new {name="run", arguments=new {cwd,command="pwd"}});
Check((await Read()).GetProperty("result").GetProperty("structuredContent").GetProperty("finalCwd").GetString()==cwd);
Send(4,"tools/call",new {name="run", arguments=new {cwd,command="sleep 6 > held"}});
for (int i = 0; i < 100 && !File.Exists(Path.Combine(cwd, "held")); ++i) await Task.Delay(25);
server.StandardInput.WriteLine("""{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":4}}""");
server.StandardInput.Flush();
Check((await Read()).GetProperty("result").GetProperty("structuredContent").GetProperty("cancelled").GetBoolean());
server.StandardInput.Close();
Check(server.WaitForExit(2000));

await Task.Delay(200);
using var held = File.Open(Path.Combine(cwd, "held"), FileMode.Open, FileAccess.ReadWrite, FileShare.None);



var denied = Run("echo x > unexpected","--engine","powershell","--compat","true");
Check(denied.TryGetProperty("error", out _) && !File.Exists(Path.Combine(cwd,"unexpected")));
var safe = Run("pwd","--engine","powershell","--compat","true");
Check(safe.GetProperty("stdout").GetString()!.Trim() == cwd);

foreach (var engine in new[] { "powershell", "pwsh" })
{
    var thrown = Run("Set-Location -LiteralPath '中文 [a]'; throw 'sample'", "--engine", engine, "--maxBytes", "4");
    Check(thrown.GetProperty("exitCode").GetInt32() == 1 && thrown.GetProperty("finalCwd").GetString() == child
        && thrown.GetProperty("stderr").GetString() == "samp" && thrown.GetProperty("truncated").GetBoolean());
    var failed = Run("cmd /c exit 7; Write-Error bad", "--engine", engine);
    Check(failed.GetProperty("exitCode").GetInt32() == 1);
}
