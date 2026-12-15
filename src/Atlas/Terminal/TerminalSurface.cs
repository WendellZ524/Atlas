using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.Wpf;
using System.IO;
using System.Text;
using System.Windows;
using System.Windows.Controls;

namespace Atlas;

internal sealed class TerminalSurface : UserControl, IDisposable
{
    public event Action<string>? Input, Failed, CopyRequested;
    public event Action<int, int>? Resized;
    public event Action? ToggleRequested;
    public event Action<string[]>? FilesDropped;
    private bool focusPending;
    private readonly System.Windows.Threading.DispatcherTimer timeout = new() { Interval = TimeSpan.FromSeconds(20) };

    private readonly WebView2 view = new()
    {
        CreationProperties = new()
        {
            UserDataFolder = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Atlas", "Terminal")
        },
        DefaultBackgroundColor = System.Drawing.Color.FromArgb(17, 24, 39)
    };
    private readonly StringBuilder pending = new();
    private bool ready, stopped;

    public TerminalSurface()
    {
        Content = view;
        timeout.Tick += (_, _) => Fail("终端初始化超时");
        Loaded += Start;
        Loaded += (_, _) => { if (focusPending) FocusTerminal(); };
        IsVisibleChanged += (_, _) => { if (focusPending) FocusTerminal(); };
    }

    private static string Read(string name)
    {
        using var reader = new StreamReader(typeof(TerminalSurface).Assembly.GetManifestResourceStream("Atlas." + name)!);
        return reader.ReadToEnd();
    }

    private async void Start(object sender, RoutedEventArgs args)
    {
        Loaded -= Start;
        if (stopped) return;
        try
        {
            timeout.Start();
            await view.EnsureCoreWebView2Async();
            if (stopped) return;
            var core = view.CoreWebView2;
            core.Settings.AreHostObjectsAllowed = false;
            core.Settings.AreBrowserAcceleratorKeysEnabled = false;
            core.Settings.AreDefaultContextMenusEnabled = false;
            core.Settings.AreDevToolsEnabled = false;
            core.Settings.IsZoomControlEnabled = false;
            bool first = true;
            core.NavigationStarting += (_, e) =>
            {
                e.Cancel = !first || !e.Uri.StartsWith("data:text/html;", StringComparison.OrdinalIgnoreCase);
                first = false;
            };
            core.NavigationCompleted += (_, e) => { if (!e.IsSuccess) Fail(e.WebErrorStatus.ToString()); };
            core.NewWindowRequested += (_, e) => e.Handled = true;
            core.PermissionRequested += (_, e) => e.State = CoreWebView2PermissionState.Deny;
            core.ProcessFailed += (_, e) => Fail(e.ProcessFailedKind.ToString());
            core.WebMessageReceived += Receive;
            var nonce = Convert.ToBase64String(System.Security.Cryptography.RandomNumberGenerator.GetBytes(18));
            core.NavigateToString($$"""
                <!doctype html><meta charset="utf-8">
                <meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'nonce-{{nonce}}'; base-uri 'none'">
                <style>{{Read("xterm.css")}}
                body { margin:0; padding:6px; height:100vh; box-sizing:border-box; overflow:hidden; background:#111827 }
                </style><body><script nonce="{{nonce}}">{{Read("xterm.js")}}
                </script><script nonce="{{nonce}}">{{Read("addon-fit.js")}}
                </script><script nonce="{{nonce}}">{{Read("bridge.js")}}
                </script></body>
                """);
        }
        catch (Exception e) { Fail(e.Message); }
    }

    private void Receive(object? sender, CoreWebView2WebMessageReceivedEventArgs args)
    {
        if (stopped) return;
        var message = args.TryGetWebMessageAsString();
        if (message == "toggle") ToggleRequested?.Invoke();
        if (message == "drop")
        {
            var paths = args.AdditionalObjects.OfType<CoreWebView2File>().Select(f => f.Path)
                .Where(p => Path.IsPathFullyQualified(p) && !p.Any(char.IsControl)).ToArray();
            if (paths.Length > 0) FilesDropped?.Invoke(paths);
        }
        if (message.StartsWith("copy:", StringComparison.Ordinal) && message.Length > 5)
            CopyRequested?.Invoke(message[5..]);
        if (message == "paste")
        {
            try { view.CoreWebView2.PostWebMessageAsString("p" + Clipboard.GetText()); }
            catch (System.Runtime.InteropServices.COMException) { /* Clipboard locked by another application. */ }
        }
        if (message.StartsWith('i')) Input?.Invoke(message[1..]);
        if (message.StartsWith('r') && message[1..].Split(',') is [var width, var height]
            && int.TryParse(width, out int cols) && int.TryParse(height, out int rows))
        {
            timeout.Stop();
            ready = true;
            if (focusPending) FocusTerminal();
            if (pending.Length > 0) Append(pending.ToString());
            pending.Clear();
            Resized?.Invoke(cols, rows);
        }
    }

    public void Append(string vt)
    {
        if (stopped) return;
        if (!ready) pending.Append(vt);
        else view.CoreWebView2.PostWebMessageAsString("w" + vt);
    }

    public void FocusTerminal()
    {
        if (stopped) return;
        focusPending = !ready || !IsLoaded || !IsVisible;
        if (focusPending) return;
        view.Focus();
        view.CoreWebView2.PostWebMessageAsString("f");
    }

    private void Fail(string message)
    {
        if (stopped) return;
        timeout.Stop();
        stopped = true;
        Failed?.Invoke(message);
    }

    public void Dispose()
    {
        timeout.Stop();
        stopped = true;
        view.Dispose();
    }
}
