using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;

namespace Atlas;

internal partial class TerminalPane : UserControl, IDisposable
{
    private readonly BrowserView page;
    private readonly List<Instance> sessions = [];
    private Instance? current;
    private int number;
    private GridLength height = new(0.82, GridUnitType.Star);
    private GridLength files = new(1, GridUnitType.Star);
    private bool disposed;
    internal bool Expanded => page.DockHost.Visibility == Visibility.Visible;
    internal ShellSession? CurrentSession => current?.Session;
    internal string CurrentPath => current?.Link.ShellPath ?? "";
    internal bool HasWork => sessions.Any(s => s.Busy);

    internal TerminalPane(BrowserView page)
    {
        this.page = page;
        InitializeComponent();
        page.DockHost.Content = this;
        page.FilesGrid.PreviewMouseLeftButtonDown += BeginDrag;
        page.Tiles.PreviewMouseLeftButtonDown += BeginDrag;
        page.FilesGrid.PreviewMouseMove += DragPaths;
        page.Tiles.PreviewMouseMove += DragPaths;
        page.FilesGrid.PreviewMouseLeftButtonUp += EndDrag;
        page.Tiles.PreviewMouseLeftButtonUp += EndDrag;
    }

    internal void Toggle()
    {
        if (Expanded) { Collapse(); return; }
        page.FilesRow.MinHeight = 132;
        page.DockRow.MinHeight = 134;
        page.FilesRow.Height = files;
        page.DockRow.Height = height;
        page.DockGrip.Visibility = page.DockHost.Visibility = Visibility.Visible;
        if (current == null) Open(ShellPreference.Current.Read(ShellSession.Available));
        else current.Screen.FocusTerminal();
    }

    private bool maximized;
    private void ToggleSize(object sender, RoutedEventArgs e)
    {
        if (maximized) RestoreSize();
        else
        {
            files = page.FilesRow.Height;
            height = page.DockRow.Height;
            page.FilesRow.MinHeight = 0;
            page.FilesRow.Height = new(0);
            page.DockRow.Height = new(1, GridUnitType.Star);
            page.DockGrip.Visibility = Visibility.Collapsed;
            MaximizeSession.Content = "\uE73F";
            MaximizeSession.ToolTip = "还原文件列表";
            maximized = true;
        }
        current?.Screen.FocusTerminal();
    }

    private void RestoreSize()
    {
        page.FilesRow.MinHeight = 132;
        page.FilesRow.Height = files;
        page.DockRow.Height = height;
        page.DockGrip.Visibility = Visibility.Visible;
        MaximizeSession.Content = "\uE740";
        MaximizeSession.ToolTip = "最大化终端";
        maximized = false;
    }

    private void Collapse()
    {
        if (!Expanded) return;
        if (maximized) RestoreSize();
        files = page.FilesRow.Height;
        height = page.DockRow.Height;
        page.DockGrip.Visibility = page.DockHost.Visibility = Visibility.Collapsed;
        page.DockRow.MinHeight = page.FilesRow.MinHeight = 0;
        page.DockRow.Height = new(0);
        page.FilesRow.Height = new(1, GridUnitType.Star);
        page.FileList.Focus();
    }

    private void HidePanel(object sender, RoutedEventArgs e) => Collapse();

    private void ChooseEngine(object sender, RoutedEventArgs e)
    {
        var menu = new ContextMenu { PlacementTarget = Engines, Placement = System.Windows.Controls.Primitives.PlacementMode.Bottom };
        var selected = ShellPreference.Current.Read(ShellSession.Available);
        foreach (string name in ShellSession.Available)
        {
            var item = new MenuItem { Header = name, IsChecked = name == selected };
            item.Click += (_, _) =>
            {
                if (!Open(name)) return;
                try
                {
                    ShellPreference.Current.Save(name);
                }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
                {
                    Message("仅本次使用此 Shell，未能保存偏好。");
                }
            };
            menu.Items.Add(item);
        }
        menu.IsOpen = true;
    }

    private void Duplicate(object sender, RoutedEventArgs e) => Open(current?.Engine ?? ShellPreference.Current.Read(ShellSession.Available));

    internal bool Open(string? engine)
    {
        if (engine == null || !ShellSession.Available.Contains(engine))
        {
            Message("未找到可用的 Shell。请安装 Git for Windows 或 PowerShell。");
            return false;
        }
        if (!DirectoryLink.Allowed(page.CurrentDirectory, engine == "WSL Bash"))
        {
            Message("请先打开本地目录，或选择匹配的 WSL 会话。");
            return false;
        }
        try
        {
            var session = new Instance(this, engine);
            sessions.Add(session);
            Screens.Children.Add(session.Screen);
            Sessions.Items.Add($"{++number} · {engine}");
            Sessions.SelectedIndex = sessions.Count - 1;
            return true;
        }
        catch (Exception ex)
        {
            Message("无法打开终端 · " + ex.Message);
            return false;
        }
    }

    private async void SelectSession(object sender, SelectionChangedEventArgs e)
    {
        if (disposed) return;
        if (current != null)
        {
            current.Link.Active = false;
            current.Screen.Visibility = Visibility.Collapsed;
        }
        int index = Sessions.SelectedIndex;
        current = index >= 0 ? sessions[index] : null;
        if (current is not { } next) return;
        next.Screen.Visibility = Visibility.Visible;
        Linked.IsChecked = next.Link.Follow;
        next.Screen.FocusTerminal();
        await next.Link.ActivateAsync();
        Refresh();
    }

    private void ChangeLink(object sender, RoutedEventArgs e)
    {
        if (current == null) return;
        current.Link.Follow = Linked.IsChecked == true;
        if (current.Link.Follow) SyncNow(sender, e);
        Refresh();
    }

    private void SyncNow(object sender, RoutedEventArgs e)
    {
        if (current == null || current.Ended) return;
        if (!current.Link.SyncToBrowser()) Message("终端尚未空闲或路径不可用。操作未发送。");
        else current.Screen.FocusTerminal();
    }

    private void Message(string text)
    {
        Notice.Text = text;
        Notice.ToolTip = text;
    }

    private void Refresh()
    {
        if (current == null) return;
        bool mismatch = current.Link.OutOfSync;
        Sync.Visibility = mismatch && !current.Ended ? Visibility.Visible : Visibility.Collapsed;
        Linked.IsEnabled = !current.Ended;
        Message(current.Status ?? (!current.Link.Received ? "正在启动…" : CurrentPath.Length == 0 ? "终端当前位置无法映射到文件夹" :
            (mismatch ? "目录不同  ·  " : "") + CurrentPath));
    }

    private void CloseSession(object sender, RoutedEventArgs e)
    {
        if (current is not { } old || old.Busy && !ConfirmStop()) return;
        int index = Sessions.SelectedIndex;
        Sessions.SelectedIndex = -1;
        sessions.RemoveAt(index);
        Screens.Children.Remove(old.Screen);
        Sessions.Items.RemoveAt(index);
        old.Dispose();
        if (sessions.Count == 0) Collapse();
        else Sessions.SelectedIndex = Math.Min(index, sessions.Count - 1);
    }

    internal bool ConfirmStop() => MessageBox.Show(Window.GetWindow(page),
        "终端有正在执行的程序或未提交的输入。结束会话会中断它们。继续吗？",
        "结束终端", MessageBoxButton.YesNo, MessageBoxImage.Warning, MessageBoxResult.No) == MessageBoxResult.Yes;

    private Point? drag;
    private void BeginDrag(object sender, MouseButtonEventArgs e)
    {
        drag = null;
        if (!Expanded || e.ClickCount != 1 || e.OriginalSource is not DependencyObject element) return;
        if (ItemsControl.ContainerFromElement(page.FileList, element) is DataGridRow or ListBoxItem)
            drag = e.GetPosition(page.FileList);
    }

    private void EndDrag(object sender, MouseButtonEventArgs e) => drag = null;

    private void DragPaths(object sender, MouseEventArgs e)
    {
        if (drag is not Point start || e.LeftButton != MouseButtonState.Pressed || !Expanded) return;
        Vector delta = e.GetPosition(page.FileList) - start;
        if (Math.Abs(delta.X) < SystemParameters.MinimumHorizontalDragDistance &&
            Math.Abs(delta.Y) < SystemParameters.MinimumVerticalDragDistance) return;
        drag = null;
        string[] paths = page.Selection.Cast<BrowserItem>().Select(i => i.FullPath).ToArray();
        if (paths.Length == 0) return;
        e.Handled = true;
        DragDrop.DoDragDrop(page.FileList, new DataObject(DataFormats.FileDrop, paths), DragDropEffects.Copy);
    }

    public void Dispose()
    {
        if (disposed) return;
        disposed = true;
        page.FilesGrid.PreviewMouseLeftButtonDown -= BeginDrag;
        page.Tiles.PreviewMouseLeftButtonDown -= BeginDrag;
        page.FilesGrid.PreviewMouseMove -= DragPaths;
        page.Tiles.PreviewMouseMove -= DragPaths;
        page.FilesGrid.PreviewMouseLeftButtonUp -= EndDrag;
        page.Tiles.PreviewMouseLeftButtonUp -= EndDrag;
        current = null;
        foreach (var session in sessions) session.Dispose();
        sessions.Clear();
        Screens.Children.Clear();
        page.DockHost.Content = null;
    }
}
