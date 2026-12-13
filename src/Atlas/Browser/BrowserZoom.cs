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
    private static readonly int[] Sizes = [18, 26, 40, 64, 96, 144];
    private int zoomLevel = 1;
    private int wheel;

    internal void Zoom(int step)
    {
        zoomLevel = step == 0 ? 1 : Math.Clamp(zoomLevel + step, 0, Sizes.Length - 1);
        int size = Sizes[zoomLevel];
        FilesGrid.RowHeight = size + 10;
        FilesGrid.FontSize = 12 + Math.Min(zoomLevel, 4);
        FilesGrid.Columns[0].MinWidth = Math.Max(150, size + 95);
        ZoomReset.Content = $"{Math.Round(100d * size / Sizes[1])}%";
        ZoomOut.IsEnabled = zoomLevel > 0;
        ZoomIn.IsEnabled = zoomLevel < Sizes.Length - 1;
        if (FilesGrid.SelectedItem != null) FilesGrid.ScrollIntoView(FilesGrid.SelectedItem);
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
