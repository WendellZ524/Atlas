using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;

namespace Atlas;

internal static class ZoomKeys
{
    internal static int? Step(KeyEventArgs e) => Keyboard.Modifiers != ModifierKeys.Control ? null : e.Key switch
    {
        Key.Add or Key.OemPlus => 1,
        Key.Subtract or Key.OemMinus => -1,
        Key.D0 or Key.NumPad0 => 0,
        _ => null
    };
}

public partial class BrowserView
{

    private sealed record Layout(string Name, int Width, int Icon);
    private static readonly Layout[] Modes =
    [
        new("详情", 0, 0), new("列表", 204, 20), new("小图标", 86, 40),
        new("大图标", 132, 96), new("超大图标", 198, 168)
    ];
    private int zoomLevel, wheel;
    internal System.Windows.Controls.Primitives.Selector FileList => zoomLevel == 0 ? FilesGrid : Tiles;
    internal System.Collections.IList Selection => zoomLevel == 0 ? FilesGrid.SelectedItems : Tiles.SelectedItems;
    private void Reveal(object item)
    {
        if (zoomLevel == 0) FilesGrid.ScrollIntoView(item);
        else Tiles.ScrollIntoView(item);
    }

    internal void Zoom(int step)
    {
        int next = step == 0 ? 0 : Math.Clamp(zoomLevel + step, 0, Modes.Length - 1);
        if (next == zoomLevel) return;
        var selected = Selection.Cast<object>().ToArray();
        bool focus = FileList.IsKeyboardFocusWithin;
        FileList.ItemsSource = null;
        zoomLevel = next;
        var mode = Modes[next];
        FilesGrid.Visibility = next == 0 ? Visibility.Visible : Visibility.Collapsed;
        Tiles.Visibility = next == 0 ? Visibility.Collapsed : Visibility.Visible;
        if (next > 0)
        {
            bool list = next == 1;
            Tiles.Tag = mode;
            Tiles.ItemTemplate = (DataTemplate)FindResource(list ? "Compact" : "Icons");
            Tiles.ItemsPanel = (ItemsPanelTemplate)FindResource(list ? "ListPanel" : "IconPanel");
            ScrollViewer.SetHorizontalScrollBarVisibility(Tiles, list ? ScrollBarVisibility.Auto : ScrollBarVisibility.Disabled);
            ScrollViewer.SetVerticalScrollBarVisibility(Tiles, list ? ScrollBarVisibility.Disabled : ScrollBarVisibility.Auto);
        }
        FileList.ItemsSource = view;
        foreach (var item in selected) Selection.Add(item);
        ZoomReset.Content = mode.Name;
        ZoomOut.IsEnabled = next > 0;
        ZoomIn.IsEnabled = next < Modes.Length - 1;
        if (focus) FileList.Focus();
        if (FileList.SelectedItem is { } current) Reveal(current);
        UpdateControls();
    }

    private void ZoomClick(object sender, RoutedEventArgs e) =>
        Zoom(sender == ZoomIn ? 1 : sender == ZoomOut ? -1 : 0);

    private void ZoomWheel(object sender, MouseWheelEventArgs e)
    {
        if (Keyboard.Modifiers != ModifierKeys.Control || DockHost.IsMouseOver) return;
        e.Handled = true;
        wheel += e.Delta;
        if (Math.Abs(wheel) >= 120) { Zoom(wheel / 120); wheel %= 120; }
    }
}
