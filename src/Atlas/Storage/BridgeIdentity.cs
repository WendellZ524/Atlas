using System.Buffers.Binary;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace Atlas.Storage;

internal sealed record BridgeDiskIdentity(string Model, ushort RotationWord)
{
    // ACS word 217. 0, 2..0x400 and 0xffff provide no usable rotation rate.
    public int Rpm => RotationWord is >= 0x0401 and <= 0xfffe ? RotationWord : 0;
    public string Media => RotationWord == 1 ? "SSD" : Rpm > 0 ? "HDD" : "未知";
}

internal static class BridgeIdentity
{
    private const uint StorageGetDeviceNumber = 0x002d1080;
    private const uint StorageQueryProperty = 0x002d1400;
    private const uint ScsiPassThrough = 0x0004d004;
    private const int IdentifyLength = 512;

    [InlineArray(16)]
    private struct Cdb { private byte first; }

    [StructLayout(LayoutKind.Sequential)]
    private struct PacketHeader
    {
        public ushort Length;
        public byte Status, PathId, TargetId, Lun, CdbLength, SenseLength, DataIn;
        public uint TransferLength, Timeout;
        public nuint DataOffset;
        public uint SenseOffset;
        public Cdb Command;
    }

    [DllImport("kernel32", EntryPoint = "CreateFileW", ExactSpelling = true, CharSet = CharSet.Unicode)]
    private static extern SafeFileHandle OpenVolume(string path, uint access, uint share,
        nint security, uint disposition, uint flags, nint template);

    [DllImport("kernel32", ExactSpelling = true)]
    private static extern bool DeviceIoControl(SafeFileHandle handle, uint code, byte[]? input,
        int inputLength, [Out] byte[] output, int capacity, out int returned, nint overlapped);

    // Call off the UI thread for USB disks whose storage provider did not classify the medium.
    internal static BridgeDiskIdentity? TryRead(string volumeRoot, int expectedDiskNumber)
    {
        if (expectedDiskNumber < 0 || volumeRoot is not { Length: 3 } ||
            !char.IsAsciiLetter(volumeRoot[0]) || volumeRoot[1] != ':' || volumeRoot[2] != '\\')
            return null;

        // SCSI_PASS_THROUGH requires both access bits even for data-in commands. The only CDB
        // built below is IDENTIFY DEVICE. The volume is shared, never locked or dismounted.
        using var handle = OpenVolume(@"\\.\" + volumeRoot[..2], 0xc0000000, 3, 0, 3, 0, 0);
        if (handle.IsInvalid || !IsExpectedUsbDisk(handle, expectedDiskNumber)) return null;

        var header = new PacketHeader
        {
            Length = (ushort)Unsafe.SizeOf<PacketHeader>(), CdbLength = 16, SenseLength = 32,
            DataIn = 1, TransferLength = IdentifyLength, Timeout = 3
        };
        header.SenseOffset = header.Length;
        int dataOffset = (header.Length + header.SenseLength + 15) & ~15;
        header.DataOffset = (nuint)dataOffset;
        // SAT ATA PASS-THROUGH (16) · PIO data-in · one sector · ATA IDENTIFY DEVICE (0xec).
        // Neither a sector address nor a write opcode is accepted from the caller.
        header.Command[0] = 0x85;
        header.Command[1] = 0x08;
        header.Command[2] = 0x0e;
        header.Command[6] = 1;
        header.Command[14] = 0xec;

        byte[] request = new byte[dataOffset + IdentifyLength];
        MemoryMarshal.Write(request, in header);
        byte[] response = new byte[request.Length];
        if (!DeviceIoControl(handle, ScsiPassThrough, request, request.Length,
                response, response.Length, out int size, 0) || size < request.Length) return null;
        var reply = MemoryMarshal.Read<PacketHeader>(response);
        if (reply.Status != 0 || reply.DataOffset != header.DataOffset || reply.TransferLength != IdentifyLength)
            return null;
        return Parse(response.AsSpan(dataOffset, IdentifyLength));
    }

    private static bool IsExpectedUsbDisk(SafeFileHandle handle, int expectedDiskNumber)
    {
        byte[] number = new byte[12];
        if (!DeviceIoControl(handle, StorageGetDeviceNumber, null, 0, number, number.Length, out int count, 0) ||
            count < number.Length || BinaryPrimitives.ReadInt32LittleEndian(number) != 7 ||
            BinaryPrimitives.ReadInt32LittleEndian(number.AsSpan(4)) != expectedDiskNumber) return false;
        // STORAGE_DEVICE_DESCRIPTOR.BusType is at offset 28. Product, revision and serial fields
        // are not used for classification. Compare the actual device for this same open volume.
        byte[] query = new byte[12], descriptor = new byte[1024];
        return DeviceIoControl(handle, StorageQueryProperty, query, query.Length, descriptor, descriptor.Length,
                   out count, 0) && count >= 32 && BinaryPrimitives.ReadInt32LittleEndian(descriptor.AsSpan(28)) == 7;
    }

    internal static BridgeDiskIdentity? Parse(ReadOnlySpan<byte> identify)
    {
        if (identify.Length != IdentifyLength) return null;
        ushort configuration = BinaryPrimitives.ReadUInt16LittleEndian(identify);
        if (configuration == 0 || (configuration & 0x8000) != 0) return null;
        if (identify[510] == 0xa5)
        {
            int checksum = 0;
            foreach (byte value in identify) checksum += value;
            if ((checksum & 255) != 0) return null;
        }

        // Only decode the model (words 27..46) and rotation rate. Model characters
        // are big-endian inside each little-endian ATA word.
        Span<byte> model = stackalloc byte[40];
        for (int i = 0; i < model.Length; i++) model[i] = identify[54 + (i ^ 1)];
        var name = model.TrimEnd((byte)0).Trim((byte)' ');
        if (name.IsEmpty) return null;
        foreach (byte c in name)
            if (c is < 0x20 or > 0x7e) return null;
        return new(Encoding.ASCII.GetString(name), BinaryPrimitives.ReadUInt16LittleEndian(identify[434..]));
    }
}
