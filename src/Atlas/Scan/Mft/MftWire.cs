using System.Buffers.Binary;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

namespace Atlas.Scan;

// Private, little-endian, bounded frames. NTFS names are UTF-16 code units, not normalized text.
internal static class MftWire
{
    internal delegate void Source(Action<MftRecord> visit, CancellationToken token);
    private const int TargetFrame = 64 * 1024, MaxFrame = 2 * 1024 * 1024, MaxNames = 2048, MaxError = 4096;
    private const int Version = 1;

    internal static byte[] Hello(char drive) => [(byte)'M', (byte)'F', (byte)'T', Version, (byte)drive];

    internal static void Send(Stream output, Source source, CancellationToken token)
    {
        using var frame = new MemoryStream(TargetFrame + 4096);
        using var writer = new BinaryWriter(frame, Encoding.Unicode, true);
        long records = 0;
        void Flush()
        {
            if (frame.Length == 0) return;
            WriteBlock(output, (int)frame.Length, frame.GetBuffer().AsMemory(0, (int)frame.Length), token);
            frame.SetLength(0);
        }
        try
        {
            source(record =>
            {
                token.ThrowIfCancellationRequested();
                if (record.Names.Count > MaxNames || record.DataLength is < 0)
                    throw new InvalidDataException("MFT 记录超出传输范围。");
                writer.Write(record.Reference);
                writer.Write(record.BaseReference);
                writer.Write((byte)((record.IsDirectory ? 1 : 0) | (record.IsReparse ? 2 : 0)));
                writer.Write(record.DataLength ?? -1);
                writer.Write((ushort)record.Names.Count);
                foreach (var name in record.Names)
                {
                    if (name.Name.Length is 0 or > 255 || name.Namespace > 3)
                        throw new InvalidDataException("MFT 文件名记录无效。");
                    writer.Write(name.Parent);
                    writer.Write(name.Namespace);
                    writer.Write((byte)name.Name.Length);
                    writer.Write(MemoryMarshal.AsBytes(name.Name.AsSpan()));
                }
                records++;
                if (frame.Length >= TargetFrame) Flush();
            }, token);
        }
        catch (Exception ex) when (!token.IsCancellationRequested && ex is not OutOfMemoryException)
        {
            // Discard an unfinished frame. The receiver discards the entire incomplete tree.
            byte[] message = Encoding.UTF8.GetBytes(ex.Message.Length > 800 ? ex.Message[..800] : ex.Message);
            WriteBlock(output, -1 - message.Length, message, token);
            throw;
        }
        Flush();
        byte[] trailer = new byte[8];
        BinaryPrimitives.WriteInt64LittleEndian(trailer, records);
        WriteBlock(output, 0, trailer, token);
    }

    private static void WriteBlock(Stream stream, int type, ReadOnlyMemory<byte> data, CancellationToken token)
    {
        byte[] header = new byte[4];
        BinaryPrimitives.WriteInt32LittleEndian(header, type);
        stream.WriteAsync(header.AsMemory(), token).AsTask().GetAwaiter().GetResult();
        stream.WriteAsync(data, token).AsTask().GetAwaiter().GetResult();
    }

    internal static IEnumerable<MftRecord> Read(Stream input, CancellationToken token)
    {
        using var idle = CancellationTokenSource.CreateLinkedTokenSource(token);
        byte[] header = new byte[8];
        byte[] buffer = new byte[TargetFrame];
        long records = 0;
        void Receive(Memory<byte> destination)
        {
            idle.CancelAfter(TimeSpan.FromMinutes(2));
            try { input.ReadExactlyAsync(destination, idle.Token).AsTask().GetAwaiter().GetResult(); }
            catch (OperationCanceledException) when (!token.IsCancellationRequested)
            { throw new TimeoutException("MFT 扫描进程长时间没有响应。"); }
            finally { idle.CancelAfter(Timeout.Infinite); }
        }
        while (true)
        {
            token.ThrowIfCancellationRequested();
            Receive(header.AsMemory(0, 4));
            int size = BinaryPrimitives.ReadInt32LittleEndian(header);
            if (size == 0)
            {
                Receive(header);
                if (BinaryPrimitives.ReadInt64LittleEndian(header) != records)
                    throw new InvalidDataException("MFT 传输未完整结束。");
                yield break;
            }
            if (size > MaxFrame || size < -1 - MaxError) throw new InvalidDataException("无效的 MFT 数据帧。");
            if (size < 0)
            {
                byte[] error = new byte[-size - 1];
                Receive(error);
                throw new IOException("整卷扫描失败 · " + Encoding.UTF8.GetString(error));
            }
            if (buffer.Length < size) buffer = new byte[size];
            Receive(buffer.AsMemory(0, size));
            using var frame = new MemoryStream(buffer, 0, size, false);
            using var reader = new BinaryReader(frame);
            while (frame.Position < size)
            {
                token.ThrowIfCancellationRequested();
                ulong reference = reader.ReadUInt64(), baseReference = reader.ReadUInt64();
                int flags = reader.ReadByte();
                long length = reader.ReadInt64();
                int count = reader.ReadUInt16();
                if ((flags & ~3) != 0 || length < -1 || count > MaxNames || count * 12L > frame.Length - frame.Position)
                    throw new InvalidDataException("无效的 MFT 记录。");
                var names = new MftName[count];
                for (int i = 0; i < count; i++)
                {
                    ulong parent = reader.ReadUInt64();
                    byte ns = reader.ReadByte(), chars = reader.ReadByte();
                    int bytes = chars * 2;
                    if (ns > 3 || chars == 0 || bytes > frame.Length - frame.Position)
                        throw new InvalidDataException("无效的 MFT 文件名。");
                    string name = new(MemoryMarshal.Cast<byte, char>(buffer.AsSpan((int)frame.Position, bytes)));
                    frame.Position += bytes;
                    names[i] = new(parent, name, ns);
                }
                records++;
                yield return new(reference, baseReference, (flags & 1) != 0, (flags & 2) != 0,
                    length == -1 ? null : length, names);
            }
        }
    }
}
