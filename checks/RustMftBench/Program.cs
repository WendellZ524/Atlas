using System.Diagnostics;
using System.Text.Json;
using Atlas.Scan;

// The same entry point services the same-executable, UAC-approved worker as Atlas 1.3.1.
if (args.Length > 0 && args[0] == "--mft-worker")
    return await MftBroker.RunWorkerAsync(args);
if (args is not ["mft", var path] || MftVolume.EligibleDrive(path) is not char drive)
    return 2;
using var process = Process.GetCurrentProcess();
var clock = Stopwatch.StartNew();
var result = await MftBroker.ScanAsync(drive, CancellationToken.None);
int rootEntries = result.Result.Root.Children.Length;
clock.Stop();
process.Refresh();
Console.WriteLine(JsonSerializer.Serialize(new {
    ms = clock.Elapsed.TotalMilliseconds,
    peak = process.PeakWorkingSet64,
    files = result.Files,
    directories = result.Directories,
    bytes = result.Result.Root.Bytes,
    skipped = result.Skipped,
    errors = result.Omitted,
    topEntries = result.Result.Largest.Length,
    rootEntries
}));
return 0;
