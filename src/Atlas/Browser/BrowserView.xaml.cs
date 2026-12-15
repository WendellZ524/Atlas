using System.Collections;
using System.Collections.Specialized;
using System.ComponentModel;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Data;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;

namespace Atlas;

public partial class BrowserView : UserControl
{
    private readonly List<string> history = [];
    private int historyIndex = -1, skipped;
    private ListCollectionView? view;
    private CancellationTokenSource? loading;
    private string sortBy = "Name", filter = "";
    private bool descending, showHidden;
    public bool IsShellBusy { get; private set; }
    internal event Action? ShellBusyChanged;
    internal Func<HashSet<string>, Task>? FoldersChanged { get; set; }

    internal void CancelNavigation() => loading?.Cancel();
    internal Task PendingNavigation { get; private set; } = Task.CompletedTask;
    internal Task RefreshInPlaceAsync() => LoadAsync(CurrentDirectory, null, null, backgroundRefresh: true);
    public string CurrentDirectory { get; private set; } = "";
    public event Action<string>? LocationChanged;
    public event Action<string[], string?>? CopyRequested;
    public event Action<string>? ScanRequested;

    public BrowserView()
    {
        InitializeComponent();
        Tiles.ContextMenu = FilesGrid.ContextMenu;
        SizeChanged += (_, e) =>
        {
            double width = e.NewSize.Width;
            bool compact = width < 436;
            CopyTo.Visibility = Analyze.Visibility = compact ? Visibility.Collapsed : Visibility.Visible;
            CompactCopy.Visibility = CompactScan.Visibility = compact ? Visibility.Visible : Visibility.Collapsed;
            FilesGrid.Columns[3].Visibility = width < 460 ? Visibility.Collapsed : Visibility.Visible;
            FilesGrid.Columns[1].Visibility = width < 355 ? Visibility.Collapsed : Visibility.Visible;
        };
        PreviewMouseDown += (_, e) =>
        {
            if (DockHost.IsMouseOver) return;
            if (e.ChangedButton == MouseButton.XButton1) OnBack(this, e);
            else if (e.ChangedButton == MouseButton.XButton2) OnForward(this, e);
            else return;
            e.Handled = true;
        };
        UpdateControls();
    }

    public Task NavigateAsync(string directory, string? selectPath = null) => LoadAsync(directory, selectPath, null);

    private Task LoadAsync(string directory, string? selectPath, int? atIndex, bool backgroundRefresh = false) =>
        PendingNavigation = LoadCoreAsync(directory, selectPath, atIndex, backgroundRefresh);

    private async Task LoadCoreAsync(string directory, string? selectPath, int? atIndex, bool backgroundRefresh)
    {
        loading?.Cancel();
        using var request = new CancellationTokenSource();
        loading = request;
        StatusMessage("正在读取目录…");
        try
        {
            if (string.IsNullOrWhiteSpace(directory)) throw new ArgumentException("请输入目录路径。");
            string path = Path.TrimEndingDirectorySeparator(Path.GetFullPath(
                directory,
                CurrentDirectory.Length > 0 ? CurrentDirectory : Environment.CurrentDirectory));
            bool includeHidden = showHidden;
            string? reveal = selectPath;
            if (backgroundRefresh && BrowserFiles.SamePath(path, CurrentDirectory)) reveal = SingleItem?.FullPath;
            var result = await Task.Run(() => BrowserFiles.Read(path, includeHidden, reveal, request.Token), request.Token);
            if (request.IsCancellationRequested) return;
            bool changed = !BrowserFiles.SamePath(path, CurrentDirectory);
            var retainSelection = !changed && selectPath is null
                ? SelectedPaths().ToHashSet(StringComparer.OrdinalIgnoreCase) : null;
            if (atIndex is int index) historyIndex = index;
            else if (changed)
            {
                history.RemoveRange(historyIndex + 1, history.Count - historyIndex - 1);
                history.Add(path);
                historyIndex = history.Count - 1;
            }
            CurrentDirectory = path;
            Address.ToolTip = path;
            if (!backgroundRefresh) Address.Text = path;
            if (changed || selectPath is not null) Search.Clear();
            skipped = result.Skipped;
            view = new ListCollectionView(result.Items);
            view.Filter = MatchesFilter;
            SetSorting();
            FileList.ItemsSource = view;
            if (selectPath is not null)
            {
                var selected = result.Items.FirstOrDefault(i => BrowserFiles.SamePath(i.FullPath, selectPath));
                if (selected is not null)
                {
                    FileList.SelectedItem = selected;
                    Reveal(selected);
                }
            }
            else if (retainSelection is { Count: > 0 })
            {
                foreach (BrowserItem item in view)
                    if (retainSelection.Contains(item.FullPath)) Selection.Add(item);
            }
            UpdateControls();
            LocationChanged?.Invoke(path);
        }
        catch (OperationCanceledException) when (request.IsCancellationRequested) { }
        catch (Exception ex) when (!request.IsCancellationRequested)
        {
            if (!backgroundRefresh) Address.Text = CurrentDirectory;
            StatusMessage("无法打开目录 · " + ex.Message, true);
        }
        catch (Exception) when (request.IsCancellationRequested) { }
        finally { if (ReferenceEquals(loading, request)) loading = null; }
    }

    private bool MatchesFilter(object value) => ((BrowserItem)value).Name.Contains(filter, StringComparison.CurrentCultureIgnoreCase);

    private void SetSorting()
    {
        if (view is null) return;
        view.CustomSort = new ItemOrder(sortBy, descending);
        foreach (var column in FilesGrid.Columns)
            column.SortDirection = column.SortMemberPath == sortBy
                ? descending ? ListSortDirection.Descending : ListSortDirection.Ascending
                : null;
    }

    private sealed class ItemOrder(string field, bool desc) : IComparer
    {
        private static int CompareNames(string a, string b) =>
            CultureInfo.CurrentCulture.CompareInfo.Compare(a, b, CompareOptions.IgnoreCase | CompareOptions.NumericOrdering);
        public int Compare(object? left, object? right)
        {
            var a = (BrowserItem)left!;
            var b = (BrowserItem)right!;
            if (a.IsFolder != b.IsFolder) return a.IsFolder ? -1 : 1;
            int result = field switch
            {
                "Kind" => CompareNames(a.Kind, b.Kind),
                "Bytes" => a.Bytes.CompareTo(b.Bytes),
                "Modified" => a.Modified.CompareTo(b.Modified),
                _ => CompareNames(a.Name, b.Name)
            };
            if (result == 0) result = CompareNames(a.Name, b.Name);
            return desc ? -Math.Sign(result) : result;
        }
    }

    private void OnSort(object sender, DataGridSortingEventArgs e)
    {
        e.Handled = true;
        descending = sortBy == e.Column.SortMemberPath && !descending;
        sortBy = e.Column.SortMemberPath;
        SetSorting();
    }

    private void OnSearch(object sender, TextChangedEventArgs e)
    {
        if (SearchHint is null) return;
        filter = Search.Text.Trim();
        SearchHint.Visibility = Search.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed;
        view?.Refresh();
        UpdateControls();
    }

    private void OnSelection(object sender, SelectionChangedEventArgs e) => UpdateControls();

    private void UpdateControls()
    {
        if (FilesGrid is null || Status is null) return;
        int count = Selection.Count;
        Back.IsEnabled = historyIndex > 0;
        Forward.IsEnabled = historyIndex >= 0 && historyIndex + 1 < history.Count;
        Up.IsEnabled = CurrentDirectory.Length > 0 && Directory.GetParent(CurrentDirectory) is not null;
        NewFolder.IsEnabled = CurrentDirectory.Length > 0;
        CopyTo.IsEnabled = count > 0;
        Analyze.IsEnabled = CurrentDirectory.Length > 0;
        int total = view?.Count ?? 0;
        EmptyLabel.Text = CurrentDirectory.Length == 0 ? "" : filter.Length > 0 ? "没有匹配的项目" : "文件夹为空";
        EmptyLabel.Visibility = total == 0 ? Visibility.Visible : Visibility.Collapsed;
        string status = (filter.Length == 0 ? "" : "匹配 ") + $"{total:N0} 个项目";
        if (count > 0) status += $"   ·   已选择 {count:N0} 项";
        if (skipped > 0) status += $"   ·   {skipped:N0} 项无法读取";
        StatusMessage(status);
    }

    private void StatusMessage(string message, bool error = false)
    {
        Status.Text = message;
        if (error && TryFindResource("Error") is Brush) Status.SetResourceReference(TextBlock.ForegroundProperty, "Error");
        else if (error) Status.Foreground = Brushes.Firebrick;
        else Status.SetResourceReference(TextBlock.ForegroundProperty, "Muted");
    }

    private string[] SelectedPaths() => Selection.Cast<BrowserItem>().Select(i => i.FullPath).ToArray();
    private BrowserItem? SingleItem => Selection.Count == 1 ? FileList.SelectedItem as BrowserItem : null;

    private async void OnBack(object sender, RoutedEventArgs e)
    {
        if (historyIndex > 0) await LoadAsync(history[historyIndex - 1], null, historyIndex - 1);
    }
    private async void OnForward(object sender, RoutedEventArgs e)
    {
        if (historyIndex + 1 < history.Count) await LoadAsync(history[historyIndex + 1], null, historyIndex + 1);
    }
    private async void OnUp(object sender, RoutedEventArgs e)
    {
        if (CurrentDirectory.Length > 0 && Directory.GetParent(CurrentDirectory) is { } parent)
            await NavigateAsync(parent.FullName, CurrentDirectory);
    }
    private async void OnRefresh(object sender, RoutedEventArgs e)
    {
        if (CurrentDirectory.Length > 0) await NavigateAsync(CurrentDirectory);
    }
    private async void OnToggleHidden(object sender, RoutedEventArgs e)
    {
        showHidden = HiddenMenu.IsChecked;
        if (CurrentDirectory.Length > 0) await NavigateAsync(CurrentDirectory);
    }
    private void RevealPathEnd(object sender, RoutedEventArgs e)
    {
        if (sender is TextBox { IsKeyboardFocusWithin: false } field)
        {
            field.ScrollToHorizontalOffset(double.MaxValue);
        }
    }

    private void ShowAncestors(object sender, RoutedEventArgs e)
    {
        if (string.IsNullOrEmpty(CurrentDirectory)) return;
        var menu = new ContextMenu { PlacementTarget = Ancestors, Placement = PlacementMode.Bottom };
        for (var folder = new DirectoryInfo(CurrentDirectory); folder != null; folder = folder.Parent)
        {
            var path = folder.FullName;
            var item = new MenuItem { Header = new TextBlock { Text = folder.Name, MaxWidth = 440,
                TextTrimming = TextTrimming.CharacterEllipsis }, ToolTip = path, IsEnabled = menu.Items.Count > 0 };
            item.Click += async (_, _) => await NavigateAsync(path);
            menu.Items.Add(item);
        }
        Ancestors.ContextMenu = menu;
        menu.Closed += (_, _) => Ancestors.ContextMenu = null;
        menu.IsOpen = true;
    }

    private async void OnAddressKey(object sender, KeyEventArgs e)
    {
        if (e.Key == Key.Enter)
        {
            e.Handled = true;
            await NavigateAsync(Address.Text == CurrentDirectory ? CurrentDirectory :
                Environment.ExpandEnvironmentVariables(Address.Text.Trim().Trim('"')));
        }
        else if (e.Key == Key.Escape) { Address.Text = CurrentDirectory; FileList.Focus(); }
    }

    private async void OnOpen(object sender, RoutedEventArgs e)
    {
        if (SingleItem is not { } item) return;
        if (item.IsFolder) { await NavigateAsync(item.FullPath); return; }
        try { Process.Start(new ProcessStartInfo(item.FullPath) { UseShellExecute = true, WorkingDirectory = CurrentDirectory }); }
        catch (Exception ex) { StatusMessage("无法打开文件 · " + ex.Message, true); }
    }
    private void OnDoubleClick(object sender, MouseButtonEventArgs e)
    {
        if (e.ChangedButton == MouseButton.Left && e.OriginalSource is DependencyObject source
            && ItemsControl.ContainerFromElement(FileList, source) is DataGridRow or ListBoxItem) OnOpen(sender, e);
    }
    private void OnCopyTo(object sender, RoutedEventArgs e)
    {
        var paths = SelectedPaths();
        if (paths.Length > 0) CopyRequested?.Invoke(paths, null);
    }
    private void OnAnalyze(object sender, RoutedEventArgs e)
    {
        if (CurrentDirectory.Length > 0) ScanRequested?.Invoke(SingleItem is { IsFolder: true } item ? item.FullPath : CurrentDirectory);
    }

    private void OnMore(object sender, RoutedEventArgs e)
    {
        var menu = More.ContextMenu;
        UpdateMenu(menu);
        menu.PlacementTarget = More;
        menu.Placement = PlacementMode.Bottom;
        menu.IsOpen = true;
    }
    private void OnListContextMenu(object sender, ContextMenuEventArgs e) => UpdateMenu(FilesGrid.ContextMenu);
    private void OnRightClick(object sender, MouseButtonEventArgs e)
    {
        if (e.OriginalSource is not DependencyObject source) return;
        if (ItemsControl.ContainerFromElement(FileList, source) is not FrameworkElement row || row.DataContext is not BrowserItem)
            Selection.Clear();
        else if (!Selection.Contains(row.DataContext))
            FileList.SelectedItem = row.DataContext;
    }
    private void UpdateMenu(ContextMenu menu)
    {
        foreach (var entry in menu.Items.OfType<MenuItem>())
            entry.IsEnabled = entry.Tag switch
            {
                "single" => SingleItem is not null,
                "selection" => Selection.Count > 0,
                _ => CurrentDirectory.Length > 0
            };
    }

    private void OnPreview(object sender, RoutedEventArgs e)
    {
        if (SingleItem is { } item)
            new PreviewWindow(item) { Owner = Window.GetWindow(this) }.ShowDialog();
    }

    private void OnShortcut(object sender, KeyEventArgs e)
    {
        // WebView2 forwards native keys even when WPF reports no keyboard focus in the dock.
        if (DockHost.IsKeyboardFocusWithin || e.OriginalSource is Visual source && DockHost.IsAncestorOf(source)) return;
        if (ZoomKeys.Step(e) is int step) { Zoom(step); e.Handled = true; return; }
        var key = e.Key == Key.System ? e.SystemKey : e.Key;
        var mods = Keyboard.Modifiers;
        if ((mods == ModifierKeys.Control && key is Key.L or Key.F) || (mods == ModifierKeys.Alt && key == Key.D))
        {
            var field = key == Key.F ? Search : Address;
            field.Focus();
            field.SelectAll();
        }
        else if (mods == ModifierKeys.Alt && key == Key.Left) OnBack(sender, e);
        else if (mods == ModifierKeys.Alt && key == Key.Right) OnForward(sender, e);
        else if (mods == ModifierKeys.Alt && key == Key.Up) OnUp(sender, e);
        else if (mods == ModifierKeys.None && key == Key.F5) OnRefresh(sender, e);
        else if (mods == ModifierKeys.None && key == Key.Escape && Search.IsKeyboardFocusWithin)
        {
            Search.Clear();
            FileList.Focus();
        }
        else if (Address.IsKeyboardFocusWithin || Search.IsKeyboardFocusWithin) return;
        else if (mods == ModifierKeys.Control && key == Key.C) OnCopy(sender, e);
        else if (mods == ModifierKeys.Control && key == Key.X) OnCut(sender, e);
        else if (mods == ModifierKeys.Control && key == Key.V) OnPaste(sender, e);
        else if (mods == (ModifierKeys.Control | ModifierKeys.Shift) && key == Key.N) OnNewFolder(sender, e);
        else if (mods == ModifierKeys.None && key == Key.F2) OnRename(sender, e);
        else if (mods == ModifierKeys.None && key == Key.Delete && FileList.IsKeyboardFocusWithin) OnDelete(sender, e);
        else if (mods == ModifierKeys.None && key == Key.Space && FileList.IsKeyboardFocusWithin && SingleItem != null)
        {
            e.Handled = true;
            if (!e.IsRepeat) OnPreview(sender, e);
        }
        else if (mods == ModifierKeys.None && key == Key.Enter && FileList.IsKeyboardFocusWithin) OnOpen(sender, e);
        else return;
        e.Handled = true;
    }

    private void OnCopy(object sender, RoutedEventArgs e) => PlaceOnClipboard(false);
    private void OnCut(object sender, RoutedEventArgs e) => PlaceOnClipboard(true);
    private void PlaceOnClipboard(bool cut)
    {
        var paths = SelectedPaths();
        if (paths.Length == 0) return;
        try
        {
            var names = new StringCollection();
            names.AddRange(paths);
            var data = new DataObject();
            data.SetFileDropList(names);
            using var effect = new MemoryStream(BitConverter.GetBytes(cut ? 2 : 1));
            data.SetData("Preferred DropEffect", effect);
            Clipboard.SetDataObject(data, true);
            StatusMessage(cut ? $"已剪切 {paths.Length} 项，可到目标目录粘贴" : $"已复制 {paths.Length} 项到剪贴板");
        }
        catch (Exception ex) { StatusMessage("无法写入剪贴板 · " + ex.Message, true); }
    }

    [DllImport("user32.dll")]
    private static extern uint GetClipboardSequenceNumber();

    private async void OnPaste(object sender, RoutedEventArgs e)
    {
        if (CurrentDirectory.Length == 0 || IsShellBusy) return;
        try
        {
            uint sequence = GetClipboardSequenceNumber();
            var data = Clipboard.GetDataObject();
            if (data?.GetData(DataFormats.FileDrop) is not string[] { Length: > 0 } paths)
            {
                StatusMessage("剪贴板中没有可粘贴的文件或文件夹。");
                return;
            }
            bool moving = data.GetData("Preferred DropEffect") is MemoryStream ms
                && ms.ToArray() is { Length: >= 4 } bytes && (BitConverter.ToInt32(bytes) & 2) != 0;
            string destination = CurrentDirectory;
            if (!moving) { CopyRequested?.Invoke(paths, destination); return; }
            if (await ShellAction(paths, destination, "移动") && GetClipboardSequenceNumber() == sequence)
                Clipboard.Clear();
        }
        catch (Exception ex) { StatusMessage("无法粘贴 · " + ex.Message, true); }
    }

    private async void OnDelete(object sender, RoutedEventArgs e)
    {
        var paths = SelectedPaths();
        if (paths.Length == 0 || IsShellBusy) return;
        string what = paths.Length == 1 ? $"“{Path.GetFileName(paths[0])}”" : $"所选的 {paths.Length} 个项目";
        if (MessageBox.Show(Window.GetWindow(this), $"将{what}移到回收站？", "移到回收站", MessageBoxButton.YesNo,
                MessageBoxImage.Question, MessageBoxResult.No) == MessageBoxResult.Yes)
            await ShellAction(paths, null, "回收");
    }

    private async Task RefreshAfterEditAsync(string parent, string? select = null, string[]? sources = null)
    {
        var folders = new HashSet<string>(StringComparer.OrdinalIgnoreCase) { parent };
        foreach (var source in sources ?? [])
            if (Path.GetDirectoryName(Path.TrimEndingDirectorySeparator(source)) is { Length: > 0 } folder)
                folders.Add(folder);

        var others = FoldersChanged?.Invoke(folders) ?? Task.CompletedTask;
        while (!PendingNavigation.IsCompleted) await PendingNavigation;
        if (BrowserFiles.SamePath(parent, CurrentDirectory))
        {
            if (select is null) await RefreshInPlaceAsync();
            else await NavigateAsync(parent, select);
        }
        await others;
    }

    internal async Task<bool> ShellAction(string[] paths, string? destination, string verb)
    {
        string origin = CurrentDirectory;
        IsShellBusy = true;
        ShellBusyChanged?.Invoke();
        bool complete = false;
        string feedback;
        try
        {
            var owner = new WindowInteropHelper(Window.GetWindow(this)).Handle;
            complete = await BrowserShell.RunAsync(paths, destination, owner);
            feedback = complete ? $"{verb}操作已完成" : $"{verb}操作已中止，请核对已处理的项目。";
        }
        catch (Exception ex) { feedback = $"{verb}失败 · {ex.Message}"; }
        finally { IsShellBusy = false; ShellBusyChanged?.Invoke(); }
        await RefreshAfterEditAsync(destination ?? origin, sources: paths);
        StatusMessage(feedback, !complete);
        return complete;
    }

    private async void OnNewFolder(object sender, RoutedEventArgs e)
    {
        if (CurrentDirectory.Length == 0) return;
        string parent = CurrentDirectory;
        string? name = AskName("新建文件夹", "文件夹名称", "新建文件夹");
        if (name is null) return;
        try
        {
            string created = await Task.Run(() => BrowserFiles.CreateFolder(parent, name));
            await RefreshAfterEditAsync(parent, created);
        }
        catch (Exception ex) { StatusMessage("创建失败 · " + ex.Message, true); }
    }

    private async void OnRename(object sender, RoutedEventArgs e)
    {
        if (SingleItem is not { } item) return;
        string parent = CurrentDirectory;
        string? name = AskName("重命名", "新名称", item.Name);
        if (name is null) return;
        try
        {
            string renamed = await Task.Run(() => BrowserFiles.Rename(item, name));
            await RefreshAfterEditAsync(parent, renamed);
        }
        catch (Exception ex) { StatusMessage("重命名失败 · " + ex.Message, true); }
    }

    private string? AskName(string title, string label, string initial)
    {
        var owner = Window.GetWindow(this);
        var dialog = new Window
        {
            Owner = owner, Title = title, Width = 400, SizeToContent = SizeToContent.Height,
            WindowStartupLocation = WindowStartupLocation.CenterOwner, ResizeMode = ResizeMode.NoResize,
            ShowInTaskbar = false, Background = (Brush)FindResource("Surface"), Foreground = (Brush)FindResource("Ink"), FontFamily = FontFamily
        };
        var panel = new StackPanel { Margin = new Thickness(20) };
        panel.Children.Add(new TextBlock { Text = label, Margin = new Thickness(0, 0, 0, 7) });
        var input = new TextBox { Text = initial, Height = 36, VerticalContentAlignment = VerticalAlignment.Center };
        AutomationProperties.SetAutomationId(input, "NameInput");
        panel.Children.Add(input);
        var buttons = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right, Margin = new Thickness(0, 18, 0, 0) };
        var cancel = new Button { Content = "取消", IsCancel = true, MinWidth = 68, Margin = new Thickness(0, 0, 6, 0) };
        var accept = new Button { Content = "确定", IsDefault = true, MinWidth = 68, Style = (Style)FindResource("PrimaryButton") };
        AutomationProperties.SetAutomationId(accept, "NameAccept");
        accept.Click += (_, _) => dialog.DialogResult = true;
        buttons.Children.Add(cancel);
        buttons.Children.Add(accept);
        panel.Children.Add(buttons);
        dialog.Content = panel;
        dialog.ContentRendered += (_, _) => { input.Focus(); input.SelectAll(); };
        return dialog.ShowDialog() == true ? input.Text : null;
    }
}
