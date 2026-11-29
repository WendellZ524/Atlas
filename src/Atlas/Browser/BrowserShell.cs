using System.IO;
using System.Runtime.InteropServices;

namespace Atlas;

// The Shell owns cross-volume moves, conflicts, progress dialogs and Recycle Bin integration.
internal static class BrowserShell
{
    [ComImport, Guid("43826D1E-E718-42EE-BC55-A1E261C37BFE"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IShellItem { }

    [ComImport, Guid("947AAB5F-0A5C-4C13-B4D6-4BF7836FC9F8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IFileOperation
    {
        void Advise(nint sink, out uint cookie);
        void Unadvise(uint cookie);
        void SetOperationFlags(uint flags);
        void SetProgressMessage([MarshalAs(UnmanagedType.LPWStr)] string message);
        void SetProgressDialog(nint dialog);
        void SetProperties(nint properties);
        void SetOwnerWindow(nint owner);
        void ApplyPropertiesToItem(IShellItem item);
        void ApplyPropertiesToItems(nint items);
        void RenameItem(IShellItem item, [MarshalAs(UnmanagedType.LPWStr)] string name, nint sink);
        void RenameItems(nint items, [MarshalAs(UnmanagedType.LPWStr)] string name);
        void MoveItem(IShellItem item, IShellItem destination, [MarshalAs(UnmanagedType.LPWStr)] string? name, nint sink);
        void MoveItems(nint items, IShellItem destination);
        void CopyItem(IShellItem item, IShellItem destination, [MarshalAs(UnmanagedType.LPWStr)] string? name, nint sink);
        void CopyItems(nint items, IShellItem destination);
        void DeleteItem(IShellItem item, nint sink);
        void DeleteItems(nint items);
        void NewItem(IShellItem destination, uint attributes, [MarshalAs(UnmanagedType.LPWStr)] string name,
            [MarshalAs(UnmanagedType.LPWStr)] string? template, nint sink);
        void PerformOperations();
        void GetAnyOperationsAborted([MarshalAs(UnmanagedType.Bool)] out bool aborted);
    }

    [DllImport("shell32.dll", CharSet = CharSet.Unicode, PreserveSig = false)]
    private static extern void SHCreateItemFromParsingName(string path, nint bindContext, ref Guid iid,
        [MarshalAs(UnmanagedType.Interface)] out IShellItem item);

    private static IShellItem GetItem(string path)
    {
        var iid = typeof(IShellItem).GUID;
        SHCreateItemFromParsingName(path, 0, ref iid, out var item);
        return item;
    }

    internal static Task<bool> RunAsync(string[] paths, string? destination, nint owner)
    {
        var completion = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        var thread = new Thread(() =>
        {
            try { completion.SetResult(Run(paths, destination, owner)); }
            catch (Exception ex) { completion.SetException(ex); }
        }) { IsBackground = true, Name = "Atlas Shell" };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        return completion.Task;
    }

    private static bool Run(string[] paths, string? destination, nint owner)
    {
        const uint addUndoRecord = 0x20000000, recycleOnDelete = 0x00080000, warnBeforePermanentDelete = 0x4000;
        var clsid = new Guid("3AD05575-8857-4850-9277-11B85BDB8E09");
        var operation = (IFileOperation)Activator.CreateInstance(Type.GetTypeFromCLSID(clsid, true)!)!;
        IShellItem? folder = null;
        try
        {
            operation.SetOwnerWindow(owner);
            operation.SetOperationFlags(destination is null
                ? addUndoRecord | recycleOnDelete | warnBeforePermanentDelete : addUndoRecord);
            if (destination is not null) folder = GetItem(destination);
            foreach (var raw in paths.Distinct(StringComparer.OrdinalIgnoreCase))
            {
                if (!Path.IsPathFullyQualified(raw)) throw new IOException("文件路径必须为完整路径。");
                string path = Path.TrimEndingDirectorySeparator(Path.GetFullPath(raw));
                if (Path.GetPathRoot(path) is string root && BrowserFiles.SamePath(root, path))
                    throw new IOException("驱动器根目录无法进行此操作。");
                if (destination is not null)
                {
                    var target = Path.Combine(destination, Path.GetFileName(path));
                    if (BrowserFiles.SamePath(path, target) || BrowserFiles.SamePath(path, destination)
                        || destination.StartsWith(path + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase))
                        throw new IOException("请选择其他目录。无法将项目移到自身或其子目录。");
                    if (Path.Exists(target))
                        throw new IOException($"目标位置已有同名项目：{target}");
                }
                var source = GetItem(path);
                try
                {
                    if (folder is null) operation.DeleteItem(source, 0);
                    else operation.MoveItem(source, folder, null, 0);
                }
                finally { Marshal.ReleaseComObject(source); }
            }
            operation.PerformOperations();
            operation.GetAnyOperationsAborted(out bool aborted);
            return !aborted;
        }
        finally
        {
            if (folder is not null) Marshal.ReleaseComObject(folder);
            Marshal.ReleaseComObject(operation);
        }
    }
}
