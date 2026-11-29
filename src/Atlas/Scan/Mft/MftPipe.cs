using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.IO.Pipes;
using System.Security.Principal;

namespace Atlas.Scan;

internal static class MftPipe
{
    private static readonly TimeSpan ConnectLimit = TimeSpan.FromSeconds(10);

    internal static async Task<T> FetchAsync<T>(char drive, Func<string, Process> startWorker, bool requireAdmin,
        Func<IEnumerable<MftRecord>, T> build, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        string nonce = Guid.NewGuid().ToString("N");
        using var server = MftPeer.CreateServer(nonce);
        // ShellExecute can remain inside the system consent dialog. Never block the UI or
        // hold the pipe open if the caller cancels while the dialog is still outstanding.
        var launch = Task.Run(() => startWorker(nonce), token);
        Process worker;
        try { worker = await launch.WaitAsync(TimeSpan.FromMinutes(2), token).ConfigureAwait(false); }
        catch
        {
            _ = launch.ContinueWith(done =>
            {
                if (done.IsCompletedSuccessfully) done.Result.Dispose();
                else _ = done.Exception;
            }, CancellationToken.None, TaskContinuationOptions.ExecuteSynchronously, TaskScheduler.Default);
            throw;
        }

        using (worker)
        using (var connection = CancellationTokenSource.CreateLinkedTokenSource(token))
        {
            connection.CancelAfter(ConnectLimit);
            try
            {
                Task exited = worker.WaitForExitAsync();
                Task connected = server.WaitForConnectionAsync(connection.Token);
                if (await Task.WhenAny(connected, exited).ConfigureAwait(false) == exited && !connected.IsCompleted)
                {
                    if (worker.ExitCode == 5)
                        throw new UnauthorizedAccessException("MFT 通道未获授权。请在 UAC 中使用当前登录账户，或在管理员账户中打开 Atlas。");
                    throw new IOException($"MFT 扫描进程在连接前退出，状态 {worker.ExitCode}。");
                }
                try { await connected.ConfigureAwait(false); }
                catch (OperationCanceledException) when (!token.IsCancellationRequested)
                { throw new TimeoutException("连接 MFT 扫描进程超时。请确认 UAC 使用的是当前登录账户。"); }
                MftPeer.Authenticate(server, worker.Id, requireAdmin);
                await server.WriteAsync(MftWire.Hello(drive), token).ConfigureAwait(false);
                var result = await Task.Run(() => build(MftWire.Read(server, token)), token).ConfigureAwait(false);
                await exited.WaitAsync(ConnectLimit, token).ConfigureAwait(false);
                if (worker.ExitCode != 0) throw new IOException($"MFT 扫描进程退出异常，状态 {worker.ExitCode}。");
                return result;
            }
            finally
            {
                connection.Cancel();
                server.Dispose(); // EOF on the worker's control read cancels the privileged reader.
                try { await worker.WaitForExitAsync().WaitAsync(TimeSpan.FromSeconds(2)).ConfigureAwait(false); }
                catch (TimeoutException)
                {
                    // If both processes have the required rights, release a stuck child now.
                    // Elevated children also watch the pipe/parent and leave their worker entry point.
                    try { worker.Kill(); } catch (Exception ex) when (ex is InvalidOperationException or Win32Exception) { }
                }
            }
        }
    }

    internal static async Task<int> ServeAsync(char drive, string nonce, int parentPid, MftWire.Source source)
    {
        using var parent = Process.GetProcessById(parentPid);
        using var client = new NamedPipeClientStream(".", MftPeer.Name(nonce), PipeDirection.InOut,
            PipeOptions.Asynchronous, TokenImpersonationLevel.Identification, HandleInheritability.None);
        using (var connect = new CancellationTokenSource(ConnectLimit))
        {
            await client.ConnectAsync(connect.Token).ConfigureAwait(false);
            MftPeer.Authenticate(client, parent.Id, false);
            byte[] hello = MftWire.Hello(drive), received = new byte[hello.Length];
            await client.ReadExactlyAsync(received, connect.Token).ConfigureAwait(false);
            if (!received.AsSpan().SequenceEqual(hello)) throw new InvalidDataException("MFT 通道版本或盘符不匹配。");
        }

        using var lifetime = new CancellationTokenSource();
        Task parentExited = parent.WaitForExitAsync(lifetime.Token);
        Task<int> disconnected = client.ReadAsync(new byte[1], lifetime.Token).AsTask();
        Task scan = Task.Run(() => MftWire.Send(client, source, lifetime.Token));
        try
        {
            if (await Task.WhenAny(scan, parentExited, disconnected).ConfigureAwait(false) != scan)
                return 4;
            await scan.ConfigureAwait(false);
            return 0;
        }
        finally
        {
            lifetime.Cancel();
            client.Dispose();
            // A volume driver can be slow to return. The worker has no UI, foreground
            // scan thread, or grandchildren; its process can exit after this bounded wait.
            try { await scan.WaitAsync(TimeSpan.FromSeconds(1)).ConfigureAwait(false); }
            catch (Exception ex) when (ex is not OutOfMemoryException) { }
            Observe(parentExited);
            Observe(disconnected);
            Observe(scan);
        }
    }

    private static void Observe(Task pending) => _ = pending.ContinueWith(done => _ = done.Exception,
        CancellationToken.None, TaskContinuationOptions.OnlyOnFaulted | TaskContinuationOptions.ExecuteSynchronously,
        TaskScheduler.Default);
}
