using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace Atlas;

internal sealed class ConPty : IDisposable
{
    private nint console;
    private SafeFileHandle? process;
    internal FileStream Input { get; private set; } = null!;
    internal FileStream Output { get; private set; } = null!;

    internal void Open(string exe, string arguments, string cwd, int columns, int rows)
    {
        Check(CreatePipe(out var reader, out var input, 0, 0));
        using var readEnd = reader;
        Input = new FileStream(input, FileAccess.Write, 1);
        Check(CreatePipe(out var output, out var writer, 0, 0));
        using var writeEnd = writer;
        Output = new FileStream(output, FileAccess.Read, 1);
        Marshal.ThrowExceptionForHR(CreatePseudoConsole(Size(columns, rows), reader, writer, 0, out console));

        nuint size = 0;
        InitializeProcThreadAttributeList(0, 1, 0, ref size);
        // Explicit null standard handles prevent inheriting redirected launcher streams.
        var startup = new Startup { Flags = 0x100, Size = Marshal.SizeOf<Startup>(), Attributes = Marshal.AllocHGlobal((int)size) };
        try
        {
            Check(InitializeProcThreadAttributeList(startup.Attributes, 1, 0, ref size));
            try
            {
                Check(UpdateProcThreadAttribute(startup.Attributes, 0, 0x20016, console, IntPtr.Size, 0, 0));
                Check(CreateProcess(exe, $"\"{exe}\" {arguments}", 0, 0, false, 0x80000, 0, cwd, ref startup, out var info));
                process = new SafeFileHandle(info.Process, true);
                new SafeFileHandle(info.Thread, true).Dispose();
            }
            finally { DeleteProcThreadAttributeList(startup.Attributes); }
        }
        finally { Marshal.FreeHGlobal(startup.Attributes); }
    }

    private static void Check(bool result)
    {
        if (!result) throw new Win32Exception();
    }

    private static int Size(int columns, int rows) =>
        Math.Clamp(columns, 1, 1000) | (Math.Clamp(rows, 1, 1000) << 16);

    internal void Resize(int columns, int rows)
    {
        if (console != 0) ResizePseudoConsole(console, Size(columns, rows));
    }

    internal int Wait()
    {
        WaitForSingleObject(process!, uint.MaxValue);
        return GetExitCodeProcess(process!, out int code) ? code : -1;
    }

    internal void Stop()
    {
        if (process is not null) TerminateProcess(process, 1);
    }

    public void Dispose()
    {
        if (console != 0) ClosePseudoConsole(console);
        console = 0;
        Input?.Dispose();
        Output?.Dispose();
        process?.Dispose();
    }

    // STARTUPINFOEXW on Windows x64, unused STARTUPINFO fields are zeroed.
    [StructLayout(LayoutKind.Explicit, Size = 112)]
    private struct Startup
    {
        [FieldOffset(0)] public int Size;
        [FieldOffset(60)] public int Flags;
        [FieldOffset(104)] public nint Attributes;
    }
    [StructLayout(LayoutKind.Sequential)]
    private struct Info { public nint Process, Thread; public int Pid, Tid; }

    private const string K = "kernel32.dll";
    [DllImport(K, SetLastError = true)] private static extern bool CreatePipe(out SafeFileHandle read, out SafeFileHandle write, nint attrs, int size);
    [DllImport(K)] private static extern int CreatePseudoConsole(int size, SafeFileHandle read, SafeFileHandle write, int flags, out nint console);
    [DllImport(K)] private static extern int ResizePseudoConsole(nint console, int size);
    [DllImport(K)] private static extern void ClosePseudoConsole(nint console);
    [DllImport(K, SetLastError = true)] private static extern bool InitializeProcThreadAttributeList(nint list, int count, int flags, ref nuint size);
    [DllImport(K, SetLastError = true)] private static extern bool UpdateProcThreadAttribute(nint list, int flags, nint attr, nint value, int size, nint previous, nint length);
    [DllImport(K)] private static extern void DeleteProcThreadAttributeList(nint list);
    [DllImport(K, SetLastError = true, CharSet = CharSet.Unicode)] private static extern bool CreateProcess(string exe, string args, nint pa, nint ta, bool inherit, int flags, nint env, string cwd, ref Startup startup, out Info info);
    [DllImport(K)] private static extern uint WaitForSingleObject(SafeFileHandle process, uint ms);
    [DllImport(K)] private static extern bool GetExitCodeProcess(SafeFileHandle process, out int code);
    [DllImport(K)] private static extern bool TerminateProcess(SafeFileHandle process, int code);
}
