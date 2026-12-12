using System.Text.Json;

static class Mcp
{
    static readonly object Tool = new
    {
        name = "run",
        description = "Execute once with local user privileges. Specify a Windows drive directory. No sandbox or translation.",
        inputSchema = new
        {
            type = "object", additionalProperties = false, required = new[] { "cwd", "command" },
            properties = new
            {
                cwd = new { type = "string" }, command = new { type = "string" },
                engine = new { type = "string", @enum = new[] { "bash", "powershell", "pwsh", "wsl", "sill" }, @default = "bash" },
                compat = new { type = "boolean", description = "Only pwd or ls on PowerShell" },
                timeoutMs = new { type = "integer", minimum = 1, maximum = 3600000 },
                maxBytes = new { type = "integer", minimum = 1, maximum = 4194304 }
            }
        }
    };

    static void Reply(JsonElement? id, object result) =>
        Console.WriteLine(JsonSerializer.Serialize(new { jsonrpc = "2.0", id, result }));

    static void Error(JsonElement? id, int code, string message) =>
        Console.WriteLine(JsonSerializer.Serialize(new { jsonrpc = "2.0", id, error = new { code, message } }));

    static async Task Call(JsonElement id, JsonElement input, CancellationToken token)
    {
        object result;
        bool isError;
        try
        {
            var run = await Runner.Run(input, token);
            result = run;
            isError = run.exitCode != 0;
        }
        catch (Exception ex)
        {
            result = new { error = ex.Message };
            isError = true;
        }
        Reply(id, new { isError, structuredContent = result,
            content = new[] { new { type = "text", text = JsonSerializer.Serialize(result) } } });
    }

    public static async Task Listen(CancellationToken token)
    {
        using var reader = new StreamReader(Console.OpenStandardInput());
        using var shutdown = CancellationTokenSource.CreateLinkedTokenSource(token);
        Task active = Task.CompletedTask;
        string? activeId = null;
        CancellationTokenSource? pending = null;
        try
        {
            while (await reader.ReadLineAsync().WaitAsync(token) is { } line)
            {
                JsonElement? id = null;
                try
                {
                    var request = JsonSerializer.Deserialize<JsonElement>(line);
                    var method = request.GetProperty("method").GetString();
                    request.TryGetProperty("params", out var p);
                    if (!request.TryGetProperty("id", out var key))
                    {
                        if (method == "notifications/cancelled" && p.GetProperty("requestId").GetRawText() == activeId)
                            pending?.Cancel();
                        continue;
                    }
                    id = key;
                    if (request.GetProperty("jsonrpc").GetString() != "2.0" ||
                        key.ValueKind is not (JsonValueKind.Number or JsonValueKind.String))
                    {
                        Error(null, -32600, "Invalid request");
                        continue;
                    }
                    switch (method)
                    {
                        case "initialize":
                            var version = p.GetProperty("protocolVersion").GetString();
                            Reply(id, new {
                                protocolVersion = version is "2024-11-05" or "2025-03-26" ? version : "2025-06-18",
                                capabilities = new { tools = new { } },
                                serverInfo = new { name = "Atlas.ShellHost", version = "1.0.0" }
                            });
                            break;
                        case "ping": Reply(id, new { }); break;
                        case "tools/list": Reply(id, new { tools = new[] { Tool } }); break;
                        case "tools/call":
                            if (p.GetProperty("name").GetString() != "run")
                                Error(id, -32602, "Unknown tool");
                            else if (!active.IsCompleted)
                                Error(id, -32000, "Shell busy");
                            else
                            {
                                var input = p.GetProperty("arguments");
                                pending?.Dispose();
                                pending = CancellationTokenSource.CreateLinkedTokenSource(shutdown.Token);
                                activeId = key.GetRawText();
                                active = Call(key, input, pending.Token);
                            }
                            break;
                        default: Error(id, -32601, "Unknown method"); break;
                    }
                }
                catch (JsonException) { Error(null, -32700, "Parse error"); }
                catch (Exception ex) when (ex is KeyNotFoundException or InvalidOperationException)
                {
                    Error(id, id == null ? -32600 : -32602, "Invalid request or parameters");
                }
            }
        }
        catch (OperationCanceledException) when (token.IsCancellationRequested) { }
        finally
        {
            shutdown.Cancel();
            await active;
            pending?.Dispose();
        }
    }
}
