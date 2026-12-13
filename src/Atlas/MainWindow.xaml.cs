using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;

namespace Atlas;

public partial class MainWindow : Window
{
    private readonly BrowserPanes panes = new();
    private BrowserTabs browser => panes.Current;
    private readonly TransferView transfer = new();
    private readonly ScanView scan = new();
    private readonly StorageView storage = new();
    private readonly string? startPath;
    private bool shuttingDown;
    private bool allowClose;

    public MainWindow(string? startPath) : this(startPath, Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Atlas", "theme.txt")) { }

    public MainWindow(string? startPath, string themePath)
    {
        this.startPath = startPath;
        this.themePath = themePath;
        InitializeComponent();
        ApplyTheme(ReadDarkMode());
        var workArea = SystemParameters.WorkArea;
        MinWidth = Math.Min(MinWidth, workArea.Width);
        MinHeight = Math.Min(MinHeight, workArea.Height);
        Width = Math.Min(Width, workArea.Width);
        Height = Math.Min(Height, workArea.Height);

        foreach (var tabs in panes.Both) WireTabs(tabs);
        Closed += (_, _) => DisposeTerminals();
        panes.Changed += UpdateHeading;
        SplitButton.Click += async (_, _) => await TogglePanesAsync();
        ActivityButton.Click += (_, _) =>
        {
            TransferMode.IsChecked = true;
            ActivityButton.Visibility = Visibility.Collapsed;
        };
        transfer.ActivityChanged += status =>
        {
            ActivityButton.Content = new TextBlock { Text = status, TextTrimming = TextTrimming.CharacterEllipsis };
            ActivityButton.ToolTip = status + " · 打开传输详情";
            ActivityButton.Visibility = TransferMode.IsChecked == true ? Visibility.Collapsed : Visibility.Visible;
        };
        storage.ScanRequested += StartScan;
        storage.BrowseRequested += async path =>
        {
            BrowserMode.IsChecked = true;
            await browser.NavigateAsync(path);
        };
        scan.RevealRequested += async path =>
        {
            BrowserMode.IsChecked = true;
            await OpenLocationAsync(path, reveal: true);
        };
        transfer.FilesChanged += async destination =>
        {
            if (shuttingDown) return;
            await panes.TargetChangedAsync(destination, BrowserMode.IsChecked == true);
        };
        Places.ItemsSource = GetPlaces();
        BrowserMode.IsChecked = true;
    }

    private void WireTabs(BrowserTabs tabs)
    {
        tabs.CanCloseTab = page => page.DockHost.Content is not TerminalPane { HasWork: true } pane || pane.ConfirmStop();
        tabs.TabClosed += page =>
        {
            if (page.DockHost.Content is TerminalPane pane)
            {
                terminals.Remove(pane);
                pane.Dispose();
            }
        };
        tabs.CopyRequested += (sources, destination) =>
        {
            if (destination == null && panes.Split)
            {
                var opposite = panes.Both.First(t => t != tabs).CurrentDirectory;
                if (!string.Equals(opposite, tabs.CurrentDirectory, StringComparison.OrdinalIgnoreCase))
                    destination = opposite;
            }
            transfer.Prepare(sources, destination);
            TransferMode.IsChecked = true;
        };
        tabs.ScanRequested += StartScan;
    }

    private async Task TogglePanesAsync()
    {
        BrowserMode.IsChecked = true;
        await panes.ToggleAsync();
    }

    private async void StartScan(string path)
    {
        ScanMode.IsChecked = true;
        await scan.ScanAsync(path);
    }

    private async void WindowLoaded(object sender, RoutedEventArgs e)
    {
        _ = RefreshDrivesAsync();
        var initial = startPath ?? Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments);
        if (string.IsNullOrWhiteSpace(initial)) initial = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        await OpenLocationAsync(initial);
    }

    private async Task OpenLocationAsync(string path, bool reveal = false)
    {
        try
        {
            string fullPath = Path.GetFullPath(path);
            string? parent = Path.GetDirectoryName(fullPath);
            if (parent != null && (reveal || File.Exists(fullPath)))
                await browser.NavigateAsync(parent, fullPath);
            else
                await browser.NavigateAsync(fullPath);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException)
        {
            MessageBox.Show(this, ex.Message, "无法打开位置", MessageBoxButton.OK, MessageBoxImage.Information);
        }
    }

    private async void ModeChecked(object sender, RoutedEventArgs e)
    {
        Surface.Content = sender == BrowserMode ? panes : sender == TransferMode ? transfer : sender == StorageMode ? storage : scan;
        UpdateHeading();
        if (sender == BrowserMode) await panes.RefreshAsync();
        if (sender == TransferMode) ActivityButton.Visibility = Visibility.Collapsed;
        else if (transfer.IsBusy) ActivityButton.Visibility = Visibility.Visible;
        if (sender == StorageMode) await storage.RefreshAsync();
    }

    private void UpdateHeading()
    {
        SplitButton.Visibility = Surface.Content == panes ? Visibility.Visible : Visibility.Collapsed;
        SplitButton.SetResourceReference(BackgroundProperty, panes.Split ? "Selected" : "Surface");
        if (Surface.Content == panes)
        {
            string current = browser.CurrentDirectory ?? "";
            string leaf = Path.GetFileName(Path.TrimEndingDirectorySeparator(current));
            PageTitle.Text = string.IsNullOrEmpty(leaf) ? (current.Length > 0 ? current : "文件浏览") : leaf;
            ContextLine.Text = panes.Split ? (browser == panes.Both.First() ? "双栏  /  左侧" : "双栏  /  右侧") : "文件浏览";
            PageTitle.ToolTip = current;
        }
        else
        {
            ContextLine.Text = "工作区  /  文件工具";
            PageTitle.Text = Surface.Content == transfer ? "传输队列" : Surface.Content == storage ? "磁盘信息" : "空间分析";
            PageTitle.ToolTip = null;
        }
        Title = $"{PageTitle.Text} · Atlas 文件工作台";
    }

    private async void PlaceClick(object sender, RoutedEventArgs e)
    {
        if (((Button)sender).Tag is not string path) return;
        BrowserMode.IsChecked = true;
        await browser.NavigateAsync(path);
    }

    private sealed record Place(string Label, string Path, string Glyph, double? Usage = null)
    {
        public double UsedPercent => Usage ?? 0;
        public Visibility MeterVisibility => Usage.HasValue ? Visibility.Visible : Visibility.Collapsed;
    }

    private static IEnumerable<Place> GetPlaces()
    {
        var desktop = Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory);
        var documents = Environment.GetFolderPath(Environment.SpecialFolder.MyDocuments);
        var home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        var downloadsId = new Guid("374DE290-123F-4565-9164-39C4925E467B");
        string downloads = Path.Combine(home, "Downloads");
        if (SHGetKnownFolderPath(ref downloadsId, 0, IntPtr.Zero, out var result) == 0)
        {
            try { downloads = Marshal.PtrToStringUni(result) ?? downloads; }
            finally { Marshal.FreeCoTaskMem(result); }
        }
        return new[] { new Place("个人文件夹", home, "\uE77B"), new Place("桌面", desktop, "\uE7F4"),
            new Place("下载", downloads, "\uE896"), new Place("文档", documents, "\uE8A5") }
            .Where(place => place.Path.Length > 0);
    }

    [DllImport("shell32.dll")]
    private static extern int SHGetKnownFolderPath(ref Guid id, uint flags, IntPtr token, out IntPtr path);

    private async void DriveRefreshClick(object sender, RoutedEventArgs e) => await RefreshDrivesAsync();

    private async Task RefreshDrivesAsync()
    {
        ReloadDrives.IsEnabled = false;
        try
        {
            Drives.ItemsSource = await Task.Run(() =>
            {
                var result = new List<Place>();
                foreach (var drive in DriveInfo.GetDrives())
                {
                    string label = drive.Name;
                    double? percent = null;
                    try
                    {
                        if (drive.DriveType == DriveType.Fixed && drive.IsReady)
                        {
                            string name = drive.VolumeLabel;
                            label = $"{(name.Length == 0 ? "本地磁盘" : name)} ({drive.Name[..2]})";
                            if (drive.TotalSize > 0) percent = 100.0 * (drive.TotalSize - drive.TotalFreeSpace) / drive.TotalSize;
                        }
                    }
                    catch (IOException) { }
                    catch (UnauthorizedAccessException) { }
                    result.Add(new Place(label, drive.Name, "\uEDA2", percent));
                }
                return result;
            });
        }
        catch (IOException ex) { ReloadDrives.ToolTip = ex.Message; }
        finally { ReloadDrives.IsEnabled = true; }
    }

    private readonly HashSet<TerminalPane> terminals = [];

    internal void DisposeTerminals()
    {
        foreach (var pane in terminals) pane.Dispose();
        terminals.Clear();
    }

    private void ToggleTerminal(object sender, RoutedEventArgs e)
    {
        BrowserMode.IsChecked = true;
        var page = browser.Active;
        if (page.DockHost.Content is not TerminalPane pane)
        {
            pane = new TerminalPane(page);
            terminals.Add(pane);
        }
        pane.Toggle();
    }

    private async void WindowKeyDown(object sender, KeyEventArgs e)
    {
        if (BrowserMode.IsChecked == true && e.Key == Key.F6 &&
            Keyboard.Modifiers is ModifierKeys.None or ModifierKeys.Shift)
        {
            e.Handled = true;
            if (e.IsRepeat) return;
            if (Keyboard.Modifiers == ModifierKeys.Shift) panes.SwitchFocus();
            else await TogglePanesAsync();
            return;
        }
        if (Keyboard.Modifiers != ModifierKeys.Control) return;
        if (e.Key == Key.Oem3)
        {
            e.Handled = true;
            ToggleTerminal(sender, e);
            return;
        }
        if (BrowserMode.IsChecked == true && e.Key is Key.T or Key.W)
        {
            e.Handled = true;
            if (e.Key == Key.T) await browser.OpenNewTabAsync();
            else browser.CloseActiveTab();
            return;
        }
        var mode = e.Key switch { Key.D1 => BrowserMode, Key.D2 => TransferMode, Key.D3 => ScanMode, Key.D4 => StorageMode, _ => null };
        if (mode != null) { mode.IsChecked = true; e.Handled = true; }
    }

    private void ShowKeys(object sender, RoutedEventArgs e) => MessageBox.Show(this,
        "Ctrl + 1　文件浏览\nCtrl + 2　传输队列\nCtrl + 3　空间分析\nCtrl + 4　磁盘信息\n\n在文件浏览中\nF6　打开、收起双栏\nShift + F6　切换左右栏\n空格　快速预览\nCtrl + L / F　地址、筛选\nCtrl + T / W　新建、关闭标签\nCtrl + `　打开、收起终端\nCtrl + C / X / V　复制、剪切、粘贴\nF2　重命名\nF5　刷新\nDelete　移至回收站",
        "Atlas 快捷键", MessageBoxButton.OK, MessageBoxImage.Information);

    private async void WindowClosing(object? sender, CancelEventArgs e)
    {
        if (allowClose) return;
        if (shuttingDown) { e.Cancel = true; return; }
        if (panes.IsShellBusy)
        {
            e.Cancel = true;
            MessageBox.Show(this, "Windows 正在移动或回收文件。请先在文件操作窗口中完成或取消操作。", "文件操作进行中");
            return;
        }
        if (terminals.Any(t => t.HasWork) && MessageBox.Show(this,
            "有终端正在运行程序或编辑命令。退出将结束所有会话。继续吗？", "退出 Atlas",
            MessageBoxButton.YesNo, MessageBoxImage.Warning, MessageBoxResult.No) != MessageBoxResult.Yes)
        {
            e.Cancel = true;
            return;
        }
        if (!transfer.IsBusy) { scan.Cancel(); return; }
        e.Cancel = true;
        string detail = transfer.IsRobocopyRunning ? "Robocopy 可能在目标目录留下未完成文件。" : "已完成的文件会保留。";
        if (MessageBox.Show(this, $"队列中还有复制任务。取消剩余传输并退出？{detail}",
            "退出 Atlas", MessageBoxButton.YesNo, MessageBoxImage.Question, MessageBoxResult.No) != MessageBoxResult.Yes) return;
        shuttingDown = true;
        IsEnabled = false;
        try
        {
            scan.Cancel();
            await transfer.StopAsync();
            allowClose = true;
            // Closing can be raised synchronously; defer the second Close until it returns.
            _ = Dispatcher.BeginInvoke(new Action(Close));
        }
        catch (Exception ex)
        {
            shuttingDown = false;
            IsEnabled = true;
            MessageBox.Show(this, ex.Message, "结束传输时出错");
        }
    }
}
