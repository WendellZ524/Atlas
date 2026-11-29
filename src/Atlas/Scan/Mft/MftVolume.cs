using System.IO;
using System.Runtime.InteropServices;
using System.Text;

namespace Atlas.Scan;

internal sealed record MftSnapshot(SpaceResult Result, long Files, long Directories, long Skipped, long Omitted);
internal readonly record struct MftReadProgress(long Records, bool BuildingTree);

internal static class MftVolume
{
    internal static char? EligibleDrive(string path)
    {
        string candidate = path.Replace('/', '\\');
        if (candidate.StartsWith(@"\\?\", StringComparison.Ordinal)) candidate = candidate[4..];
        if (candidate.Length < 3 || !char.IsAsciiLetter(candidate[0]) || candidate[1] != ':' ||
            candidate.AsSpan(2).IndexOfAnyExcept('\\') >= 0) return null;
        char letter = char.ToUpperInvariant(candidate[0]);
        string root = $"{letter}:\\";
        try
        {
            var drive = new DriveInfo(root);
            if (drive.DriveType is not (DriveType.Fixed or DriveType.Removable)) return null;
            // SUBST can give a subfolder its own drive letter. Its underlying volume includes
            // paths outside the user's selection, so do not use a raw-volume scan for it.
            var target = new StringBuilder(1024);
            if (QueryDosDeviceW(root[..2], target, target.Capacity) == 0 ||
                !target.ToString().StartsWith(@"\Device\", StringComparison.OrdinalIgnoreCase)) return null;
            return drive.IsReady && drive.DriveFormat.Equals("NTFS", StringComparison.OrdinalIgnoreCase) ? letter : null;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            return null;
        }
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern uint QueryDosDeviceW(string device, StringBuilder target, int chars);
}
