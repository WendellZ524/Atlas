using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading.Tasks;

public static class RenameProbe
{
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, ExactSpelling=true, SetLastError=true)]
    static extern bool MoveFileExW(string from, string to, uint flags);

    // Only the location of the staging file changes. All setup and content checks
    // are outside the interval. Eight batches of 64 files follow the copy fixture.
    public static double Run(string root, string layout)
    {
        const int count = 512, batch = 64;
        var sources = new string[count];
        var targets = new string[count];
        var data = new byte[8192];
        new Random(1729).NextBytes(data);
        for (int i = 0; i < count; i++)
        {
            string dest = Path.Combine(root, "group-" + i / batch);
            string stage = layout switch {
                "sibling" => dest,
                "shared" => Path.Combine(dest, "stage"),
                "per-file" => Path.Combine(dest, "stage-" + i),
                _ => throw new ArgumentException(layout)
            };
            Directory.CreateDirectory(stage);
            sources[i] = Path.Combine(stage, "entry-" + i + ".partial");
            targets[i] = Path.Combine(dest, "entry-" + i + ".dat");
            File.WriteAllBytes(sources[i], data);
        }
        var threads = new ParallelOptions { MaxDegreeOfParallelism = 4 };
        var clock = Stopwatch.StartNew();
        for (int start = 0; start < count; start += batch)
            Parallel.For(start, start + batch, threads, i => {
                if (!MoveFileExW(@"\\?\" + sources[i], @"\\?\" + targets[i], 0))
                    throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
            });
        clock.Stop();
        for (int i = 0; i < count; i++)
            if (File.Exists(sources[i]) || !File.ReadAllBytes(targets[i]).SequenceEqual(data))
                throw new IOException("Rename or content check failed");
        return clock.Elapsed.TotalMilliseconds;
    }
}
