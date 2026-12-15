using System.IO;
using System.Drawing;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text.Json;

if (args.Length < 2) throw new ArgumentException("seed|run <workdir> [rounds report.json product exe x y keys|uia|none ...]");
string root = Path.GetFullPath(args[1]);

if (args[0] == "seed")
{
    foreach (int size in Fixtures.Sizes) Fixtures.Require(root, size);
    return;
}
if (args[0] != "run" || args.Length < 9 || (args.Length - 4) % 5 != 0) throw new ArgumentException("Expected product groups of five.");
int rounds = int.Parse(args[2]);
if (Path.GetFileName(args[3]) != args[3] || Path.GetExtension(args[3]) != ".json")
    throw new ArgumentException("Report must be a JSON filename inside the work directory.");
var output = Path.Combine(root, args[3]);
if (rounds < 1 || File.Exists(output)) throw new ArgumentException("Use positive rounds and a new output path.");
var products = new List<Product>();
for (int i = 4; i < args.Length; i += 5)
{
    if (args[i + 4] is not ("keys" or "uia" or "none")) throw new ArgumentException("Paging method: keys | uia | none.");
    if (!args[i].All(char.IsAsciiLetterOrDigit) || products.Any(p => p.Name == args[i]))
        throw new ArgumentException("Use unique alphanumeric product names.");
    if (int.Parse(args[i + 2]) < 0 || int.Parse(args[i + 3]) < 0)
        throw new ArgumentException("Crop coordinates must be nonnegative.");
    string exe = Path.GetFullPath(args[i + 1]);
    using var file = File.OpenRead(exe);
    products.Add(new Product(args[i], exe, Convert.ToHexString(SHA256.HashData(file)), FileVersionInfo.GetVersionInfo(exe).ProductVersion,
        new Rectangle(int.Parse(args[i + 2]), int.Parse(args[i + 3]), 168, 24), args[i + 4]));
}
var folder = Path.Combine(root, Path.GetFileNameWithoutExtension(output));
if (Directory.Exists(folder)) throw new IOException($"Artifact folder already exists: {folder}");
var folders = Fixtures.Sizes.ToDictionary(n => n, n => Fixtures.Require(root, n));
Directory.CreateDirectory(folder);
var runs = new List<Sample>();
var failures = new List<string>();
var started = DateTimeOffset.UtcNow;
RowProbe.SetProcessDpiAwarenessContext(-4);
RowProbe.timeBeginPeriod(1);
try
{
    var templates = new Dictionary<Product, byte[]>();
    foreach (var (size, path) in folders)
    {
        var nextPages = new Dictionary<Product, byte[]>();
        for (int round = 0; round <= rounds; round++)
            foreach (var product in round > 0 && round % 2 == 0 ? products.AsEnumerable().Reverse() : products)
            {
                string label = $"{size}-{round}-{product.Name}";
                Console.WriteLine("Running " + label);
                try
                {
                    var sample = Run(product, size, path, round, templates, nextPages, Path.Combine(folder, label));
                    runs.Add(sample);
                    if (sample.PageError is not null)
                    {
                        failures.Add(label + " " + sample.PageError);
                        Console.Error.WriteLine(sample.PageError);
                        Environment.ExitCode = 1;
                    }
                    Console.WriteLine($"  row {sample.RowMs:F1} ms, private {sample.PrivateBytes / 1048576d:F1} MiB, WS {sample.WorkingSet / 1048576d:F1} MiB, page [{string.Join(", ", sample.PageMs.Select(t => t.ToString("F1")))}]");
                }
                catch (Exception error)
                {
                    failures.Add(label + " " + error.Message);
                    throw;
                }
                finally
                {
                    var report = new
                    {
                        startedUtc = started,
                        updatedUtc = DateTimeOffset.UtcNow,
                        os = RuntimeInformation.OSDescription,
                        rounds,
                        products = products.Select(p => new { p.Name, p.Exe, p.Sha256, p.Version, p.PagingMethod, crop = new { p.Crop.X, p.Crop.Y, p.Crop.Width, p.Crop.Height } }),
                        fixtures = folders,
                        marker = Fixtures.Marker,
                        cache = "One unscored calibration per product and size, no cache purge, fresh process each run.",
                        method = "QPC launch to first Windows.Graphics.Capture filename patch with normalized correlation >=0.95 to the calibrated patch. Poll every 4 ms plus capture. Process memory 750 ms later. Alternating page down/up via the indicated input path on the large directory only.",
                        runs,
                        failures
                    };
                    File.WriteAllText(output, JsonSerializer.Serialize(report, new JsonSerializerOptions { WriteIndented = true, PropertyNamingPolicy = JsonNamingPolicy.CamelCase }) + "\n");
                }
                Thread.Sleep(160);
            }
    }
}
finally { RowProbe.timeEndPeriod(1); }

static Sample Run(Product product, int size, string path, int round, Dictionary<Product, byte[]> templates, Dictionary<Product, byte[]> nextPages, string prefix)
{
    using var patch = new RowProbe(product.Crop);
    var psi = new ProcessStartInfo(product.Exe) { UseShellExecute = false, WorkingDirectory = path };
    psi.ArgumentList.Add(path);
    var clock = Stopwatch.StartNew();
    using var process = Process.Start(psi) ?? throw new IOException("No process.");
    try
    {
        nint hwnd;
        do
        {
            if (process.HasExited) throw new IOException("Process exited before showing window: " + process.ExitCode);
            if (clock.ElapsedMilliseconds > 15000) throw new TimeoutException("No visible window.");
            Thread.Sleep(4);
            process.Refresh();
            hwnd = process.MainWindowHandle;
        } while (!RowProbe.Visible(hwnd));
        double visible = clock.Elapsed.TotalMilliseconds, previous = visible;
        bool calibration = round == 0;
        if (calibration)
        {
            Thread.Sleep(size == 16 ? 1800 : 4000);
            patch.Read(hwnd);
            Thread.Sleep(250);
            var frame = patch.Read(hwnd);
            patch.Save(prefix + "-template.png");
            if (RowProbe.Similarity(frame, frame) < 0.95) throw new Exception("Blank calibration.");
            if (templates.TryGetValue(product, out var other) && RowProbe.Similarity(frame, other) < .95)
                throw new InvalidDataException("First row differs between the two fixtures.");
            templates[product] = frame;
        }
        double similarity = 0;
        var reference = templates[product];
        int polls = 0;
        double? firstFrame = null;
        while (clock.ElapsedMilliseconds < 20000)
        {
            var image = patch.Read(hwnd);
            if (!calibration && patch.Fresh) firstFrame ??= clock.Elapsed.TotalMilliseconds;
            polls++;
            similarity = RowProbe.Similarity(reference, image);
            if (similarity >= 0.95) break;
            previous = clock.Elapsed.TotalMilliseconds;
            Thread.Sleep(4);
        }
        double? ready = calibration ? null : clock.Elapsed.TotalMilliseconds;
        if (similarity < 0.95) throw new TimeoutException($"No filename match ({similarity}).");

        Thread.Sleep(750);
        process.Refresh();
        long ws = process.WorkingSet64, priv = process.PrivateMemorySize64, peak = process.PeakWorkingSet64;
        patch.Save(prefix + "-matched.png");
        var steps = new List<double>();
        string? pageError = null;
        if (size > 16 && product.PagingMethod != "none")
            try
            {
                var send = Paging.Sender(hwnd, product.PagingMethod);
                for (int step = 0; step < 6; step++)
                {
                    bool down = step % 2 == 0;
                    var timer = Stopwatch.StartNew();
                    send(down);
                    do
                    {
                        var current = patch.Read(hwnd);
                        var target = down ? nextPages.GetValueOrDefault(product) : reference;
                        var score = RowProbe.Similarity(target ?? reference, current);
                        if (target is null ? score > -1 && score < .80 : score >= .95)
                        {
                            steps.Add(timer.Elapsed.TotalMilliseconds);
                            break;
                        }
                        if (timer.ElapsedMilliseconds > 1500) throw new TimeoutException($"No page response, step {step}, score {score}.");
                        Thread.Sleep(4);
                    } while (true);
                    Thread.Sleep(160);
                    if (calibration && step < 2)
                    {
                        var frame = patch.Read(hwnd);
                        patch.Save(prefix + $"-step{step}.png");
                        if (down)
                        {
                            double score = RowProbe.Similarity(reference, frame);
                            if (score <= -1 || score >= .80) throw new InvalidDataException("Page down was blank or unchanged.");
                            nextPages[product] = frame;
                        }
                    }
                }
            }
            catch (Exception ex) { pageError = ex.Message; }
        return new(product.Name, size, round, visible, firstFrame, ready, calibration ? null : previous, polls, similarity, ws, priv, peak, steps, pageError);
    }
    finally
    {
        if (!process.HasExited && (!process.CloseMainWindow() || !process.WaitForExit(4000)))
        {
            process.Kill();
            process.WaitForExit();
        }
    }
}

record Product(string Name, string Exe, string Sha256, string? Version, Rectangle Crop, string PagingMethod);
record Sample(string Product, int Size, int Round, double VisibleMs, double? FirstFrameMs, double? RowMs, double? PriorPollMs, int Polls, double Similarity, long WorkingSet, long PrivateBytes, long PeakWorkingSet, List<double> PageMs, string? PageError);
