using System.IO;
using System.Runtime.CompilerServices;

[assembly: InternalsVisibleTo("Workspace")]

namespace Atlas;

// One link per session. A directory report is never a command to run in the terminal.
internal sealed class DirectoryLink : IDisposable
{
    private readonly BrowserView page;
    private readonly Func<string, bool> navigate;
    private readonly bool wsl;
    private bool received;
    internal bool Received => received;
    private bool follow = true, active = true, disposed;
    private string browserPath, shellPath = "";
    private string? requested;
    private Task? following;
    internal string ShellPath => shellPath;
    internal bool OutOfSync => !Same(page.CurrentDirectory, shellPath);
    internal event Action? Changed;

    internal DirectoryLink(BrowserView page, Func<string, bool> navigate, bool wsl = false)
    {
        this.page = page;
        this.navigate = navigate;
        this.wsl = wsl;
        browserPath = page.CurrentDirectory;
        page.LocationChanged += BrowserMoved;
    }

    internal bool Follow
    {
        get => follow;
        set
        {
            follow = value;
            if (!value) StopFollowing();
            Changed?.Invoke();
        }
    }

    internal bool Active
    {
        get => active;
        set { active = value; if (!value) StopFollowing(); }
    }

    private void StopFollowing()
    {
        requested = null;
        if (following is { IsCompleted: false } && page.PendingNavigation == following)
            page.CancelNavigation();
    }

    internal Task ActivateAsync()
    {
        Active = true;
        return received ? ReportAsync(shellPath) : Task.CompletedTask;
    }

    private static bool Same(string a, string b) =>
        Path.TrimEndingDirectorySeparator(a).Equals(Path.TrimEndingDirectorySeparator(b), StringComparison.Ordinal);

    internal static bool Allowed(string path, bool wsl)
    {
        if (string.IsNullOrWhiteSpace(path) || path.Any(char.IsControl) || !Path.IsPathFullyQualified(path)) return false;
        const string wslRoot = @"\\wsl.localhost\";
        if (wsl && path.StartsWith(wslRoot, StringComparison.OrdinalIgnoreCase))
            return path[wslRoot.Length..].Split('\\')[0] is not ("" or "." or "..");
        if (!char.IsAsciiLetter(path[0]) || path[1] != ':') return false;
        try { return new DriveInfo(path[..1]).DriveType is DriveType.Fixed or DriveType.Removable or DriveType.Ram; }
        catch (IOException) { return false; }
    }

    private void BrowserMoved(string path)
    {
        if (Same(path, browserPath)) return;
        browserPath = path;
        if (active && follow && OutOfSync) SyncToBrowser();
        Changed?.Invoke();
    }

    // Submit once only. If the user is editing or running a program, leave both sides untouched.
    internal bool SyncToBrowser()
    {
        if (disposed || !active || !Allowed(page.CurrentDirectory, wsl)) return false;
        if (!OutOfSync) return true;
        if (requested != null || !navigate(page.CurrentDirectory)) return false;
        requested = page.CurrentDirectory;
        return true;
    }

    internal async Task ReportAsync(string path)
    {
        if (disposed) return;
        bool initial = !received;
        received = true;
        bool response = requested != null;
        requested = null;
        shellPath = path;
        Changed?.Invoke();
        if (initial || response || !active || !follow || !OutOfSync || !Allowed(path, wsl)) return;
        if (!page.PendingNavigation.IsCompleted && page.PendingNavigation != following) return;
        following = page.NavigateAsync(path);
        await following;
        if (!disposed) Changed?.Invoke();
    }

    public void Dispose()
    {
        disposed = true;
        StopFollowing();
        page.LocationChanged -= BrowserMoved;
        Changed = null;
    }
}
