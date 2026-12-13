using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;

namespace Atlas;

// Keep both tab trees alive when one is folded, including any running terminal.
internal sealed class BrowserPanes : Grid
{
    private readonly Border left = new(), right = new();
    private readonly GridSplitter grip = new()
    {
        HorizontalAlignment = HorizontalAlignment.Stretch, VerticalAlignment = VerticalAlignment.Stretch,
        ResizeDirection = GridResizeDirection.Columns, ResizeBehavior = GridResizeBehavior.PreviousAndNext,
        Cursor = Cursors.SizeWE, ToolTip = "拖动调整双栏宽度", ShowsPreview = true
    };
    private readonly GridLength[] sizes = [new(1, GridUnitType.Star), new(1, GridUnitType.Star)];
    private Border active;
    internal BrowserTabs Current => (BrowserTabs)active.Child;
    internal bool Split => grip.Visibility == Visibility.Visible;
    internal event Action? Changed;
    internal IEnumerable<BrowserTabs> Both => new[] { (BrowserTabs)left.Child, (BrowserTabs)right.Child };
    internal bool IsShellBusy => Both.Any(t => t.IsShellBusy);

    internal BrowserPanes()
    {
        active = left;
        ColumnDefinitions.Add(new());
        ColumnDefinitions.Add(new());
        ColumnDefinitions.Add(new());
        SetColumn(grip, 1);
        AutomationProperties.SetName(grip, "调整双栏宽度");
        grip.SetResourceReference(BackgroundProperty, "Line");
        Children.Add(grip);
        AddPane(left, 0, "左栏");
        AddPane(right, 2, "右栏");
        LayoutPanes(false);

    }

    private void AddPane(Border frame, int column, string name)
    {
        var tabs = new BrowserTabs();
        frame.Child = tabs;
        tabs.FoldersChanged = (sender, folders) => Task.WhenAll(Both.Select(t => t.RefreshFoldersAsync(sender, folders)));
        frame.CornerRadius = new CornerRadius(5);
        SetColumn(frame, column);
        AutomationProperties.SetName(tabs, name);
        frame.PreviewMouseDown += (_, _) => Activate(frame);
        frame.GotKeyboardFocus += (_, _) => Activate(frame);
        tabs.LocationChanged += _ => { if (active == frame) Changed?.Invoke(); };
        Children.Add(frame);
    }

    private void Activate(Border frame)
    {
        if (frame == active || !Split) return;
        active = frame;
        Highlight();
        Changed?.Invoke();
    }

    private void Highlight()
    {
        foreach (var frame in new[] { left, right })
        {
            frame.BorderThickness = new Thickness(Split ? 1 : 0);
            frame.SetResourceReference(Border.BorderBrushProperty, frame == active ? "Accent" : "Line");
        }
    }

    private void UpdateMinimums()
    {
        double min = Split ? 300 : 0;
        ColumnDefinitions[0].MinWidth = ColumnDefinitions[2].MinWidth = min;
    }

    private void LayoutPanes(bool split)
    {
        grip.Visibility = split ? Visibility.Visible : Visibility.Collapsed;
        ColumnDefinitions[1].Width = new GridLength(split ? 8 : 0);
        UpdateMinimums();
        for (int i = 0; i < 2; i++)
        {
            var frame = i == 0 ? left : right;
            frame.Visibility = split || frame == active ? Visibility.Visible : Visibility.Collapsed;
            ColumnDefinitions[2*i].Width = split ? sizes[i] :
                frame == active ? new GridLength(1, GridUnitType.Star) : new GridLength(0);
        }
        Highlight();
        Changed?.Invoke();
    }

    internal void SwitchFocus()
    {
        if (!Split) return;
        Activate(active == left ? right : left);
        Current.Active.FilesGrid.Focus();
    }

    internal async Task ToggleAsync()
    {
        if (Split)
        {
            sizes[0] = ColumnDefinitions[0].Width;
            sizes[1] = ColumnDefinitions[2].Width;
            LayoutPanes(false);
            Current.Active.FilesGrid.Focus();
            return;
        }
        var path = Current.CurrentDirectory;
        LayoutPanes(true);
        SwitchFocus();
        var opened = Current;
        if (string.IsNullOrEmpty(opened.CurrentDirectory) && !string.IsNullOrEmpty(path))
            await opened.NavigateAsync(path);
        else await opened.RefreshActiveIfNeededAsync();
    }

    internal Task RefreshAsync() => Task.WhenAll(Both.Where(t => t == Current || Split)
        .Select(t => t.RefreshActiveIfNeededAsync()));

    internal Task TargetChangedAsync(string path, bool visible) => Task.WhenAll(Both
        .Select(t => t.TargetChangedAsync(path, visible && (Split || t == Current))));
}
