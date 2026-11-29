using System.Buffers.Binary;
using System.IO;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace Atlas.Scan;

internal static class DirectoryReader
{
    // FILE_DIRECTORY_INFORMATION stores variable-length UTF-16 names back to back. There is
    // one 64 KiB buffer per worker, including when a scan contains millions of files.
    internal const int BufferSize = 64 * 1024;
    private const int DirectoryInformation = 1, FullDirectoryInformation = 2, BothDirectoryInformation = 3;
    private const int NoMoreFiles = unchecked((int)0x80000006);
    private const int BufferOverflow = unchecked((int)0x80000005);

    internal static SafeFileHandle OpenDirectory(string path)
    {
        const uint listAndReadAttributes = 0x81, shareReadWrite = 3, openExisting = 3;
        const uint backupSemantics = 0x02000000, openReparsePoint = 0x00200000;
        return NativeMethods.OpenDirectory(path, listAndReadAttributes, shareReadWrite, IntPtr.Zero,
            openExisting, backupSemantics | openReparsePoint, IntPtr.Zero);
    }

    internal static bool IsLocalNtfs(SafeFileHandle handle)
    {
        // A mapped drive and a path through a redirector can both look like local paths.
        // Confirm the opened filesystem's device and attribute report before the fast path.
        const uint fileDeviceDisk = 7, diskFileSystem = 8, remoteDevice = 0x10;
        if (NativeMethods.NtQueryVolumeInformationFile(handle, out _, out var device, 8, 4) != 0 ||
            device.DeviceType is not (fileDeviceDisk or diskFileSystem) || (device.Characteristics & remoteDevice) != 0)
            return false;
        var filesystem = new System.Text.StringBuilder(32);
        return NativeMethods.GetVolumeInformationByHandleW(handle, 0, 0, out _, out _, out _,
            filesystem, filesystem.Capacity) && filesystem.ToString().Equals("NTFS", StringComparison.OrdinalIgnoreCase);
    }

    internal static int Read(string path, byte[] buffer, Action<string, FileAttributes, long> visit,
        CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        using var handle = OpenDirectory(path);
        if (handle.IsInvalid) return Marshal.GetLastPInvokeError();
        int error = CheckDirectory(handle);
        return error != 0 ? error : Read(handle, buffer, visit, token);
    }

    internal static int CheckDirectory(SafeFileHandle handle)
    {
        FileAttributes attributes;
        if (NativeMethods.GetFileInformationByHandleEx(handle, 9, out var tag, 8))
            attributes = (FileAttributes)tag.Attributes;
        else if (NativeMethods.GetFileInformationByHandle(handle, out var info))
            attributes = (FileAttributes)info.Attributes;
        else return Marshal.GetLastPInvokeError();
        if ((attributes & FileAttributes.ReparsePoint) != 0) return 681; // ERROR_REPARSE_POINT_ENCOUNTERED
        return (attributes & FileAttributes.Directory) != 0 ? 0 : 267; // ERROR_DIRECTORY
    }

    internal static int Read(SafeFileHandle handle, byte[] buffer, Action<string, FileAttributes, long> visit,
        CancellationToken token)
    {
        bool receivedBatch = false;
        int requested = Math.Min(buffer.Length, 4096);
        int informationClass = DirectoryInformation, nameOffset = 64;
        byte restart = 0;
        while (true)
        {
            token.ThrowIfCancellationRequested();
            int status = NativeMethods.NtQueryDirectoryFile(handle, 0, 0, 0, out var result, buffer, requested,
                informationClass, 0, 0, restart);
            restart = 0;
            if (status == NoMoreFiles) return 0;
            // An incomplete first entry returns overflow. Later, an entry that cannot fit
            // can return success and zero bytes. Restart only when nothing was delivered.
            if (requested < buffer.Length && ((status == BufferOverflow && !receivedBatch) ||
                (status == 0 && result.Information == 0)))
            {
                requested = buffer.Length;
                restart = receivedBatch ? (byte)0 : (byte)1;
                continue;
            }
            if (status != 0)
            {
                int error = NativeMethods.RtlNtStatusToDosError(status);
                if (!receivedBatch && (status == unchecked((int)0xc0000003) || NativeMethods.Unsupported(error)))
                {
                    if (informationClass == DirectoryInformation)
                    {
                        // The original FILE_FULL_DIR_INFO layout adds a four-byte EA size.
                        informationClass = FullDirectoryInformation;
                        nameOffset = 68;
                        restart = 1;
                        continue;
                    }
                    if (informationClass == FullDirectoryInformation)
                    {
                        // Some redirectors supply the Win32 find layout with its short-name area.
                        informationClass = BothDirectoryInformation;
                        nameOffset = 94;
                        restart = 1;
                        continue;
                    }
                }
                return error == NativeMethods.ERROR_NO_MORE_FILES ||
                    (!receivedBatch && error == NativeMethods.ERROR_FILE_NOT_FOUND) ? 0 : error;
            }
            if (result.Information > (nuint)requested || result.Information < (nuint)nameOffset) return 13;
            int returned = (int)result.Information;
            receivedBatch = true;
            int offset = 0;
            while (true)
            {
                token.ThrowIfCancellationRequested();
                var entry = buffer.AsSpan(offset, returned - offset);
                if (entry.Length < nameOffset) return 13; // ERROR_INVALID_DATA
                int next = BinaryPrimitives.ReadInt32LittleEndian(entry);
                int nameBytes = BinaryPrimitives.ReadInt32LittleEndian(entry[60..]);
                if (nameBytes <= 0 || (nameBytes & 1) != 0 || nameBytes > entry.Length - nameOffset ||
                    (next != 0 && (next < nameOffset + nameBytes || next > entry.Length - nameOffset)))
                    return 13;
                var name = MemoryMarshal.Cast<byte, char>(entry.Slice(nameOffset, nameBytes));
                if (!name.SequenceEqual(".") && !name.SequenceEqual(".."))
                {
                    var attributes = (FileAttributes)BinaryPrimitives.ReadUInt32LittleEndian(entry[56..]);
                    long length = BinaryPrimitives.ReadInt64LittleEndian(entry[40..]);
                    visit(name.ToString(), attributes, length);
                }
                if (next == 0)
                {
                    if (returned >= requested / 2) requested = buffer.Length;
                    break;
                }
                offset += next;
            }
        }
    }

}
