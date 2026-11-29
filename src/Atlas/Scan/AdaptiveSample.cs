using System.Diagnostics;
using System.Threading.Channels;

namespace Atlas.Scan;

// Sample one interval of large sibling batches once per eligible scan. All counts
// describe completed directory reads; the pending queue contains whole sibling batches.
internal sealed class AdaptiveSample(char volume, int minLeaves = 8192, int minWindowMs = 1100,
    Func<DiskReadCounter.Sample?>? injectedRead = null) : IDisposable
{
    private enum Phase { Waiting, Opening, Sampling, Closing, Finished }
    private readonly object sync = new();
    private volatile Phase phase;
    private long sparse, traversed, firstSparse, firstTraversed, started;
    private DiskReadCounter? counter;
    private DiskReadCounter.Sample? first;
    private volatile bool reduce;
    private int retired;

    internal bool Measuring => phase != Phase.Finished;
    internal int Retired => Volatile.Read(ref retired);

    // Call only at a batch boundary. Claiming a slot ends that worker's scan, so at
    // least four workers remain and every acquired batch still reaches CompleteBatch.
    internal bool TryRetire()
    {
        if (!reduce) return false;
        int available = Retired;
        while (available < 4)
        {
            int previous = Interlocked.CompareExchange(ref retired, available + 1, available);
            if (previous == available) return true;
            available = previous;
        }
        return false;
    }

    internal static bool IsHot(DiskReadCounter.Sample? first, DiskReadCounter.Sample? last,
        long sparse, long traversed, int backlog, long dirs, long files)
    {
        if (first is not { } a || last is not { } b || b.ProviderTime <= a.ProviderTime ||
            b.CollectionTime <= a.CollectionTime || b.Reads < a.Reads) return false;
        return sparse > 0 && sparse <= traversed && sparse * 10 >= traversed * 9 && dirs >= files &&
            backlog >= 8 && ((long)b.Reads - a.Reads) * 32 < sparse;
    }

    internal void Observe<T>(int visited, int leaves, SpaceScanner scanner, ChannelReader<T> queue)
    {
        if (visited < 32 || !Measuring) return;
        bool opening;
        lock (sync)
        {
            if (!Measuring) return;
            traversed += visited;
            sparse += leaves;
            if (phase == Phase.Waiting && sparse >= minLeaves && sparse * 10 >= traversed * 9 &&
                scanner.DirectoryCount >= scanner.FileCount && queue.Count >= 8)
            {
                phase = Phase.Opening;
                opening = true;
            }
            else if (phase == Phase.Sampling && sparse - firstSparse >= minLeaves &&
                Stopwatch.GetElapsedTime(started).TotalMilliseconds >= minWindowMs)
            {
                phase = Phase.Closing;
                opening = false;
            }
            else return;
        }

        // Querying PDH can take time. Other workers continue traversing and updating
        // the same pair of workload counts while the chosen worker reads the counter.
        var sample = Read(opening);
        lock (sync)
        {
            if (opening && sample.HasValue)
            {
                first = sample;
                firstSparse = sparse;
                firstTraversed = traversed;
                started = Stopwatch.GetTimestamp();
                phase = Phase.Sampling;
                return;
            }
            if (!opening)
                reduce = IsHot(first, sample, sparse - firstSparse, traversed - firstTraversed,
                    queue.Count, scanner.DirectoryCount, scanner.FileCount);
            phase = Phase.Finished;
        }
        Dispose();
    }

    private DiskReadCounter.Sample? Read(bool opening)
    {
        if (injectedRead != null) return injectedRead();
        try
        {
            if (opening) counter = DiskReadCounter.TryOpen(volume, out _);
            return counter != null && counter.Read(out var sample, out _) ? sample : null;
        }
        catch (Exception ex) when (ex is DllNotFoundException or EntryPointNotFoundException or BadImageFormatException)
        { return null; }
    }

    public void Dispose() => Interlocked.Exchange(ref counter, null)?.Dispose();
}
