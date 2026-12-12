using System.IO;

namespace Atlas;

internal sealed class ShellPreference(string path)
{
    internal static readonly ShellPreference Current = new(Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Atlas", "terminal.txt"));

    internal string? Read(IReadOnlyList<string> available)
    {
        try
        {
            string saved = File.ReadAllText(path).Trim();
            if (available.Contains(saved)) return saved;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
        return available.FirstOrDefault();
    }

    internal void Save(string engine)
    {
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        File.WriteAllText(path, engine);
    }
}
