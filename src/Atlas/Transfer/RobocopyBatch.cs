using System.IO;

namespace Atlas;

internal sealed record RobocopyBatch(string Source, string Destination, string[] FileNames)
{
    internal bool Directory => FileNames.Length == 0;
    internal string Label => FileNames.Length switch
    {
        0 => Source,
        1 => Path.Combine(Source, FileNames[0]),
        _ => $"{Source} · {FileNames.Length} 个选定文件（从 {FileNames[0]} 起）"
    };

    internal static List<RobocopyBatch> Create(List<RobocopyRoot> roots, CancellationToken token)
    {
        var batches = new List<RobocopyBatch>();
        // An exact parent spelling keeps case-sensitive NTFS siblings in separate invocations.
        // GroupBy preserves the first parent appearance and the selection order within each group.
        var groups = roots.GroupBy(r => r.Directory ? r.Source + "\0" : Path.GetDirectoryName(r.Source)!,
            StringComparer.Ordinal);
        foreach (var group in groups)
        {
            token.ThrowIfCancellationRequested();
            var first = group.First();
            string from = first.Directory ? first.Source : Path.GetDirectoryName(first.Source)!;
            string to = first.Directory ? first.Target : Path.GetDirectoryName(first.Target)!;
            // Leave headroom under CreateProcessW's 32,767 UTF-16 units. Reserve the executable,
            // log path, fixed switches, separators and quoting even for unusually long temp paths.
            int budget = 24000 - Environment.SystemDirectory.Length - Path.GetTempPath().Length - from.Length - to.Length - 512;
            if (budget < 0) throw new IOException($"来源和目标路径超出单批命令长度：{from}");
            if (first.Directory) { batches.Add(new(from, to, [])); continue; }
            var names = new List<string>();
            // Robocopy folds case in file filters even when NTFS distinguishes the names.
            var filters = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            int length = 0;
            foreach (var file in group)
            {
                token.ThrowIfCancellationRequested();
                string name = Path.GetFileName(file.Source);
                int cost = name.Length + 3; // Two quotes and the argument separator.
                if (cost > budget) throw new IOException($"文件名与目录路径超出单批命令长度：{file.Source}");
                if (names.Count == 256 || length + cost > budget || filters.Contains(name))
                {
                    batches.Add(new(from, to, names.ToArray()));
                    names.Clear();
                    filters.Clear();
                    length = 0;
                }
                filters.Add(name);
                names.Add(name);
                length += cost;
            }
            batches.Add(new(from, to, names.ToArray()));
        }
        return batches;
    }
}
