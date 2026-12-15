using System.IO;
using System.Diagnostics;

// Every fixture entry is a real, empty file. Seeding and verifying are outside launch timing.
static class Fixtures
{
    public const string Marker = "00000-AtlasFirst-首行.txt";
    public static readonly int[] Sizes = [16, 100_000];

    static string Name(int i, int size) => i == 0 ? Marker :
        i == size - 1 ? $"{i:D5}-AtlasLast-末行.txt" : $"{i:D5}-Sample-数据.txt";

    public static string Require(string root, int size)
    {
        var path = Path.Combine(root, "fixtures", size.ToString());
        Directory.CreateDirectory(path);
        var seen = new HashSet<string>(StringComparer.Ordinal);
        foreach (var file in new DirectoryInfo(path).EnumerateFileSystemInfos())
        {
            if (file is not FileInfo { Length: 0 } || file.Attributes.HasFlag(FileAttributes.ReparsePoint))
                throw new InvalidDataException($"Unexpected fixture entry: {file.Name}");
            seen.Add(file.Name);
        }
        if (seen.Count == 0)
        {
            var clock = Stopwatch.StartNew();
            Parallel.For(0, size, new ParallelOptions { MaxDegreeOfParallelism = 4 }, i =>
            {
                using var file = File.Open(Path.Combine(path, Name(i, size)), FileMode.CreateNew);
            });
            Console.WriteLine($"Seeded {size} zero-byte files in {clock.Elapsed.TotalSeconds:F2} s at {path}");
        }
        else if (seen.Count != size || !Enumerable.Range(0, size).All(i => seen.Contains(Name(i, size))))
            throw new InvalidDataException($"Unexpected names or partial fixture in {path}. Use a new output directory.");
        return path;
    }
}
