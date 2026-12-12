using System.IO;

namespace Atlas;

internal static class ShellPath
{
    internal static bool IsLocal(string path)
    {
        if (path.Length < 3 || !char.IsAsciiLetter(path[0]) || path[1..3] != @":\") return false;
        try { return new DriveInfo(path[..3]).DriveType is DriveType.Fixed or DriveType.Removable or DriveType.Ram; }
        catch (IOException) { return false; }
    }
}
