using System.Buffers.Binary;
using System.IO;
using System.Runtime.InteropServices;

namespace Atlas.Scan;

internal readonly record struct MftName(ulong Parent, string Name, byte Namespace);
internal sealed record MftRecord(ulong Reference, ulong BaseReference, bool IsDirectory, bool IsReparse,
    long? DataLength, IReadOnlyList<MftName> Names);
internal readonly record struct MftRun(long Vcn, long Lcn, long Count);

// NTFS v3 FILE_RECORD_SEGMENT_HEADER and ATTRIBUTE_RECORD_HEADER. Only directory
// metadata and unnamed stream lengths are projected. File payloads are never decoded.
internal static class MftFileRecord
{
    internal static MftRecord? Parse(Span<byte> record, long slot, MftGeometry geometry,
        ulong? tableReference, Action<MftRun> tableRun)
    {
        if (!record[..4].SequenceEqual("FILE"u8))
        {
            if (record.IndexOfAnyExcept((byte)0) < 0) return null; // never initialized
            throw Invalid(slot, "FILE 记录标记无效");
        }
        ushort flags = U16(record, 22);
        if ((flags & 1) == 0) return null; // deleted slots have no live namespace entry
        int usa = U16(record, 4), words = U16(record, 6);
        int stride = words == record.Length / 512 + 1 ? 512 : geometry.SectorSize;
        if (stride > record.Length || words != record.Length / stride + 1 ||
            usa < 42 || (usa & 1) != 0 || usa + 2 * words > stride - 2)
            throw Invalid(slot, "更新序列数组无效");
        ushort marker = U16(record, usa);
        for (int i = 1; i < words; i++)
        {
            int end = i * stride - 2;
            if (U16(record, end) != marker) throw Invalid(slot, "记录分段不一致");
            record.Slice(usa + i * 2, 2).CopyTo(record.Slice(end, 2));
        }
        if (geometry.MinorVersion == 1 && BinaryPrimitives.ReadUInt32LittleEndian(record[44..]) != (uint)slot)
            throw Invalid(slot, "记录槽位不匹配");
        ushort sequence = U16(record, 16);
        ulong reference = (ulong)slot | ((ulong)sequence << 48);
        ulong baseReference = BinaryPrimitives.ReadUInt64LittleEndian(record[32..]);
        bool belongsToTable = slot == 0 || (tableReference.HasValue && baseReference == tableReference.Value);
        long? length = null;
        bool reparse = false;
        MftName firstName = default;
        bool hasName = false;
        List<MftName>? names = null;
        int used = I32(record, 24), offset = U16(record, 20);
        if (I32(record, 28) != record.Length || offset < usa + 2 * words || (offset & 7) != 0 ||
            used > record.Length || offset > used - 4)
            throw Invalid(slot, "记录使用范围无效");

        while (offset <= used - 4)
        {
            var attr = record[offset..used];
            uint type = BinaryPrimitives.ReadUInt32LittleEndian(attr);
            if (type == uint.MaxValue)
                return new(reference, baseReference, (flags & 2) != 0, reparse, length,
                    names is not null ? names : hasName ? new[] { firstName } : Array.Empty<MftName>());
            if (attr.Length < 16) throw Invalid(slot, "属性头不完整");
            int size = I32(attr, 4);
            bool nonresident = attr[8] == 1;
            int minHeader = nonresident ? 64 : 24;
            if (attr[8] > 1 || size < minHeader || size > attr.Length || (size & 7) != 0)
                throw Invalid(slot, "属性长度无效");
            attr = attr[..size];
            int attrNameLength = attr[9] * 2;
            if (attrNameLength != 0 &&
                (U16(attr, 10) < minHeader || U16(attr, 10) > size - attrNameLength))
                throw Invalid(slot, "属性名称越界");
            if (!nonresident)
            {
                int valueLength = I32(attr, 16), start = U16(attr, 20);
                if (valueLength < 0 || start < minHeader || start > size - valueLength)
                    throw Invalid(slot, "驻留属性内容越界");
                var value = attr.Slice(start, valueLength);
                if (type == 0x30)
                {
                    if (value.Length < 66 || value[64] == 0 || value[65] > 3 || value[64] * 2 > value.Length - 66)
                        throw Invalid(slot, "文件名属性不完整");
                    var chars = MemoryMarshal.Cast<byte, char>(value.Slice(66, value[64] * 2));
                    if (chars.IndexOfAny('\0', '\\', '/') >= 0) throw Invalid(slot, "文件名含无效分隔符");
                    var item = new MftName(BinaryPrimitives.ReadUInt64LittleEndian(value), new string(chars), value[65]);
                    if (hasName) (names ??= [firstName]).Add(item);
                    else { firstName = item; hasName = true; }
                }
                if (type == 0x10)
                {
                    if (value.Length < 36) throw Invalid(slot, "标准信息不完整");
                    reparse |= (I32(value, 32) & 0x400) != 0;
                }
                if (type == 0x80 && attrNameLength == 0)
                {
                    if (belongsToTable || length.HasValue) throw Invalid(slot, "主数据流属性冲突");
                    length = valueLength;
                }
            }
            else
            {
                if (type is 0x10 or 0x30) throw Invalid(slot, "不支持的非驻留名称或标准信息");
                if (type == 0x80 && attrNameLength == 0)
                {
                    long lowest = I64(attr, 16);
                    if (lowest < 0) throw Invalid(slot, "数据段起点无效");
                    if (lowest == 0)
                    {
                        long fileSize = I64(attr, 48);
                        if (fileSize < 0 || length.HasValue) throw Invalid(slot, "主数据流长度无效");
                        length = fileSize;
                    }
                    if (belongsToTable) DecodeTableRuns(attr, geometry, slot, tableRun);
                }
            }
            if (type == 0xc0) reparse = true;
            offset += size;
        }
        throw Invalid(slot, "属性结束标记缺失");
    }

    private static void DecodeTableRuns(ReadOnlySpan<byte> attr, MftGeometry geometry, long slot, Action<MftRun> emit)
    {
        int offset = U16(attr, 32);
        long vcn = I64(attr, 16), last = I64(attr, 24), lcn = 0;
        if (offset < 64 || offset >= attr.Length || last < vcn || last >= geometry.Clusters || U16(attr, 12) != 0)
            throw Invalid(slot, "$MFT 数据段属性无效");
        while (offset < attr.Length)
        {
            int header = attr[offset++];
            if (header == 0)
            {
                if (vcn != last + 1) throw Invalid(slot, "$MFT 区段簇数不一致");
                return;
            }
            int lengthBytes = header & 15, deltaBytes = header >> 4;
            if (lengthBytes is < 1 or > 8 || deltaBytes is < 1 or > 8 ||
                offset > attr.Length - lengthBytes - deltaBytes)
                throw Invalid(slot, "$MFT 区段编码无效");
            long count = ReadVariable(attr.Slice(offset, lengthBytes), false);
            long delta = ReadVariable(attr.Slice(offset + lengthBytes, deltaBytes), true);
            offset += lengthBytes + deltaBytes;
            if (count <= 0 || count > last + 1 - vcn ||
                delta < -lcn || delta > geometry.Clusters - lcn) throw Invalid(slot, "$MFT 区段越界");
            lcn += delta;
            if (lcn < 0 || count > geometry.Clusters - lcn) throw Invalid(slot, "$MFT 物理地址越界");
            emit(new(vcn, lcn, count));
            vcn += count;
        }
        throw Invalid(slot, "$MFT 区段缺少结束标记");
    }

    private static long ReadVariable(ReadOnlySpan<byte> bytes, bool signed)
    {
        long value = signed && (bytes[^1] & 0x80) != 0 ? -1 : 0;
        for (int i = bytes.Length - 1; i >= 0; i--) value = unchecked((value << 8) | bytes[i]);
        return value;
    }

    private static ushort U16(ReadOnlySpan<byte> data, int offset) => BinaryPrimitives.ReadUInt16LittleEndian(data[offset..]);
    private static int I32(ReadOnlySpan<byte> data, int offset) => BinaryPrimitives.ReadInt32LittleEndian(data[offset..]);
    private static long I64(ReadOnlySpan<byte> data, int offset) => BinaryPrimitives.ReadInt64LittleEndian(data[offset..]);
    private static InvalidDataException Invalid(long slot, string detail) => new($"NTFS 记录 {slot} · {detail}");
}
