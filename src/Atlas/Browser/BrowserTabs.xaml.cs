using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;

namespace Atlas;

public partial class BrowserTabs : UserControl
{
    private readonly Dictionary<BrowserView, string> dirtyLocations = [];
    private bool foreground = true;
    internal Func<BrowserView, HashSet<string>, Task>? FoldersChanged { get; set; }

    internal Task RefreshFoldersAsync(BrowserView sender, HashSet<string> folders)
    {
        foreach (TabItem tab in Tabs.Items)
        {
            var page = (BrowserView)tab.Content;
            if (page != sender && folders.Contains(ComparablePath(page.CurrentDirectory)))
                dirtyLocations[page] = page.CurrentDirectory;
        }
        return IsVisible ? RefreshActiveIfNeededAsync() : Task.CompletedTask;
    }
    internal Func<BrowserView, bool>? CanCloseTab { get; set; }
    internal event Action<BrowserView>? TabClosed;
    internal BrowserView Active => (BrowserView)((TabItem)Tabs.SelectedItem).Content;
    public string CurrentDirectory => Active.CurrentDirectory;
    public bool IsShellBusy => Tabs.Items.Cast<TabItem>().Any(tab => ((BrowserView)tab.Content).IsShellBusy);
    public event Action<string>? LocationChanged;
    public event Action<string[], string?>? CopyRequested;
    public event Action<string>? ScanRequested;

    public BrowserTabs()
    {
        InitializeComponent();
        AddTab();
        IsVisibleChanged += (_, _) => { if (!IsVisible) foreground = false; };
    }

    private BrowserView AddTab()
    {
        var page = new BrowserView();
        var tab = new TabItem { Content = page, Header = "新标签页", Style = (Style)FindResource("FolderTab") };
        page.LocationChanged += path =>
        {
            if (dirtyLocations.TryGetValue(page, out var dirty) && !BrowserFiles.SamePath(dirty, path))
                dirtyLocations.Remove(page);
            var leaf = Path.GetFileName(Path.TrimEndingDirectorySeparator(path));
            tab.Header = string.IsNullOrEmpty(leaf) ? path : leaf;
            tab.ToolTip = path;
            if (tab.IsSelected) LocationChanged?.Invoke(path);
        };
        page.CopyRequested += (sources, destination) => CopyRequested?.Invoke(sources, destination);
        page.ScanRequested += directory => ScanRequested?.Invoke(directory);
        page.FoldersChanged = paths =>
        {
            var folders = paths.Select(ComparablePath).ToHashSet(StringComparer.OrdinalIgnoreCase);
            return FoldersChanged?.Invoke(page, folders) ?? RefreshFoldersAsync(page, folders);
        };
        page.ShellBusyChanged += UpdateCloseButton;
        Tabs.Items.Add(tab);
        Tabs.SelectedItem = tab;
        UpdateCloseButton();
        return page;
    }

    public Task NavigateAsync(string directory, string? selectPath = null) => Active.NavigateAsync(directory, selectPath);

    public Task TargetChangedAsync(string destination, bool browserVisible)
    {
        foreground = browserVisible;
        if (!Path.IsPathFullyQualified(destination)) return Task.CompletedTask;
        string root;
        try { root = ComparablePath(Path.GetFullPath(destination)); }
        catch (Exception ex) when (ex is ArgumentException or IOException or NotSupportedException)
        {
            return Task.CompletedTask;
        }
        string prefix = Path.EndsInDirectorySeparator(root) ? root : root + Path.DirectorySeparatorChar;
        foreach (TabItem tab in Tabs.Items)
        {
            var page = (BrowserView)tab.Content;
            string location = ComparablePath(page.CurrentDirectory);
            if (BrowserFiles.SamePath(root, location) || location.StartsWith(prefix, StringComparison.OrdinalIgnoreCase))
                dirtyLocations[page] = page.CurrentDirectory;
        }
        return browserVisible ? RefreshDirtyAsync(Active) : Task.CompletedTask;
    }

    private static string ComparablePath(string path)
    {
        if (path.StartsWith(@"\\?\UNC\", StringComparison.OrdinalIgnoreCase)) path = @"\\" + path[8..];
        else if (path.StartsWith(@"\\?\") && path.Length >= 7 && path[5] == ':') path = path[4..];
        return Path.TrimEndingDirectorySeparator(path);
    }

    public Task RefreshActiveIfNeededAsync()
    {
        foreground = true;
        return RefreshDirtyAsync(Active);
    }

    private async Task RefreshDirtyAsync(BrowserView page)
    {
        while (foreground && Tabs.SelectedItem is TabItem { Content: BrowserView active } && active == page)
        {
            // A user navigation always wins. Its committed path decides whether this notification still applies.
            if (!page.PendingNavigation.IsCompleted)
            {
                await page.PendingNavigation;
                continue;
            }
            if (!dirtyLocations.Remove(page, out string? location) || !BrowserFiles.SamePath(location, page.CurrentDirectory))
                return;
            await page.RefreshInPlaceAsync();
        }
    }

    public async Task OpenNewTabAsync()
    {
        string start = CurrentDirectory;
        if (start.Length == 0) start = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        var page = AddTab();
        if (start.Length > 0) await page.NavigateAsync(start);
    }

    public void CloseActiveTab()
    {
        if (Tabs.Items.Count <= 1 || Active.IsShellBusy) return;
        var tab = (TabItem)Tabs.SelectedItem;
        var page = (BrowserView)tab.Content;
        if (CanCloseTab?.Invoke(page) == false) return;
        dirtyLocations.Remove(page);
        page.CancelNavigation();
        page.ShellBusyChanged -= UpdateCloseButton;
        int index = Tabs.SelectedIndex;
        Tabs.SelectedIndex = index > 0 ? index - 1 : index + 1;
        Tabs.Items.Remove(tab);
        TabClosed?.Invoke(page);
        UpdateCloseButton();
    }

    private void UpdateCloseButton()
    {
        if (CloseTab is not null)
            CloseTab.IsEnabled = Tabs.Items.Count > 1 && Tabs.SelectedItem is TabItem && !Active.IsShellBusy;
    }

    private async void OnTabSelected(object sender, SelectionChangedEventArgs e)
    {
        if (!ReferenceEquals(e.OriginalSource, Tabs) || Tabs.SelectedItem is not TabItem tab) return;
        UpdateCloseButton();
        tab.BringIntoView();
        LocationChanged?.Invoke(Active.CurrentDirectory);
        if (foreground) await RefreshDirtyAsync(Active);
    }

    private async void OnNewTab(object sender, RoutedEventArgs e) => await OpenNewTabAsync();
    private void OnCloseTab(object sender, RoutedEventArgs e) => CloseActiveTab();
    private async void OnTabShortcut(object sender, KeyEventArgs e)
    {
        if (Keyboard.Modifiers != ModifierKeys.Control) return;
        if (e.Key == Key.T)
        {
            e.Handled = true;
            await OpenNewTabAsync();
        }
        else if (e.Key == Key.W)
        {
            e.Handled = true;
            CloseActiveTab();
        }
    }
}
