using System.Diagnostics;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

static class ProcessJob
{
    [DllImport("kernel32.dll", EntryPoint = "CreateJobObjectW", SetLastError = true)]
    static extern SafeFileHandle CreateJobObject(nint attributes, nint name);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool AssignProcessToJobObject(SafeFileHandle job, SafeProcessHandle process);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool TerminateJobObject(SafeFileHandle job, uint code);

    public static SafeFileHandle Attach(Process child)
    {
        var job = CreateJobObject(0, 0);
        if (job.IsInvalid || !AssignProcessToJobObject(job, child.SafeHandle))
        {
            var error = new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
            job.Dispose();
            child.Kill(true);
            throw error;
        }
        return job;
    }

    public static void Stop(SafeFileHandle job)
    {
        if (!TerminateJobObject(job, 1))
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
    }
}
