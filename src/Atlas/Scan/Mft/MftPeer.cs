using Microsoft.Win32.SafeHandles;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.IO.Pipes;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text;

namespace Atlas.Scan;

internal static class MftPeer
{
    internal static NamedPipeServerStream CreateServer(string nonce)
    {
        using var current = WindowsIdentity.GetCurrent();
        var acl = new PipeSecurity();
        acl.SetAccessRuleProtection(true, false);
        acl.AddAccessRule(new PipeAccessRule(new SecurityIdentifier(WellKnownSidType.NetworkSid, null),
            PipeAccessRights.FullControl, AccessControlType.Deny));
        acl.AddAccessRule(new PipeAccessRule(current.User!, PipeAccessRights.FullControl, AccessControlType.Allow));
        return NamedPipeServerStreamAcl.Create(Name(nonce), PipeDirection.InOut, 1, PipeTransmissionMode.Byte,
            PipeOptions.Asynchronous | PipeOptions.FirstPipeInstance, 65536, 65536, acl, HandleInheritability.None, 0);
    }

    internal static string Name(string nonce) => "Atlas.Mft." + nonce;

    internal static bool HasLinkedAdministrator()
    {
        using var identity = WindowsIdentity.GetCurrent();
        if (!ReadTokenInt(identity.AccessToken, 18 /* TokenElevationType */, out int type, 4, out _))
            throw Failure("读取当前进程令牌类型");
        return type == 3; // TokenElevationTypeLimited: same logon has a full token.
    }

    internal static void Authenticate(PipeStream pipe, int expectedPid, bool requireAdmin)
    {
        uint actualPid;
        bool success = pipe is NamedPipeServerStream
            ? GetNamedPipeClientProcessId(pipe.SafePipeHandle, out actualPid)
            : GetNamedPipeServerProcessId(pipe.SafePipeHandle, out actualPid);
        if (!success) throw Failure("识别管道对端进程");
        if (actualPid != expectedPid || actualPid == Environment.ProcessId)
            throw new UnauthorizedAccessException("MFT 通道进程身份不匹配。");
        using var process = OpenProcess(0x1000 /* QUERY_LIMITED_INFORMATION */, false, actualPid);
        var image = new StringBuilder(32768);
        int size = image.Capacity;
        if (process.IsInvalid) throw Failure("打开对端进程");
        if (!QueryFullProcessImageName(process, 0, image, ref size)) throw Failure("读取对端程序路径");
        if (!ProcessIdToSessionId(actualPid, out uint session)) throw Failure("读取对端登录会话");
        if (!OpenProcessToken(process, 8 /* TOKEN_QUERY */, out var peerToken)) throw Failure("读取对端进程令牌");
        using (peerToken)
        using (var current = WindowsIdentity.GetCurrent())
        using (var self = Process.GetCurrentProcess())
        {
            if (!StringComparer.OrdinalIgnoreCase.Equals(image.ToString(), Environment.ProcessPath) ||
                session != self.SessionId || current.User is null)
                throw new UnauthorizedAccessException("MFT 通道程序或登录会话不匹配。");
            // Read TOKEN_USER directly. WindowsIdentity(IntPtr) would duplicate the token
            // and ask for more rights than a medium-integrity parent requires here.
            GetTokenInformation(peerToken, 1 /* TokenUser */, IntPtr.Zero, 0, out int length);
            if (length is <= 0 or > 65536) throw Failure("读取对端用户令牌长度");
            IntPtr data = Marshal.AllocHGlobal(length);
            try
            {
                if (!GetTokenInformation(peerToken, 1, data, length, out _)) throw Failure("读取对端用户身份");
                if (!current.User.Equals(new SecurityIdentifier(Marshal.ReadIntPtr(data))))
                    throw new UnauthorizedAccessException("MFT 通道用户不匹配。");
                if (requireAdmin)
                {
                    if (!ReadTokenInt(peerToken, 20 /* TokenElevation */, out int elevated, sizeof(int), out _))
                        throw Failure("读取对端提升状态");
                    if (elevated == 0)
                        throw new UnauthorizedAccessException("MFT 扫描进程未获得管理员授权。");
                }
            }
            finally { Marshal.FreeHGlobal(data); }
        }
    }

    internal static Win32Exception Failure(string action)
    {
        int code = Marshal.GetLastPInvokeError();
        return new Win32Exception(code, $"{action}失败（Windows {code}）· {new Win32Exception(code).Message}");
    }

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetNamedPipeClientProcessId(SafePipeHandle pipe, out uint pid);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetNamedPipeServerProcessId(SafePipeHandle pipe, out uint pid);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern SafeProcessHandle OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("kernel32.dll", EntryPoint = "QueryFullProcessImageNameW", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool QueryFullProcessImageName(SafeProcessHandle process, int flags, StringBuilder path, ref int size);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool ProcessIdToSessionId(uint pid, out uint session);
    [DllImport("advapi32.dll", SetLastError = true)]
    private static extern bool OpenProcessToken(SafeProcessHandle process, uint access, out SafeAccessTokenHandle token);
    [DllImport("advapi32.dll", SetLastError = true)]
    private static extern bool GetTokenInformation(SafeAccessTokenHandle token, int info, IntPtr buffer, int size, out int needed);
    [DllImport("advapi32.dll", EntryPoint = "GetTokenInformation", SetLastError = true)]
    private static extern bool ReadTokenInt(SafeAccessTokenHandle token, int info, out int value, int size, out int needed);
}
