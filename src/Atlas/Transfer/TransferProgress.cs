using System.Diagnostics;

namespace Atlas;

// The small-file workers share one progress stream. Native time is wall-clock
// time with at least one active CopyFileEx, so concurrent copies do not add seconds twice.
internal sealed class TransferProgress(Action<CopyUpdate> notify)
{
    private readonly object gate = new();
    private readonly List<string> notes = [];
    private readonly Stopwatch signal = Stopwatch.StartNew(), native = new();
    private int activeNative, files, skipped, errors;
    private long total, accounted, committed, inFlight, transmitted;
    private bool changed;

    internal void AdjustTotal(long bytes) { lock (gate) total += bytes; }
    internal void DirectoryCreated() { lock (gate) changed = true; }

    internal void Note(string path, string message, bool error)
    {
        lock (gate)
        {
            if (error) errors++; else skipped++;
            if (notes.Count < 40) notes.Add($"{path} · {message}");
        }
    }

    internal void StartNative()
    {
        lock (gate) { if (activeNative++ == 0) native.Start(); }
    }

    internal void EndNative()
    {
        lock (gate) { if (--activeNative == 0) native.Stop(); }
    }

    internal void Sent(long bytes, string path)
    {
        lock (gate)
        {
            transmitted += bytes;
            inFlight += bytes;
            Emit("复制中", path, false);
        }
    }

    internal void FinishFile(long length, long sent, bool published)
    {
        lock (gate)
        {
            inFlight -= sent;
            accounted += length;
            if (!published) return;
            files++;
            committed += length;
            changed = true;
        }
    }

    internal void Report(string phase, string path, bool force = false)
    {
        lock (gate) Emit(phase, path, force);
    }

    private void Emit(string phase, string path, bool force)
    {
        if (!force && signal.ElapsedMilliseconds < 100) return;
        signal.Restart();
        var seconds = native.Elapsed.TotalSeconds;
        double rate = phase == "复制中" && activeNative > 0 && seconds >= 0.25 ? transmitted / seconds : 0;
        notify(new(phase, path, committed + inFlight, total, accounted + inFlight, files, skipped, errors, rate));
    }

    internal CopyResult Result(bool canceled)
    {
        lock (gate) return new(files, skipped, errors, committed, changed, canceled, notes.ToArray());
    }
}
