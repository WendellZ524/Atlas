using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Security.Cryptography;

public static class MediaCopyBenchmark
{
    public static void Fixture(string root, string dataset)
    {
        Directory.CreateDirectory(root);
        var random = new Random(1729);
        int bulkMiB = dataset == "mixed" ? 128 : dataset == "large" ? 512 : 0;
        if (bulkMiB > 0)
        {
            byte[] block = new byte[1024 * 1024];
            using (var output = File.Create(Path.Combine(root, "\u5f71\u50cf \u6837\u672c.bin")))
            {
                for (int i = 0; i < bulkMiB; i++)
                {
                    random.NextBytes(block);
                    output.Write(block, 0, block.Length);
                }
            }
        }

        if (dataset == "large") return;
        int groups = dataset == "mixed" ? 8 : 48;
        int size = dataset == "mixed" ? 8192 : 4096;
        byte[] small = new byte[size];
        for (int group = 0; group < groups; group++)
        {
            string name = string.Format("\u8d44\u6599-{0:D2}", group);
            string directory = Directory.CreateDirectory(Path.Combine(root, name)).FullName;
            for (int file = 0; file < 64; file++)
            {
                random.NextBytes(small);
                File.WriteAllBytes(Path.Combine(directory, string.Format("\u8d44\u6599 {0:D2}.dat", file)), small);
            }
        }
        if (dataset == "small") Directory.CreateDirectory(Path.Combine(root, "\u7a7a\u76ee\u5f55"));
    }

    public static string[] Manifest(string root)
    {
        var rows = new List<string>();
        foreach (var dir in Directory.EnumerateDirectories(root, "*", SearchOption.AllDirectories))
            rows.Add("D|" + dir.Substring(root.Length + 1));

        using (var sha = SHA256.Create())
        {
            foreach (var path in Directory.EnumerateFiles(root, "*", SearchOption.AllDirectories))
            {
                using (var input = File.OpenRead(path))
                {
                    string digest = BitConverter.ToString(sha.ComputeHash(input)).Replace("-", "");
                    rows.Add("F|" + path.Substring(root.Length + 1) + "|" + input.Length + "|" + digest);
                }
            }
        }
        rows.Sort(StringComparer.Ordinal);
        return rows.ToArray();
    }

    public static bool Verify(string root, string[] expected)
    {
        return expected.SequenceEqual(Manifest(root), StringComparer.Ordinal);
    }

    public static double[] Copy(string work, string engine, string executable, string source, string destination)
    {
        var info = new ProcessStartInfo(executable)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            WorkingDirectory = work,
            RedirectStandardOutput = true,
            RedirectStandardError = true
        };
        string[] arguments = engine == "F"
            ? new[] { "/ini=atlas-bench.ini", "/cmd=diff", "/verify=FALSE", "/no_ui", "/balloon=FALSE",
                "/log=FALSE", "/filelog=FALSE", "/postproc=FALSE", source, "/to=" + destination }
            : new[] { source, destination, "/E", "/MT:8", "/R:0", "/W:0", "/NJH", "/NJS", "/NFL", "/NDL", "/NP" };
        // This also works on Windows PowerShell 5.1. Generated paths contain no quotes
        // or trailing separators, including when the fixture parent contains spaces.
        info.Arguments = string.Join(" ", arguments.Select(arg => "\"" + arg + "\""));
        var elapsed = Stopwatch.StartNew();
        using (var process = Process.Start(info))
        {
            var stdout = process.StandardOutput.ReadToEndAsync();
            var stderr = process.StandardError.ReadToEndAsync();
            if (!process.WaitForExit(30 * 60 * 1000))
            {
                process.Kill();
                process.WaitForExit();
                throw new TimeoutException("Copy exceeded 30 minutes.");
            }
            elapsed.Stop();
            string output = stdout.GetAwaiter().GetResult() + "\n" + stderr.GetAwaiter().GetResult();
            int code = process.ExitCode;
            if ((engine == "F" && code != 0) || (engine == "R" && code != 1))
                throw new IOException(engine + " exited " + code + " " + output);
            return new[] { elapsed.Elapsed.TotalMilliseconds, (double)code };
        }
    }
}
