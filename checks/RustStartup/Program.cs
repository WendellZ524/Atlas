using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text.Json;
using System.Windows.Automation;

// Run from the repository root. The .NET UIA client runs on its own MTA thread.
if (args.Length != 4)
    throw new ArgumentException("Expected: <C# 1.3.1 zip> <Rust zip> <pair count> <output JSON>");
var rounds = int.Parse(args[2]);
if (rounds < 1) throw new ArgumentException("Pair count must be positive.");
var csharpZip = Path.GetFullPath(args[0]);
var rustZip = Path.GetFullPath(args[1]);
var output = Path.GetFullPath(args[3]);
var csharpZipHash = Hash(csharpZip);
const string published = "DFC2ABEE1A1C1DCDA0E7009F754DEBCB254FA84B9B8707727D9560082B82BE7E";
if (csharpZipHash != published) throw new InvalidDataException("C# archive differs from the published 1.3.1 SHA-256.");
var rustZipHash = Hash(rustZip);
var temp = Path.GetFullPath(Path.GetTempPath());
if (!string.Equals(Path.GetPathRoot(temp), @"C:\", StringComparison.OrdinalIgnoreCase))
    throw new IOException("This comparison requires TEMP on C:.");
var dir = Directory.CreateTempSubdirectory("AtlasStartup-").FullName;
const string marker = "0000-atlas-startup-ready.txt";
var fixture = Path.Combine(dir, "fixture");
var csharp = Path.Combine(dir, "Atlas.exe");
var rust = Path.Combine(dir, "atlas-rust.exe");
var runs = new List<Sample>();
try
{
    Extract(csharpZip, "Atlas-win-x64/Atlas.exe", csharp);
    Extract(rustZip, "Atlas-rust-win-x64/atlas-rust.exe", rust);
    Directory.CreateDirectory(fixture);
    File.WriteAllText(Path.Combine(fixture, marker), "ready\n");
    for (int i = 1; i <= 15; i++)
        File.WriteAllText(Path.Combine(fixture, $"{i:D4}-fixture.txt"), $"{i}\n");

    // A shared read-only folder, identical argument and independently started process for every run.
    var markerCondition = new PropertyCondition(AutomationElement.NameProperty, marker);
    var start = DateTimeOffset.UtcNow;
    for (int round = 0; round <= rounds; round++)
    {
        // Round zero warms both applications and the observer and is retained only for transparency.
        var first = round == 0 || round % 2 == 1 ? csharp : rust;
        var second = first == csharp ? rust : csharp;
        foreach (var exe in new[] { first, second })
        {
            var sample = Observe(exe, exe == csharp ? "C#" : "Rust", round, fixture, markerCondition);
            runs.Add(sample);
            Console.WriteLine($"{round} {sample.Product} {sample.VisibleMs:F2} / {sample.RowReadyMs:F2} ms");
        }
    }

    var report = new
    {
        startedUtc = start,
        endedUtc = DateTimeOffset.UtcNow,
        os = RuntimeInformation.OSDescription,
        architecture = RuntimeInformation.OSArchitecture.ToString(),
        cache = "One discarded warm-up per product. OS cache available. Fresh process each launch.",
        marker, files = 16, rounds,
        csharpZipSha256 = csharpZipHash, rustZipSha256 = rustZipHash,
        csharpExeSha256 = Hash(csharp), rustExeSha256 = Hash(rust),
        runs
    };
    File.WriteAllText(output, JsonSerializer.Serialize(report, new JsonSerializerOptions
    {
        WriteIndented = true, PropertyNamingPolicy = JsonNamingPolicy.CamelCase
    }) + "\n");
}
finally
{
    // Only remove the known files created above. Fail closed if anything else appeared.
    if (Directory.Exists(fixture))
    {
        File.Delete(Path.Combine(fixture, marker));
        for (int i = 1; i <= 15; i++) File.Delete(Path.Combine(fixture, $"{i:D4}-fixture.txt"));
        Directory.Delete(fixture);
    }
    File.Delete(csharp);
    File.Delete(rust);
    Directory.Delete(dir);
}

static string Hash(string file)
{
    using var input = File.OpenRead(file);
    return Convert.ToHexString(SHA256.HashData(input));
}

static void Extract(string archive, string entry, string path)
{
    using var zip = ZipFile.OpenRead(archive);
    (zip.GetEntry(entry) ?? throw new InvalidDataException(entry)).ExtractToFile(path);
}

static Sample Observe(string exe, string product, int round, string fixture, Condition condition)
{
    var psi = new ProcessStartInfo(exe) { UseShellExecute = false, WorkingDirectory = fixture };
    psi.ArgumentList.Add(fixture);
    var clock = Stopwatch.StartNew();
    using var app = Process.Start(psi) ?? throw new IOException("Process did not start.");
    double? visible = null;
    try
    {
        while (clock.Elapsed < TimeSpan.FromSeconds(30))
        {
            app.Refresh();
            if (app.HasExited) throw new IOException($"{product} exited with {app.ExitCode}.");
            var hwnd = app.MainWindowHandle;
            if (hwnd != IntPtr.Zero && Native.IsWindowVisible(hwnd))
            {
                visible ??= clock.Elapsed.TotalMilliseconds;
                try
                {
                    var window = AutomationElement.FromHandle(hwnd);
                    var row = window.FindFirst(TreeScope.Descendants, condition);
                    if (row != null && !row.Current.IsOffscreen && !row.Current.BoundingRectangle.IsEmpty)
                    {
                        var ready = clock.Elapsed.TotalMilliseconds;
                        app.Refresh();
                        return new Sample(round, product, visible.Value, ready, app.PeakWorkingSet64);
                    }
                }
                catch (ElementNotAvailableException) { } // Window/provider may still be initializing.
            }
            Thread.Sleep(5);
        }
        throw new TimeoutException($"{product} failed to expose a visible fixture row within 30 seconds.");
    }
    finally
    {
        if (!app.HasExited && (!app.CloseMainWindow() || !app.WaitForExit(3000)))
        {
            app.Kill();
            app.WaitForExit();
        }
    }
}

record Sample(int Round, string Product, double VisibleMs, double RowReadyMs, long PeakWorkingSetBytes);

static class Native
{
    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool IsWindowVisible(IntPtr hwnd);
}
