using System.ComponentModel;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;

namespace Atlas;

internal sealed record BrowserItem(string Name, string FullPath, bool IsFolder, long Bytes, DateTime Modified)
{
    public string Kind => IsFolder ? "文件夹" : Path.GetExtension(Name).TrimStart('.') is { Length: > 0 } ext
        ? ext.ToUpperInvariant() + " 文件" : "文件";
    public string Size => IsFolder ? "—" : FormatSize(Bytes);
    public string Timestamp => Modified.ToString("yyyy-MM-dd  HH:mm", CultureInfo.InvariantCulture);
    public string Icon => IsFolder ? "\uE8B7" : "\uE7C3";
    public string IconColor => IsFolder ? "#BA7627" : "#517A96";
    public string TileColor => IsFolder ? "#FCF1DD" : "#EAF2F7";

    internal static string FormatSize(long bytes)
    {
        string[] units = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
        int unit = 0;
        double value = bytes;
        while (value >= 1024 && unit < units.Length - 1)
        {
            value /= 1024;
            unit++;
        }
        return $"{value:0.##} {units[unit]}";
    }
}

internal sealed record BrowserListing(List<BrowserItem> Items, int Skipped);

internal static class BrowserFiles
{
    private static readonly Regex ReservedName = new(
        @"^(?:CON|PRN|AUX|NUL|CONIN\$|CONOUT\$|COM[1-9¹²³]|LPT[1-9¹²³])(?: *\.|$)",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant);

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    private static extern bool CreateDirectoryW(string path, IntPtr securityAttributes);

    internal static BrowserListing Read(string directory, bool showHidden, string? revealPath, CancellationToken cancellation)
    {
        var items = new List<BrowserItem>();
        int skipped = 0;
        var options = new EnumerationOptions { IgnoreInaccessible = false, AttributesToSkip = 0 };
        foreach (var entry in new DirectoryInfo(directory).EnumerateFileSystemInfos("*", options))
        {
            cancellation.ThrowIfCancellationRequested();
            try
            {
                if (!showHidden && (entry.Attributes & (FileAttributes.Hidden | FileAttributes.System)) != 0
                    && (revealPath is null || !SamePath(entry.FullName, revealPath))) continue;
                long bytes = entry is FileInfo file ? file.Length : 0;
                items.Add(new(entry.Name, entry.FullName, entry is DirectoryInfo, bytes, entry.LastWriteTime));
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                skipped++;
            }
        }
        return new(items, skipped);
    }

    internal static string ValidChild(string parent, string name)
    {
        if (string.IsNullOrWhiteSpace(name) || name.EndsWith('.') || name.EndsWith(' ')
            || name.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0 || ReservedName.IsMatch(name))
            throw new ArgumentException("请输入有效的 Windows 名称，避开保留名、路径符号和末尾的空格或句点。");
        return Path.Combine(parent, name);
    }

    internal static string CreateFolder(string parent, string name)
    {
        string path = ValidChild(parent, name);
        if (!CreateDirectoryW(path, IntPtr.Zero))
            throw new Win32Exception(Marshal.GetLastWin32Error());
        return path;
    }

    internal static string Rename(BrowserItem item, string name)
    {
        string target = ValidChild(Path.GetDirectoryName(item.FullPath)!, name);
        if (item.Name.Equals(name, StringComparison.Ordinal)) return item.FullPath;
        if (item.IsFolder) Directory.Move(item.FullPath, target);
        else File.Move(item.FullPath, target);
        return target;
    }

    internal static bool SamePath(string a, string b) => string.Equals(
        Path.TrimEndingDirectorySeparator(a), Path.TrimEndingDirectorySeparator(b), StringComparison.OrdinalIgnoreCase);
}
