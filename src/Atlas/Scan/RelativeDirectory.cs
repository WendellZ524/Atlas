using System.IO;
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;

namespace Atlas.Scan;

// The scan owns root for the lifetime of all workers. On redirectors, a relative open
// can be sent as a fresh share-relative path. Keep each verified ancestor protected
// from replacement for the lifetime of its batch.
internal sealed class RelativeDirectory(SafeFileHandle root, bool localNtfs) : IDisposable
{
    internal RelativeDirectory(SafeFileHandle root) : this(root, DirectoryReader.IsLocalNtfs(root)) { }
    internal SafeFileHandle Root => root;
    private SafeFileHandle? parent;
    private List<SafeFileHandle> guards = [];
    private string? lastParent, lastRequestedParent;
    private NativeMethods.UnicodeName[]? nameHeader;
    private char[]? nameText;
    private NativeMethods.ObjectAttributes attributes;
    private bool omitDontReparse;

    internal SafeFileHandle? OpenChild(string parentPath, string name, out int error)
    {
        if (!ValidComponent(name)) { error = 123; return null; }
        if (localNtfs && !omitDontReparse && parentPath.Length != 0 &&
            !ReferenceEquals(lastParent, parentPath) && !ReferenceEquals(lastRequestedParent, parentPath) &&
            parentPath.Length <= 32766 - name.Length)
        {
            // A singleton branch needs only one system call. Open its validated relative
            // path under the root. Acquire a reusable parent only on the next sibling.
            lastRequestedParent = parentPath;
            if (!ValidPath(parentPath)) { error = 123; return null; }
            var direct = OpenName(root, parentPath, out error, strictOnly: true, finalName: name);
            if (direct != null || !omitDontReparse) return direct;
        }
        lastRequestedParent = parentPath;
        var baseDirectory = GetParent(parentPath, out error);
        return baseDirectory == null ? null : OpenName(baseDirectory, name, out error);
    }

    private SafeFileHandle? GetParent(string path, out int error)
    {
        error = 0;
        if (path.Length == 0) return root;
        if (ReferenceEquals(path, lastParent)) return localNtfs ? parent : guards[^1];

        var current = root;
        ReadOnlySpan<char> rest = path;
        if (localNtfs && parent != null && lastParent != null && path.StartsWith(lastParent, StringComparison.Ordinal) &&
            path.Length > lastParent.Length && path[lastParent.Length] == Path.DirectorySeparatorChar)
        {
            current = parent;
            rest = rest[(lastParent.Length + 1)..];
        }
        if (localNtfs && !omitDontReparse && rest.Length <= 32767)
        {
            if (!ValidPath(rest)) { error = 123; return null; }
            var direct = OpenName(current, rest, out error, strictOnly: true);
            if (direct != null)
            {
                parent?.Dispose();
                parent = direct;
                lastParent = path;
                return parent;
            }
            if (!omitDontReparse) return null;
        }
        List<SafeFileHandle>? newGuards = localNtfs ? null : [];
        SafeFileHandle? owned = null;
        try
        {
            while (true)
            {
                int separator = rest.IndexOf(Path.DirectorySeparatorChar);
                var part = separator < 0 ? rest : rest[..separator];
                if (!ValidComponent(part)) { error = 123; return null; }
                var next = OpenName(current, part, out error);
                if (next == null) return null;
                if (newGuards == null)
                {
                    owned?.Dispose();
                    owned = next;
                }
                else newGuards.Add(next);
                current = next;
                if (separator < 0) break;
                rest = rest[(separator + 1)..];
            }
            parent?.Dispose();
            parent = owned;
            owned = null;
            lastParent = path;
            if (newGuards != null)
            {
                DisposeGuards(guards);
                guards = newGuards;
                newGuards = null;
            }
            return current;
        }
        finally
        {
            owned?.Dispose();
            if (newGuards != null) DisposeGuards(newGuards);
        }
    }

    private static bool ValidComponent(ReadOnlySpan<char> name) =>
        name.Length is > 0 and <= 255 && !name.SequenceEqual(".") && !name.SequenceEqual("..") &&
        name.IndexOfAny("\\/:\0") < 0;

    private static bool ValidPath(ReadOnlySpan<char> path)
    {
        foreach (var component in path.Split(Path.DirectorySeparatorChar))
            if (!ValidComponent(path[component])) return false;
        return !path.IsEmpty;
    }

    private SafeFileHandle? OpenName(SafeFileHandle from, ReadOnlySpan<char> name, out int error,
        bool strictOnly = false, string? finalName = null)
    {
        if (nameHeader == null)
        {
            nameHeader = GC.AllocateArray<NativeMethods.UnicodeName>(1, pinned: true);
            attributes.Length = Marshal.SizeOf<NativeMethods.ObjectAttributes>();
            attributes.Name = Marshal.UnsafeAddrOfPinnedArrayElement(nameHeader, 0);
        }
        int length = name.Length + (finalName == null ? 0 : finalName.Length + 1);
        if (length > 32767) { error = 206; return null; }
        if (nameText == null || nameText.Length < length)
        {
            int capacity = Math.Clamp(Math.Max(length, (nameText?.Length ?? 128) * 2), 256, 32767);
            nameText = GC.AllocateArray<char>(capacity, pinned: true);
            nameHeader[0].Buffer = Marshal.UnsafeAddrOfPinnedArrayElement(nameText, 0);
            nameHeader[0].MaximumLength = (ushort)(capacity * sizeof(char));
        }
        name.CopyTo(nameText);
        if (finalName != null)
        {
            nameText[name.Length] = Path.DirectorySeparatorChar;
            finalName.CopyTo(nameText.AsSpan(name.Length + 1));
        }
        nameHeader[0].Length = (ushort)(length * sizeof(char));
        attributes.Root = from.DangerousGetHandle();
        const uint listAndSync = 0x00100001, readAttributes = 0x80, shareAll = 7, shareReadWrite = 3;
        const uint directoryFile = 1, synchronous = 0x20, openForBackup = 0x4000, openReparsePoint = 0x00200000;
        const uint caseInsensitive = 0x40, dontReparse = 0x1000;
        while (true)
        {
            attributes.Flags = caseInsensitive | (omitDontReparse ? 0u : dontReparse);
            bool strictLocalOpen = localNtfs && !omitDontReparse;
            uint options = synchronous | openForBackup | (strictLocalOpen ? directoryFile : openReparsePoint);
            int status = NativeMethods.NtOpenFile(out var child, strictLocalOpen ? listAndSync : listAndSync | readAttributes,
                in attributes, out _, localNtfs ? shareAll : shareReadWrite, options);
            GC.KeepAlive(from);
            GC.KeepAlive(this);
            if (status >= 0)
            {
                // A server can ignore OBJ_DONT_REPARSE. OPEN_REPARSE_POINT applied to one
                // component opens the link itself; the same handle must pass this check.
                error = strictLocalOpen ? 0 : DirectoryReader.CheckDirectory(child);
                if (error == 0) return child;
                child.Dispose();
                return null;
            }
            child.Dispose();
            error = NativeMethods.RtlNtStatusToDosError(status);
            if (omitDontReparse || !NativeMethods.Unsupported(error)) return null;
            omitDontReparse = true;
            // Only the component-by-component caller can retry without OBJ_DONT_REPARSE.
            if (strictOnly) return null;
        }
    }

    private static void DisposeGuards(List<SafeFileHandle> handles)
    {
        for (int i = handles.Count - 1; i >= 0; i--) handles[i].Dispose();
    }

    public void Dispose()
    {
        parent?.Dispose();
        DisposeGuards(guards);
    }
}
