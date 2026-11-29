using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace Atlas.Scan;

internal sealed class DiskReadCounter : IDisposable
{
    internal readonly record struct Sample(uint Reads, long ProviderTime, ulong CollectionTime);
    private readonly Query query;
    private readonly nint counter;
    private DiskReadCounter(Query query, nint counter) { this.query = query; this.counter = counter; }

    internal static DiskReadCounter? TryOpen(char volume, out uint error)
    {
        error = PdhOpenQueryW(null, 0, out var query);
        if (error != 0) { query?.Dispose(); return null; }
        error = PdhAddEnglishCounterW(query, $@"\LogicalDisk({volume}:)\Disk Reads/sec", 0, out var counter);
        if (error == 0) return new(query, counter);
        query.Dispose();
        return null;
    }

    internal bool Read(out Sample result, out uint error)
    {
        result = default;
        if ((error = PdhCollectQueryData(query)) != 0) return false;
        if ((error = PdhGetRawCounterValue(counter, out uint type, out var raw)) != 0) return false;
        if (raw.Status is not (0 or 1)) { error = raw.Status; return false; }
        if (type != 0x10410400 || raw.First is < 0 or > uint.MaxValue || raw.Second <= 0)
        { error = 13; return false; }
        result = new((uint)raw.First, raw.Second, ((ulong)raw.TimeHigh << 32) | raw.TimeLow);
        return true;
    }

    public void Dispose() => query.Dispose();
    [StructLayout(LayoutKind.Sequential)]
    private struct Raw { public uint Status, TimeLow, TimeHigh; public long First, Second; public uint Multi; }
    private sealed class Query : SafeHandleZeroOrMinusOneIsInvalid
    {
        public Query() : base(true) { }
        protected override bool ReleaseHandle() => PdhCloseQuery(handle) == 0;
    }
    [DllImport("pdh.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern uint PdhOpenQueryW(string? dataSource, nuint user, out Query query);
    [DllImport("pdh.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern uint PdhAddEnglishCounterW(Query query, string path, nuint user, out nint counter);
    [DllImport("pdh.dll", ExactSpelling = true)]
    private static extern uint PdhCollectQueryData(Query query);
    [DllImport("pdh.dll", ExactSpelling = true)]
    private static extern uint PdhGetRawCounterValue(nint counter, out uint type, out Raw raw);
    [DllImport("pdh.dll", ExactSpelling = true)]
    private static extern uint PdhCloseQuery(nint query);
}
