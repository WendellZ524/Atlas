using Atlas;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;

internal static class Program
{
    [STAThread]
    static int Main(string[] args)
    {
        var app = new App { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        Application.LoadComponent(app, new Uri("/Atlas;component/App.xaml", UriKind.Relative));
        int code = 1;
        app.Dispatcher.InvokeAsync(async () =>
        {
            var temp = Directory.CreateTempSubdirectory("AtlasDock-");
            try
            {
                await CheckLinks(temp.FullName);
                await CheckPanes(temp.FullName);
                if (args.Contains("--desktop")) await CheckDock();
                code = 0;
            }
            catch (Exception e) { Console.Error.WriteLine(e); }
            finally { app.Shutdown(); }
        });
        app.Run();
        return code;
    }

    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    private static async Task Wait(Func<bool> ready, string message)
    {
        for (int i = 0; i < 400; i++)
        {
            if (ready()) return;
            await Task.Delay(50);
        }
        throw new TimeoutException(message);
    }

    static async Task CheckPanes(string root)
    {
        Directory.CreateDirectory(root);
        var panes = new BrowserPanes();
        var first = panes.Current;
        await first.NavigateAsync(root);
        await panes.ToggleAsync();
        var second = panes.Current;
        Check(second != first && second.CurrentDirectory == root, "Second pane must start at current folder");
        string sub = Directory.CreateDirectory(Path.Combine(root, "pane 2")).FullName;
        await second.NavigateAsync(sub);
        Check(first.CurrentDirectory == root, "Pane navigation leaked");
        await panes.ToggleAsync();
        Check(!panes.Split && panes.Current == second && second.CurrentDirectory == sub, "Collapse lost active pane");
        await panes.ToggleAsync();
        Check(panes.Split && panes.Current == first && first.CurrentDirectory == root, "Restore lost hidden pane");
        panes.SwitchFocus();
        Check(panes.Current == second && second.CurrentDirectory == sub, "Focus did not move to other folder");
        var host = new Window { Content = panes, ShowInTaskbar = false, ShowActivated = false };
        host.Show();
        bool HasSource() => first.Active.FilesGrid.Items.Cast<BrowserItem>().Any(i => i.Name == "move.txt");
        string source = Path.Combine(root, "move.txt");
        string target = Path.Combine(sub, "move.txt");
        File.WriteAllText(source, "fixture");
        await first.NavigateAsync(root);
        Check(HasSource(), "Fixture missing");
        Check(await second.Active.ShellAction([source], sub, "移动"), "Shell move failed");
        Check(!HasSource() && panes.Current == second && second.Active.FilesGrid.Items.Count == 1, "Visible source stale or focus stolen");
        File.Move(target, source);
        await first.NavigateAsync(root);
        await panes.ToggleAsync();
        Check(await second.Active.ShellAction([source], sub, "移动"), "Second move failed");
        Check(HasSource(), "Collapsed pane should defer refresh");
        await panes.ToggleAsync();
        Check(!HasSource(), "Restored source stale");
        host.Close();
        File.Delete(target);
        Directory.Delete(sub);
        Directory.Delete(root);
        Console.WriteLine("PASS independent panes, active folder, collapse and restore");
    }

    [DllImport("user32.dll")]
    static extern bool GetKeyboardState([Out] byte[] state);

    [DllImport("user32.dll")]
    static extern bool SetKeyboardState(byte[] state);

    static bool HandlesCtrlC(UIElement view)
    {
        // Only the test thread sees this modifier. Restore it before the next dispatcher turn.
        var previous = new byte[256];
        Check(GetKeyboardState(previous), "Could not read test keyboard state");
        var ctrl = new byte[256];
        ctrl[KeyInterop.VirtualKeyFromKey(Key.LeftCtrl)] = ctrl[0x11] = 0x80;
        try
        {
            Check(SetKeyboardState(ctrl) && Keyboard.Modifiers == ModifierKeys.Control, "Could not simulate Ctrl");
            var key = new KeyEventArgs(Keyboard.PrimaryDevice, PresentationSource.FromVisual(view), Environment.TickCount, Key.C)
                { RoutedEvent = Keyboard.PreviewKeyDownEvent };
            view.RaiseEvent(key);
            return key.Handled;
        }
        finally { Check(SetKeyboardState(previous), "Could not restore test keyboard state"); }
    }

    static async Task CheckDock()
    {
        var root = Directory.CreateTempSubdirectory("AtlasDockUI-");
        string folder = root.CreateSubdirectory("中文 [1] & 100%TEMP%").FullName;
        var window = new MainWindow(root.FullName);
        window.Show();
        try
        {
            var panes = (BrowserPanes)((ContentControl)window.FindName("Surface")).Content;
            var tabs = panes.Current;
            await Wait(() => tabs.CurrentDirectory == root.FullName, "initial navigation");
            var tab = tabs.Active;
            Check(tab.DockHost.Content is null, "Shell process created eagerly");
            var toggle = (Button)window.FindName("TerminalButton");
            void Click(Button b) => b.RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
            var split = (Button)window.FindName("SplitButton");
            Click(split);
            await Wait(() => panes.Split && panes.Current != tabs && panes.Current.CurrentDirectory == root.FullName, "split button");
            window.Width = 920;
            window.Height = 640;
            window.UpdateLayout();
            Check(panes.ActualWidth <= ((ContentControl)window.FindName("Surface")).ActualWidth + 1,
                "Split layout overflowed the smaller window");
            foreach (var side in panes.Both)
            {
                var search = (TextBox)side.Active.FindName("Search");
                Check(search.ActualWidth > 80 && search.TranslatePoint(new Point(search.ActualWidth,0), window).X < window.ActualWidth,
                    "Narrow pane clipped its filter");
            }
            window.Width = 1240;
            window.Height = 810;
            await panes.Current.NavigateAsync(folder);
            var ancestor = (Button)panes.Current.Active.FindName("Ancestors");
            Click(ancestor);
            var menu = ancestor.ContextMenu!;
            Check(menu.IsOpen && menu.Items.Count >= 2, "Missing parent folder in address menu");
            ((MenuItem)menu.Items[1]).RaiseEvent(new RoutedEventArgs(MenuItem.ClickEvent));
            menu.IsOpen = false;
            await Wait(() => panes.Current.CurrentDirectory == root.FullName, "address menu navigation");
            await panes.Current.NavigateAsync(folder);
            panes.SwitchFocus();
            tabs.Active.FilesGrid.SelectedIndex = 0;
            Click((Button)tabs.Active.FindName("CopyTo"));
            var copy = (TransferView)window.Surface.Content;
            Check(copy.DestinationBox.Text == folder && !copy.IsBusy, "Opposite folder should be proposed without copying");
            window.BrowserMode.IsChecked = true;
            Click(split);
            Check(!panes.Split && panes.Current == tabs && tabs.CurrentDirectory == root.FullName, "split collapsed wrong side");
            Click(toggle);
            var dock = (TerminalPane)tab.DockHost.Content!;
            await Wait(() => dock.CurrentSession?.IsIdle == true && dock.CurrentPath == root.FullName, "terminal prompt");
            var first = dock.CurrentSession!;
            var previous = tab.FilesRow.Height;
            Click(dock.MaximizeSession);
            Check(tab.FilesRow.Height.Value == 0 && dock.Expanded, "Terminal did not maximize");
            Click(dock.MaximizeSession);
            Check(tab.FilesRow.Height == previous, "Terminal did not restore split ratio");
            Click(dock.MaximizeSession);
            Click(toggle);
            Check(!dock.Expanded && first.IsIdle, "collapse stopped the process");
            Click(toggle);
            await tabs.NavigateAsync(folder);
            await Wait(() => dock.CurrentPath == folder && first.IsIdle, "file navigation to shell");
            var screen = (TerminalSurface)dock.Screens.Children[0];
            var view = (Microsoft.Web.WebView2.Wpf.WebView2)screen.Content;
            // Simulate the native WebView forwarding a key while WPF still points at the list.
            // Keep the folder empty so even a regression cannot show a modal delete prompt.
            tab.FileList.Focus();
            Check(tab.Selection.Count == 0, "expected an empty test folder");
            Check(HandlesCtrlC(tab.FileList), "File list did not handle Ctrl+C");
            Check(!HandlesCtrlC(view), "Browser intercepted Ctrl+C from WebView2");
            var delete = new KeyEventArgs(Keyboard.PrimaryDevice, PresentationSource.FromVisual(view), Environment.TickCount, Key.Delete)
                { RoutedEvent = Keyboard.PreviewKeyDownEvent };
            view.RaiseEvent(delete);
            Check(!delete.Handled, "Browser intercepted Delete from WebView2");
            screen.FocusTerminal();

            var web = view.CoreWebView2;
            async Task Press(string key, int windowsVirtualKeyCode, string? code = null, int modifiers = 0)
            {
                foreach (string type in new[] { "keyDown", "keyUp" })
                    await web.CallDevToolsProtocolMethodAsync("Input.dispatchKeyEvent",
                        System.Text.Json.JsonSerializer.Serialize(new { type, key, code = code ?? key, windowsVirtualKeyCode, modifiers }));
            }
            await web.CallDevToolsProtocolMethodAsync("Input.insertText", """{"text":"cd ..x"}""");
            await Wait(() => !first.IsIdle, "keyboard input did not reach shell");
            await Press("ArrowLeft", 37);
            await Press("Delete", 46);
            await Press("Enter", 13);
            await Wait(() => tabs.CurrentDirectory == root.FullName && first.IsIdle, "Delete must turn cd ..x into cd .. before shell navigation");
            Console.WriteLine("PASS WebView2 Delete reaches shell editing without a browser shortcut");
            foreach (var type in new[] { "dragEnter", "dragOver", "drop" })
            {
                var data = new { items = Array.Empty<object>(), files = new[] { folder }, dragOperationsMask = 1 };
                await web.CallDevToolsProtocolMethodAsync("Input.dispatchDragEvent",
                    System.Text.Json.JsonSerializer.Serialize(new { type, x = 40, y = 40, data }));
            }
            await Wait(() => !first.IsIdle, "drop did not insert a path");
            await Task.Delay(200);
            Check(tabs.CurrentDirectory == root.FullName && !first.IsIdle, "drop submitted the command");
            // Exercise xterm keyboard translation through the live pseudoconsole.
            int interrupts = 0;
            screen.Input += input => interrupts += input.Count(c => c == '\x03');
            async Task Interrupt(string scenario)
            {
                int before = interrupts;
                var timer = System.Diagnostics.Stopwatch.StartNew();
                await Press("c", 67, "KeyC", modifiers: 2);
                await Wait(() => first.IsIdle, $"Ctrl+C did not restore a prompt during {scenario}");
                Check(interrupts == before + 1 && timer.Elapsed < TimeSpan.FromSeconds(3),
                    $"Expected one prompt interrupt during {scenario}");
            }
            await Interrupt("unsubmitted input");
            string command = ShellPreference.Current.Read(ShellSession.Available) is "Git Bash" or "WSL Bash"
                ? "sleep 8" : "Start-Sleep 8";
            await web.CallDevToolsProtocolMethodAsync("Input.insertText",
                System.Text.Json.JsonSerializer.Serialize(new { text = command }));
            await Press("Enter", 13);
            await Task.Delay(400);
            Check(!first.IsIdle, "Expected a running foreground command");
            await Interrupt("foreground command");
            Console.WriteLine("PASS Ctrl+C cancels unsubmitted input and interrupts a foreground command");
            await tabs.OpenNewTabAsync();
            Check(tabs.Active.DockHost.Content is null, "new page inherited a terminal");
            Click(toggle);
            var other = (TerminalPane)tabs.Active.DockHost.Content!;
            await Wait(() => other.CurrentSession?.IsIdle == true, "second terminal prompt");
            Check(other.CurrentSession != first, "tabs share terminal sessions");
            await tabs.NavigateAsync(folder);
            await Wait(() => other.CurrentPath == folder && other.CurrentSession!.IsIdle, "second page sync");
            Check(dock.CurrentPath == root.FullName, "first terminal changed directory");
            tabs.CloseActiveTab();
            Check(other.CurrentSession is null && tabs.Active == tab, "closing a tab leaked the terminal");
            Click((Button)dock.FindName("NewSession"));
            await Wait(() => dock.CurrentSession != first && dock.CurrentSession?.IsIdle == true, "second shell");
            Click((Button)dock.FindName("EndSession"));
            Check(dock.CurrentSession == first, "previous session not restored");
            foreach (string name in ShellSession.Available)
            {
                Check(dock.Open(name), "failed to open " + name);
                var current = dock.CurrentSession!;
                await Wait(() => current.IsIdle && dock.CurrentPath == root.FullName, "real prompt " + name);
                await tabs.NavigateAsync(folder);
                await Wait(() => dock.CurrentPath == folder && current.IsIdle, "reverse sync " + name);
                current.Write("cd ..\r");
                await Wait(() => tabs.CurrentDirectory == root.FullName && current.IsIdle, "forward sync " + name);
                Click(dock.EndSession);
                Console.WriteLine("PASS integrated " + name);
            }
            Console.WriteLine("PASS real WPF terminal, two-way navigation, collapse, session selection and tab lifetime");
        }
        finally
        {
            window.DisposeTerminals();
            window.Close();
            Directory.Delete(folder);
            root.Delete();
        }
    }

    static async Task CheckLinks(string root)
    {
        var preferencePath = Path.Combine(root, "prefs", "terminal.txt");
        var choices = new[] { "Git Bash", "PowerShell 7" };
        var preference = new ShellPreference(preferencePath);
        Check(preference.Read(choices) == "Git Bash", "First run did not prefer Bash");
        preference.Save("PowerShell 7");
        Check(new ShellPreference(preferencePath).Read(choices) == "PowerShell 7", "Provider choice not remembered");
        Check(preference.Read(["Git Bash"]) == "Git Bash", "Missing shell did not fall back");
        File.WriteAllText(preferencePath, "C:/untrusted.exe");
        Check(preference.Read(choices) == "Git Bash", "Unrecognized engine accepted");
        File.Delete(preferencePath);
        Directory.Delete(Path.GetDirectoryName(preferencePath)!);
        Console.WriteLine("PASS saved engine preference, fallback and rejection of unrecognized settings");
        var tabs = new BrowserTabs();
        await tabs.NavigateAsync(root);
        var page = tabs.Active;
        string literal = Directory.CreateDirectory(Path.Combine(root, "100%TEMP% [1] 中文")).FullName;
        string other = Directory.CreateDirectory(Path.Combine(root, "other")).FullName;
        var sends = new List<string>();
        bool idle = true;
        using var link = new DirectoryLink(page, path =>
        {
            if (idle) sends.Add(path);
            return idle;
        });
        await link.ReportAsync(root);
        await link.ReportAsync(literal);
        Check(page.CurrentDirectory == literal && sends.Count == 0, "Shell cd must not echo back");
        await page.NavigateAsync(other);
        Check(sends.SequenceEqual([other]), "Committed navigation did not reach shell");
        await link.ReportAsync(other);
        link.Active = false;
        await link.ReportAsync(literal);
        Check(page.CurrentDirectory == other, "Inactive shell changed browser");
        await link.ActivateAsync();
        Check(page.CurrentDirectory == literal && sends.Count == 1, "Reactivating did not restore the session directory");
        idle = false;
        await page.NavigateAsync(root);
        Check(sends.Count == 1 && link.OutOfSync, "Busy shell received input");
        idle = true;
        link.Follow = false;
        await link.ReportAsync(literal);
        Check(page.CurrentDirectory == root, "Unlinked shell changed browser");
        await page.NavigateAsync(other);
        Check(sends.Count == 1 && page.CurrentDirectory == other, "Unlinked navigation crossed sides");
        link.Follow = true;
        await link.ReportAsync(other);
        await tabs.OpenNewTabAsync();
        await link.ReportAsync(root);
        Check(page.CurrentDirectory == root && tabs.CurrentDirectory == other, "Background tab changed foreground");
        await link.ReportAsync(Path.Combine(root,"missing"));
        Check(page.CurrentDirectory == root && link.OutOfSync, "Invalid path changed browser state");
        Check(!DirectoryLink.Allowed(@"\\not-a-local-drive\share", false) &&
              !DirectoryLink.Allowed(@"\\?\UNC\server\share", true) &&
              !DirectoryLink.Allowed(@"\\wsl.localhost\Ubuntu\home", false) &&
              !DirectoryLink.Allowed("relative", false), "Invalid shell directory accepted");
        Console.WriteLine("PASS tab isolation, literal directories, no echo, busy, unlink and invalid path");
        Directory.Delete(literal);
        Directory.Delete(other);
        Directory.Delete(root);
    }
}
