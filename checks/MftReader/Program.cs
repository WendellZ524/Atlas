using System.Buffers.Binary;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using Atlas.Scan;

internal static class Program
{
    private static void Check(bool value, string message)
    {
        if (!value) throw new Exception(message);
    }
    private static int Main(string[] args)
    {
        try
        {
            if (args is ["--live", var letter] && letter.Length == 1 && char.IsAsciiLetter(letter[0]))
                Live(char.ToUpperInvariant(letter[0]));
            else if (args.Length == 0) Synthetic();
            else throw new ArgumentException("Usage: MftReaderChecks [--live DRIVE_LETTER]");
            return 0;
        }
        catch (Exception e) { Console.Error.WriteLine(e.Message); return 1; }
    }

    [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool CreateHardLinkW(string link, string existing, nint reserved);

    private static void Live(char letter)
    {
        // Caller explicitly selects the local NTFS test volume. Only this owned subtree is changed.
        string volume = $@"{letter}:\";
        string tag = "AtlasMftCheck-" + Guid.NewGuid().ToString("N");
        string root = Path.Combine(volume, tag);
        string sub = Path.Combine(root, "子目录");
        try
        {
            Directory.CreateDirectory(sub);
            File.WriteAllBytes(Path.Combine(root, "a.bin"), new byte[7000]);
            File.WriteAllBytes(Path.Combine(sub, "小.txt"), new byte[17]);
            Check(CreateHardLinkW(Path.Combine(sub, "alias.bin"), Path.Combine(root, "a.bin"), 0), "hard link fixture");
            long count = 0;
            ulong folderId = 0, subId = 0;
            var observations = new List<(MftRecord Record, MftName Name)>();
            Stopwatch watch = Stopwatch.StartNew();
            MftReader.Read(letter, record =>
            {
                count++;
                foreach (var name in record.Names)
                {
                    if (name.Name == tag) folderId = record.Reference;
                    if (name.Namespace != 2 && name.Name is "a.bin" or "小.txt" or "alias.bin" or "子目录")
                        observations.Add((record, name));
                }
            }, default);
            Check(folderId != 0, "generated folder present in MFT");
            subId = observations.Single(p => p.Name.Parent == folderId && p.Name.Name == "子目录").Record.Reference;
            var files = observations.Where(p => !p.Record.IsDirectory && (p.Name.Parent == folderId || p.Name.Parent == subId)).ToArray();
            var actual = files.Select(p => (Path: Path.Combine(p.Name.Parent == folderId ? root : sub, p.Name.Name),
                    Length: p.Record.DataLength)).OrderBy(p => p.Path).ToArray();
            var reference = Directory.EnumerateFiles(root, "*", SearchOption.AllDirectories).Order()
                .Select(p => (Path: p, Length: (long?)new FileInfo(p).Length)).ToArray();
            Check(actual.SequenceEqual(reference) && files.Select(p => p.Record.Reference).Distinct().Count() == 2,
                "namespace, logical length, hard link identity");
            Console.WriteLine($"PASS {letter}: raw NTFS — {count:N0} allocated FILE records in {watch.Elapsed.TotalSeconds:F2}s; 3 directory entries, 2 identities, 14,017 bytes match independent directory enumeration.");
        }
        finally
        {
            if (Path.GetDirectoryName(root) == volume && Path.GetFileName(root) == tag && Directory.Exists(root))
                Directory.Delete(root, true);
        }
    }

    private static void Synthetic()
    {
        var geometry = new MftGeometry(512, 512, 1024, 128, 8192, 8, 1);
        byte[] disk = new byte[128 * 512];
        // The first record is contiguous for bootstrapping. Record 1 crosses two data runs.
        var primary = Record(0, 1, 0, false, [FileName(5, "$MFT", 3),
            DataExtent(0, 5, 8192, [0x11, 3, 8, 0x11, 3, 16, 0])]);
        var continuation = Record(1, 7, 1UL << 48, false, [DataExtent(6, 15, 0, [0x11, 4, 50, 0x11, 6, 0xe0, 0])]);
        var files = new byte[8][];
        files[0] = primary; files[1] = continuation;
        files[2] = Record(2, 5, 0, false, [FileName(5, "源.bin", 1), FileName(6, "别名.bin", 0),
            FileName(5, "SOURCE~1.BIN", 2), Resident(0x80, new byte[7])]);
        files[3] = Record(3, 9, ((ulong)5 << 48) + 2, false, [FileName(7, "third", 3)]);
        files[4] = Record(4, 1, 0, false, [FileName(5, "compressed", 3), DataExtent(0, 0, 9_000_000_000L,
            [0x11, 1, 5, 0], flags: 1), Resident(0x80, new byte[2], "stream")]);
        files[5] = Record(5, 1, 0, true, [FileName(5, ".", 3)]);
        files[6] = new byte[1024];
        files[7] = Record(7, 4, 0, true, [FileName(5, "junction", 3), Resident(0xc0, new byte[8])]);
        int[] clusters = [8, 9, 10, 24, 25, 26, 50, 51, 52, 53, 18, 19, 20, 21, 22, 23];
        for (int i = 0; i < clusters.Length; i++) files[i / 2].AsSpan((i % 2) * 512, 512).CopyTo(disk.AsSpan(clusters[i] * 512));
        void Read(long pos, byte[] target, int index, int length) => Array.Copy(disk, pos, target, index, length);
        List<MftRecord> records = [];
        MftReader.ReadTable(geometry, Read, records.Add, default);
        Check(records.Count == 7 && records[2].Names.Count == 3 && records[2].DataLength == 7 &&
            records[3].BaseReference == records[2].Reference && records[4].DataLength == 9_000_000_000L &&
            records[^1].IsDirectory && records[^1].IsReparse, "multi-run, extension, namespaces, streams");
        using var canceled = new CancellationTokenSource();
        try
        {
            MftReader.ReadTable(geometry, Read, _ => canceled.Cancel(), canceled.Token);
            throw new Exception("mid-table cancellation");
        }
        catch (OperationCanceledException) { }
        var largeRecord = Record(30, 1, 0, false,
            [FileName(5UL << 48 | 5, new string('云', 250), 1), Resident(0x80, new byte[20])], 4096);
        var fourK = MftFileRecord.Parse(largeRecord, 30, geometry with { RecordSize = 4096, SectorSize = 4096 },
            null, _ => {});
        Check(fourK?.Names.Single().Name == new string('云', 250) && fourK.DataLength == 20, "4KiB FILE, 512-byte fixup stride");

        var gap = (byte[])disk.Clone();
        Array.Clear(gap, clusters[2] * 512, 512);
        Array.Clear(gap, clusters[3] * 512, 512);
        try
        {
            MftReader.ReadTable(geometry, (o, b, i, n) => Array.Copy(gap, o, b, i, n), _ => {}, default);
            throw new Exception("missing table continuation must fail");
        }
        catch (InvalidDataException) { }

        int extentLcnByte = clusters[2] * 512 + 56 + 64 + 2;
        try
        {
            MftReader.ReadTable(geometry, Read, rec =>
            {
                if (rec.Reference == ((4UL << 48) | 7)) disk[extentLcnByte]++;
            }, default);
            throw new Exception("changed mapping must fail");
        }
        catch (IOException) { }
        finally { disk[extentLcnByte]--; }
        disk[clusters[4] * 512 + 510] ^= 2;
        try
        {
            MftReader.ReadTable(geometry, Read, _ => {}, default);
            throw new Exception("torn sequence must fail");
        }
        catch (InvalidDataException) { }
        Console.WriteLine("PASS in-memory NTFS runlists, cross-run FILE, extension map, hard links and DOS namespace, resident/nonresident and named streams, reparse, fixup failure, cancellation.");
    }

    private static int Align8(int n) => (n + 7) & ~7;
    private static byte[] FileName(ulong parent, string name, byte space)
    {
        var v = new byte[66 + name.Length * 2];
        BinaryPrimitives.WriteUInt64LittleEndian(v, parent);
        v[64] = (byte)name.Length; v[65] = space;
        Encoding.Unicode.GetBytes(name).CopyTo(v, 66);
        return Resident(0x30, v);
    }
    private static byte[] Resident(int type, byte[] value, string name = "")
    {
        int start = Align8(24 + name.Length * 2);
        byte[] a = new byte[Align8(start + value.Length)];
        BitConverter.GetBytes(type).CopyTo(a, 0); BitConverter.GetBytes(a.Length).CopyTo(a, 4);
        a[9] = (byte)name.Length; BitConverter.GetBytes((ushort)24).CopyTo(a, 10);
        Encoding.Unicode.GetBytes(name).CopyTo(a, 24);
        BitConverter.GetBytes(value.Length).CopyTo(a, 16); BitConverter.GetBytes((ushort)start).CopyTo(a, 20);
        value.CopyTo(a, start);
        return a;
    }
    private static byte[] DataExtent(long first, long last, long length, byte[] mapping, ushort flags = 0)
    {
        var a = new byte[Align8(64 + mapping.Length)];
        BitConverter.GetBytes(0x80).CopyTo(a, 0); BitConverter.GetBytes(a.Length).CopyTo(a, 4);
        a[8] = 1; BitConverter.GetBytes(flags).CopyTo(a, 12);
        BitConverter.GetBytes(first).CopyTo(a, 16); BitConverter.GetBytes(last).CopyTo(a, 24);
        BitConverter.GetBytes((ushort)64).CopyTo(a, 32); BitConverter.GetBytes(length).CopyTo(a, 48);
        mapping.CopyTo(a, 64);
        return a;
    }
    private static byte[] Record(int slot, ushort seq, ulong parent, bool dir, byte[][] attributes, int size = 1024)
    {
        int words = size / 512 + 1, pos = Align8(48 + 2 * words);
        var b = new byte[size]; "FILE"u8.CopyTo(b);
        BitConverter.GetBytes((ushort)48).CopyTo(b, 4); BitConverter.GetBytes((ushort)words).CopyTo(b, 6);
        BitConverter.GetBytes(seq).CopyTo(b, 16); BitConverter.GetBytes((ushort)pos).CopyTo(b, 20);
        BitConverter.GetBytes((ushort)(dir ? 3 : 1)).CopyTo(b, 22); BitConverter.GetBytes(size).CopyTo(b, 28);
        BitConverter.GetBytes(parent).CopyTo(b, 32); BitConverter.GetBytes(slot).CopyTo(b, 44);
        foreach (var a in attributes) { a.CopyTo(b, pos); pos += a.Length; }
        BitConverter.GetBytes(uint.MaxValue).CopyTo(b, pos);
        BitConverter.GetBytes(pos + 8).CopyTo(b, 24);
        BitConverter.GetBytes((ushort)0xa55a).CopyTo(b, 48);
        for (int i = 1; i < words; i++)
        {
            Array.Copy(b, i * 512 - 2, b, 48 + i * 2, 2);
            Array.Copy(b, 48, b, i * 512 - 2, 2);
        }
        return b;
    }
}
