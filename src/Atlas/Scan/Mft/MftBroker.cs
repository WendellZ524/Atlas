using System.Diagnostics;
using System.ComponentModel;
using System.Globalization;
using System.IO;
using System.Security.Principal;

namespace Atlas.Scan;

internal static class MftBroker
{
    internal static async Task<MftSnapshot> ScanAsync(char drive, CancellationToken token, IProgress<MftReadProgress>? progress = null)
    {
        drive = char.ToUpperInvariant(drive);
        token.ThrowIfCancellationRequested();
        CheckVolume(drive);
        if (IsAdministrator())
            return await Task.Run(() => MftTree.Scan(drive, token, progress), token).ConfigureAwait(false);
        if (!MftPeer.HasLinkedAdministrator())
            throw new UnauthorizedAccessException("当前账户没有可提升的管理员令牌。可在管理员账户中启动 Atlas 使用 MFT 整卷扫描。");
        return await MftPipe.FetchAsync(drive, nonce => Launch(drive, nonce), true,
            records => MftTree.Build(drive, records, token, progress), token).ConfigureAwait(false);
    }

    // Run from OnStartup before creating the normal window. Every --mft-worker
    // invocation is terminal, including malformed or unauthorized invocations.
    internal static async Task<int> RunWorkerAsync(string[] args)
    {
        if (!ParseWorker(args, out char drive, out string nonce, out int parentPid) || !IsAdministrator()) return 2;
        try
        {
            return await MftPipe.ServeAsync(drive, nonce, parentPid, (visit, token) =>
            {
                CheckVolume(drive);
                MftReader.Read(drive, visit, token);
            }).ConfigureAwait(false);
        }
        catch (UnauthorizedAccessException) { return 5; }
        catch (Exception ex) when (ex is not OutOfMemoryException) { return 3; }
    }

    internal static bool ParseWorker(string[] args, out char drive, out string nonce, out int parentPid)
    {
        drive = default;
        nonce = string.Empty;
        parentPid = 0;
        if (args.Length != 4 || args[0] != "--mft-worker" || args[1].Length != 1 ||
            args[1][0] is < 'A' or > 'Z' || !Guid.TryParseExact(args[2], "N", out var id) ||
            id.ToString("N") != args[2] || !int.TryParse(args[3], NumberStyles.None, CultureInfo.InvariantCulture, out parentPid) ||
            parentPid <= 0 || parentPid == Environment.ProcessId) return false;
        drive = args[1][0];
        nonce = args[2];
        return true;
    }

    private static Process Launch(char drive, string nonce)
    {
        string? executable = Environment.ProcessPath;
        if (executable is null || !Path.IsPathFullyQualified(executable) ||
            !".exe".Equals(Path.GetExtension(executable), StringComparison.OrdinalIgnoreCase) ||
            Path.GetFileNameWithoutExtension(executable).Equals("dotnet", StringComparison.OrdinalIgnoreCase))
            throw new IOException("请从 Atlas.exe 启动程序以使用整卷扫描。");
        var info = new ProcessStartInfo(executable)
        {
            UseShellExecute = true,
            Verb = "runas",
            WorkingDirectory = Path.GetDirectoryName(executable)!,
            WindowStyle = ProcessWindowStyle.Hidden
        };
        info.ArgumentList.Add("--mft-worker");
        info.ArgumentList.Add(drive.ToString());
        info.ArgumentList.Add(nonce);
        info.ArgumentList.Add(Environment.ProcessId.ToString(CultureInfo.InvariantCulture));
        // Preserve Win32 error 1223 for the ordinary UI's consent-declined fallback.
        try { return Process.Start(info) ?? throw new IOException("Windows 未启动整卷扫描进程。"); }
        catch (Win32Exception ex) when (ex.NativeErrorCode != 1223)
        { throw new Win32Exception(ex.NativeErrorCode, $"启动整卷扫描进程失败（Windows {ex.NativeErrorCode}）· {ex.Message}"); }
    }

    private static bool IsAdministrator()
    {
        using var identity = WindowsIdentity.GetCurrent();
        return new WindowsPrincipal(identity).IsInRole(WindowsBuiltInRole.Administrator);
    }

    private static void CheckVolume(char drive)
    {
        if (drive is < 'A' or > 'Z' || MftVolume.EligibleDrive($"{drive}:\\") != drive)
            throw new IOException("整卷扫描只支持本地 NTFS 卷根目录。");
    }
}
