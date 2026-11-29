using System.Buffers.Binary;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace Atlas.Scan;

internal readonly record struct MftGeometry(int SectorSize, int ClusterSize, int RecordSize, long Clusters,
    long TableBytes, long FirstLcn, int MinorVersion)
{
    internal void Validate()
    {
        static bool PowerOfTwo(int n) => n > 0 && (n & (n - 1)) == 0;
        if (!PowerOfTwo(SectorSize) || SectorSize is < 512 or > 65536 ||
            !PowerOfTwo(ClusterSize) || ClusterSize < SectorSize || ClusterSize > 2 * 1024 * 1024 ||
            !PowerOfTwo(RecordSize) || RecordSize is < 512 or > 65536 ||
            Clusters <= 0 || Clusters > long.MaxValue / ClusterSize || FirstLcn < 0 || FirstLcn >= Clusters ||
            TableBytes < RecordSize * 6L || TableBytes % RecordSize != 0 ||
            TableBytes > Clusters * ClusterSize || TableBytes / RecordSize >= (1L << 48) ||
            MinorVersion is not (0 or 1))
            throw new InvalidDataException("不支持或不一致的 NTFS 卷几何参数。");
    }
}

internal static class MftReader
{
    private const int BlockSize = 2 * 1024 * 1024;
    internal delegate void ReadAt(long offset, byte[] output, int index, int length);

    internal static void Read(char drive, Action<MftRecord> visit, CancellationToken token)
    {
        if (!char.IsAsciiLetter(drive)) throw new ArgumentException("需要本地 NTFS 卷盘符。", nameof(drive));
        token.ThrowIfCancellationRequested();
        using var volume = new VolumeInput(char.ToUpperInvariant(drive));
        var geometry = volume.Geometry();
        ReadTable(geometry, volume.ReadAtOffset, visit, token);
        if (geometry != volume.Geometry())
            throw new IOException("扫描期间 $MFT 长度或卷参数发生变化。");
    }

    internal static void ReadTable(MftGeometry geometry, ReadAt read, Action<MftRecord> visit, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        geometry.Validate();
        var runs = new RunMap(geometry.ClusterSize);
        Action<MftRun> addRun = runs.Add;
        var first = new byte[geometry.RecordSize];
        read(geometry.FirstLcn * geometry.ClusterSize, first, 0, first.Length);
        var table = MftFileRecord.Parse(first, 0, geometry, null, addRun);
        if (table == null || table.Reference == 0 || table.BaseReference != 0 || table.IsDirectory || table.IsReparse ||
            table.DataLength is not long tableLength || tableLength < geometry.TableBytes ||
            !table.Names.Any(n => n.Name == "$MFT" && (n.Parent & 0xffffffffffffUL) == 5) ||
            !runs.TryLocate(0, out long location, out _) ||
            location != geometry.FirstLcn * geometry.ClusterSize)
            throw new InvalidDataException("不能确认记录 0 的 $MFT 主数据流。");

        List<long> tableSegments = [];
        byte[] block = GC.AllocateUninitializedArray<byte>((int)Math.Min(BlockSize, geometry.TableBytes));
        long cursor = 0;
        while (cursor < geometry.TableBytes)
        {
            token.ThrowIfCancellationRequested();
            int requested = (int)Math.Min(block.Length, geometry.TableBytes - cursor);
            int bytes = 0;
            // The initial runlist can describe only the first part of $MFT. An extension
            // FILE within the known portion supplies its next VCN range. Records may span runs.
            while (bytes < requested && runs.TryLocate(cursor + bytes, out long physical, out long available))
            {
                token.ThrowIfCancellationRequested();
                int part = (int)Math.Min(requested - bytes, available);
                read(physical, block, bytes, part);
                bytes += part;
            }
            int complete = bytes - bytes % geometry.RecordSize;
            if (complete == 0) throw new InvalidDataException("缺少定位后续 $MFT 记录所需的完整数据段。");
            for (int off = 0; off < complete; off += geometry.RecordSize)
            {
                token.ThrowIfCancellationRequested();
                long slot = (cursor + off) / geometry.RecordSize;
                var entry = MftFileRecord.Parse(block.AsSpan(off, geometry.RecordSize), slot, geometry,
                    table.Reference, addRun);
                if (slot == 0 && (entry?.Reference != table.Reference || entry.DataLength != tableLength))
                    throw new IOException("读取期间 $MFT 主记录发生变化。");
                if (entry != null)
                {
                    if (slot == 0 || entry.BaseReference == table.Reference) tableSegments.Add(slot);
                    visit(entry);
                }
            }
            cursor += complete;
        }
        // A live volume has no implicit snapshot. Check that the records which supplied
        // the physical mapping still describe the same stream before publishing results.
        var checkMap = new RunMap(geometry.ClusterSize);
        Action<MftRun> checkRun = checkMap.Add;
        foreach (long slot in tableSegments)
        {
            token.ThrowIfCancellationRequested();
            int copied = 0;
            while (copied < first.Length)
            {
                if (!runs.TryLocate(slot * geometry.RecordSize + copied, out long physical, out long available))
                    throw new InvalidDataException("无法再次定位 $MFT 区段记录。");
                int part = (int)Math.Min(available, first.Length - copied);
                read(physical, first, copied, part);
                copied += part;
            }
            var check = MftFileRecord.Parse(first, slot, geometry, table.Reference, checkRun);
            if (check == null || (slot == 0
                    ? check.Reference != table.Reference || check.DataLength != tableLength
                    : check.BaseReference != table.Reference))
                throw new IOException("扫描期间 $MFT 区段记录发生变化。");
        }
        if (!runs.Matches(checkMap)) throw new IOException("扫描期间 $MFT 区段映射发生变化。");
    }

    private sealed class RunMap(int clusterSize)
    {
        private readonly List<MftRun> runs = [];
        private static readonly IComparer<MftRun> ByVcn = Comparer<MftRun>.Create((a, b) => a.Vcn.CompareTo(b.Vcn));

        internal bool Matches(RunMap other) => runs.SequenceEqual(other.runs);

        internal void Add(MftRun run)
        {
            int i = runs.BinarySearch(run, ByVcn);
            if (i >= 0)
            {
                if (runs[i] != run) throw new IOException("读取期间 $MFT 数据段映射发生变化。");
                return;
            }
            i = ~i;
            if ((i > 0 && runs[i - 1].Vcn + runs[i - 1].Count > run.Vcn) ||
                (i < runs.Count && run.Vcn + run.Count > runs[i].Vcn))
                throw new InvalidDataException("$MFT 数据段相互重叠。");
            runs.Insert(i, run);
        }

        internal bool TryLocate(long position, out long physical, out long available)
        {
            long vcn = position / clusterSize;
            int i = runs.BinarySearch(new(vcn, 0, 0), ByVcn);
            if (i < 0) i = ~i - 1;
            if (i >= 0 && vcn - runs[i].Vcn < runs[i].Count)
            {
                var run = runs[i];
                long relative = position - run.Vcn * clusterSize;
                physical = run.Lcn * clusterSize + relative;
                available = run.Count * clusterSize - relative;
                return true;
            }
            physical = available = 0;
            return false;
        }
    }

    private sealed class VolumeInput : IDisposable
    {
        private readonly SafeFileHandle volume;
        private nint buffer;
        private int sectorSize;

        internal VolumeInput(char drive)
        {
            // GENERIC_READ; OPEN_EXISTING. Never lock, dismount, enable privileges or write.
            volume = CreateFileW($@"\\.\{drive}:", 0x80000000, 3, 0, 3, 0, 0);
            if (volume.IsInvalid) ThrowIo("打开只读 NTFS 卷");
        }

        internal MftGeometry Geometry()
        {
            byte[] b = new byte[256];
            if (!DeviceIoControl(volume, 0x00090064, 0, 0, b, b.Length, out int count, 0))
                ThrowIo("读取 NTFS 卷参数");
            if (count < 104 || BinaryPrimitives.ReadUInt16LittleEndian(b.AsSpan(100)) != 3)
                throw new InvalidDataException("只支持 NTFS 3.0 和 3.1 卷。");
            var geometry = new MftGeometry(BitConverter.ToInt32(b, 40), BitConverter.ToInt32(b, 44),
                BitConverter.ToInt32(b, 48), BitConverter.ToInt64(b, 16), BitConverter.ToInt64(b, 56),
                BitConverter.ToInt64(b, 64), BitConverter.ToUInt16(b, 102));
            geometry.Validate();
            sectorSize = geometry.SectorSize;
            return geometry;
        }

        internal void ReadAtOffset(long offset, byte[] output, int index, int length)
        {
            // A mounted volume can require sector-aligned offsets, transfer lengths AND memory.
            int prefix = (int)(offset % sectorSize);
            int aligned = (prefix + length + sectorSize - 1) & -sectorSize;
            if (buffer == 0)
            {
                buffer = VirtualAlloc(0, (nuint)(BlockSize + 2 * sectorSize), 0x3000, 0x04);
                if (buffer == 0) throw new OutOfMemoryException();
            }
            if (!SetFilePointerEx(volume, offset - prefix, out _, 0)) ThrowIo("定位 $MFT 数据段");
            if (!ReadFile(volume, buffer, aligned, out int actual, 0)) ThrowIo("只读访问 $MFT 数据段");
            if (actual < prefix + length) throw new EndOfStreamException("卷上的 $MFT 数据段读取不完整。");
            Marshal.Copy(buffer + prefix, output, index, length);
        }

        public void Dispose()
        {
            if (buffer != 0) VirtualFree(buffer, 0, 0x8000);
            volume.Dispose();
        }
        private static void ThrowIo(string operation)
        {
            int code = Marshal.GetLastPInvokeError();
            string message = $"{operation} · {new Win32Exception(code).Message} ({code})";
            if (code == 5) throw new UnauthorizedAccessException(message);
            throw new IOException(message);
        }
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    private static extern SafeFileHandle CreateFileW(string path, uint access, uint share, nint security,
        uint disposition, uint flags, nint template);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool DeviceIoControl(SafeFileHandle handle, uint code, nint input, int inputLength,
        [Out] byte[] output, int outputLength, out int returned, nint overlapped);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool SetFilePointerEx(SafeFileHandle file, long distance, out long result, uint origin);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool ReadFile(SafeFileHandle file, nint output, int count, out int returned, nint overlapped);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern nint VirtualAlloc(nint address, nuint size, uint type, uint protection);
    [DllImport("kernel32.dll")]
    private static extern bool VirtualFree(nint address, nuint size, uint type);
}
