using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Text;
using System.Text.Json;
using Atlas.Storage;

namespace Atlas;

internal sealed record PhysicalMember(string Model, string Bus, string Media, long Rpm)
{
    public string Kind => Media switch
    {
        "SSD" => "SSD", "HDD" => "HDD", "SCM" => "SCM",
        _ when Rpm > 0 => "HDD",
        _ => "未知"
    };
    public string Description => $"{Model} · {Bus} · {Kind}" +
        (Rpm is > 0 and < uint.MaxValue ? $" · {Rpm:N0} RPM" : "");
}

internal sealed record StorageVolume(string Letter, string Label, string FileSystem, long Size, long Free,
    int? DiskNumber, int? Partition, string Model, string Bus, PhysicalMember[] Members)
{
    public BridgeDiskIdentity? Bridge { get; init; }
    public string Root => Letter + @":\";
    public string Caption => string.IsNullOrWhiteSpace(Label) ? Letter + ":" : $"{Letter}:　{Label}";
    public string DeviceModel => Bridge?.Model ?? (Model.Length > 0 ? Model : "—");
    public string Connection => Bus.Length > 0 ? Bus : "—";
    public string Medium => Size == 0 ? "无可用卷" : Bus == "Spaces" ? "存储空间" :
        Bridge?.Media ?? (Members.Length == 1 ? Members[0].Kind : "未知");
    public string MediaSource => Bridge != null ? "ATA IDENTIFY" : Bus == "Spaces" ? "Storage Spaces" :
        Medium is "SSD" or "HDD" or "SCM" ? "Windows Storage" : "unknown";
    public string Capacity => Size == 0 ? "—" : Format(Size);
    public string Available => Size == 0 ? "—" : Format(Free);
    public string Mapping => DiskNumber is null ? "Windows 未报告物理映射" : $"磁盘 {DiskNumber} · 分区 {Partition}";
    public string DeviceDetails
    {
        get
        {
            if (Size == 0) return "此盘符当前没有可读取的卷。";
            if (Bridge is { } device)
                return $"盘芯　{device.Model} · {device.Media}" +
                    (device.Rpm > 0 ? $" · {device.Rpm:N0} RPM" : "") +
                    $"\nUSB 转接设备　{Model}　·　盘芯信息来自 ATA 设备识别";
            if (Members.Length > 0 && (Bus == "Spaces" || Members.Any(m => m.Kind != "未知")))
                return "物理设备　" + string.Join("\n　　　　　", Members.Select(member => member.Description));
            if (Bus == "USB") return $"Windows 报告的 USB 设备为 {DeviceModel}。连接器未提供可确认的底层介质类型。";
            return "存储驱动未提供可确认的底层介质类型。";
        }
    }
    private static string Format(long bytes) => (double)bytes switch
    {
        >= 1099511627776 => $"{bytes / 1099511627776d:0.##} TiB",
        >= 1073741824 => $"{bytes / 1073741824d:0.##} GiB",
        _ => $"{bytes / 1048576d:0.##} MiB"
    };
}

internal sealed record InventoryResult(StorageVolume[] Volumes, string? Notice);

internal static class DiskInventory
{
    public static async Task<InventoryResult> ReadAsync()
    {
        try
        {
            var basePath = Path.Combine(Environment.SystemDirectory, "WindowsPowerShell", "v1.0");
            var info = new ProcessStartInfo(Path.Combine(basePath, "powershell.exe"))
            {
                UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = Environment.SystemDirectory,
                RedirectStandardOutput = true, RedirectStandardError = true, StandardOutputEncoding = Encoding.UTF8
            };
            info.Environment["PSModulePath"] = Path.Combine(basePath, "Modules");
            using var resource = typeof(DiskInventory).Assembly.GetManifestResourceStream("Atlas.ReadVolumes.ps1")
                ?? throw new IOException("找不到存储查询资源。");
            using var reader = new StreamReader(resource);
            foreach (var argument in new[] { "-NoLogo", "-NoProfile", "-NonInteractive", "-Command", reader.ReadToEnd() })
                info.ArgumentList.Add(argument);
            using var process = Process.Start(info) ?? throw new IOException("无法启动 Windows 存储查询。");
            var output = process.StandardOutput.ReadToEndAsync();
            var errors = process.StandardError.ReadToEndAsync();
            using var timer = new CancellationTokenSource(TimeSpan.FromSeconds(25));
            try { await process.WaitForExitAsync(timer.Token).ConfigureAwait(false); }
            catch (OperationCanceledException)
            {
                if (!process.HasExited) process.Kill(entireProcessTree: true);
                await process.WaitForExitAsync().ConfigureAwait(false);
                throw new IOException("Windows 存储查询超时。");
            }
            var json = await output.ConfigureAwait(false);
            var error = await errors.ConfigureAwait(false);
            if (process.ExitCode != 0) throw new IOException(error.Split('\n').FirstOrDefault()?.Trim() ?? "存储查询失败。");
            var volumes = JsonSerializer.Deserialize<StorageVolume[]>(json) ?? [];
            for (int i = 0; i < volumes.Length; i++)
            {
                var volume = volumes[i];
                if (volume.Size > 0 && volume.Bus == "USB" && volume.Medium == "未知" && volume.DiskNumber is int number)
                    volumes[i] = volume with { Bridge = await Task.Run(() => BridgeIdentity.TryRead(volume.Root, number)).ConfigureAwait(false) };
            }
            return new(volumes.OrderBy(volume => volume.Letter, StringComparer.OrdinalIgnoreCase).ToArray(), null);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or Win32Exception or JsonException)
        {
            // Retain basic volume info if Storage cmdlets or their provider are unavailable.
            var volumes = await Task.Run(() => DriveInfo.GetDrives().Select(BasicVolume).ToArray()).ConfigureAwait(false);
            return new(volumes, $"仅显示基本卷信息 · {ex.Message}");
        }
    }

    private static StorageVolume BasicVolume(DriveInfo drive)
    {
        try
        {
            if (drive.DriveType != DriveType.Network && drive.IsReady)
                return new(drive.Name[..1], drive.VolumeLabel, drive.DriveFormat, drive.TotalSize, drive.TotalFreeSpace,
                    null, null, "", "", []);
        }
        catch (IOException) { }
        catch (UnauthorizedAccessException) { }
        return new(drive.Name[..1], "", "", 0, 0, null, null, "", "", []);
    }
}
