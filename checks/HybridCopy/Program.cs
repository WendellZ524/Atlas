using System.Buffers.Binary;
using System.Diagnostics;
using System.Text.Json;
using Atlas;

using var input = Console.OpenStandardInput();
using var output = Console.OpenStandardOutput();
var header = new byte[4];
output.WriteByte(1); // Protocol v1, ready for the first job.
output.Flush();
while (input.Read(header, 0, 1) != 0)
{
    input.ReadExactly(header.AsSpan(1));
    var length = BinaryPrimitives.ReadUInt32LittleEndian(header);
    if (length is 0 or > 1048576) throw new InvalidDataException("Invalid request length");
    var payload = new byte[length];
    input.ReadExactly(payload);
    var job = JsonSerializer.Deserialize<Job>(payload) ?? throw new InvalidDataException("Expected a job");
    var request = new CopyRequest([Path.GetFullPath(job.source)], Path.GetFullPath(job.destination), false, job.verify);
    var timer = Stopwatch.StartNew();
    var result = await TransferEngine.RunAsync(request, _ => { }, CancellationToken.None);
    timer.Stop();
    var reply = JsonSerializer.SerializeToUtf8Bytes(new {
        ms = timer.Elapsed.TotalMilliseconds, files = result.Files, bytes = result.Bytes,
        errors = result.Errors, skipped = result.Skipped, canceled = result.Canceled
    });
    BinaryPrimitives.WriteUInt32LittleEndian(header, (uint)reply.Length);
    output.Write(header);
    output.Write(reply);
    output.Flush();
}

internal sealed record Job(string source, string destination, bool verify);
