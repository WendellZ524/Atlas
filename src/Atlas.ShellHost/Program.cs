using System.Text;
using System.Text.Json;

Console.OutputEncoding = new UTF8Encoding(false);
Console.InputEncoding = new UTF8Encoding(false);
using var stop = new CancellationTokenSource();
Console.CancelKeyPress += (_, e) => { e.Cancel = true; stop.Cancel(); };
if (args is ["mcp"])
{
    await Mcp.Listen(stop.Token);
    return 0;
}
try
{
    if (args.FirstOrDefault() != "run" || args.Length % 2 != 1)
        throw new ArgumentException("Expected run --cwd DIR --command TEXT or mcp");
    var options = new Dictionary<string, object>();
    for (int i = 1; i < args.Length; i += 2)
    {
        if (!args[i].StartsWith("--")) throw new ArgumentException("Expected --option");
        var name = args[i][2..];
        options.Add(name, name is "maxBytes" or "timeoutMs" ? int.Parse(args[i+1]) :
            name == "compat" ? bool.Parse(args[i+1]) : args[i+1]);
    }
    var result = await Runner.Run(JsonSerializer.SerializeToElement(options), stop.Token);
    Console.WriteLine(JsonSerializer.Serialize(result));
    return result.exitCode ?? 1;
}
catch (Exception ex)
{
    Console.WriteLine(JsonSerializer.Serialize(new { error = ex.Message }));
    return 1;
}
