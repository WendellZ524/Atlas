using System.Windows;
using System.Windows.Input;

namespace Atlas;

public partial class PreviewWindow : Window
{
    internal PreviewWindow(BrowserItem item)
    {
        InitializeComponent();
        DataContext = item;
    }

    private int level, wheel;
    private double Factor => Math.Pow(1.25, level);

    private void ChangeZoom(object sender, RoutedEventArgs e) =>
        Zoom(sender == Fit ? 0 : sender == Larger ? 1 : -1);

    private void OnWheel(object sender, MouseWheelEventArgs e)
    {
        if (Keyboard.Modifiers != ModifierKeys.Control || !ZoomBar.IsVisible) return;
        e.Handled = true;
        wheel += e.Delta;
        if (Math.Abs(wheel) >= 120) { Zoom(wheel / 120); wheel %= 120; }
    }

    private void Zoom(int step)
    {
        bool image = Picture.Source != null;
        level = step == 0 ? 0 : Math.Clamp(level + step, image ? -6 : -2, image ? 12 : 5);
        Smaller.IsEnabled = level > (image ? -6 : -2);
        Larger.IsEnabled = level < (image ? 12 : 5);
        Fit.Content = image && level == 0 ? "适应" : $"{Math.Round(Factor * 100)}%";
        if (!image) { Contents.FontSize = 14 * Factor; return; }
        var x = (Viewport.HorizontalOffset + Viewport.ViewportWidth / 2) / Math.Max(1, Viewport.ExtentWidth);
        var y = (Viewport.VerticalOffset + Viewport.ViewportHeight / 2) / Math.Max(1, Viewport.ExtentHeight);
        SizeImage();
        Viewport.UpdateLayout();
        Viewport.ScrollToHorizontalOffset(x * Viewport.ExtentWidth - Viewport.ViewportWidth / 2);
        Viewport.ScrollToVerticalOffset(y * Viewport.ExtentHeight - Viewport.ViewportHeight / 2);
    }

    private void ResizeImage(object sender, SizeChangedEventArgs e) => SizeImage();

    private void SizeImage()
    {
        if (Picture.Source is not System.Windows.Media.Imaging.BitmapSource image || Viewport.ActualWidth < 1) return;
        double scale = Math.Min(Viewport.ActualWidth / image.PixelWidth, Viewport.ActualHeight / image.PixelHeight) * Factor;
        Picture.Width = image.PixelWidth * scale;
        Picture.Height = image.PixelHeight * scale;
    }

    private void OnKey(object sender, KeyEventArgs e)
    {
        if (ZoomBar.IsVisible && ZoomKeys.Step(e) is int step) { Zoom(step); e.Handled = true; return; }
        if (e.Key != Key.Space || Keyboard.Modifiers != ModifierKeys.None) return;
        e.Handled = true;
        if (!e.IsRepeat) Close();
    }

    private async void OnLoad(object sender, RoutedEventArgs e)
    {
        var item = (BrowserItem)DataContext;
        var preview = item.IsFolder ? new QuickPreview() : await Task.Run(() => QuickPreview.Read(item.FullPath));
        if (!IsVisible) return;
        Info.Visibility = Visibility.Collapsed;
        if (preview.Image is { } image)
        {
            Picture.Source = image;
            ZoomBar.Visibility = Viewport.Visibility = Visibility.Visible;
            Hint.Text = $"{image.PixelWidth} × {image.PixelHeight}";
        }
        else if (preview.Text is { } text)
        {
            ZoomBar.Visibility = Visibility.Visible;
            Zoom(0);
            Contents.Text = text;
            Contents.Visibility = Visibility.Visible;
            Contents.Focus();
            Hint.Text = preview.Truncated ? "仅显示前 32,768 个字符" : "文本预览";
        }
        else
        {
            Info.Text = item.FullPath;
            Info.Visibility = Visibility.Visible;
            Hint.Text = "仅显示项目信息";
        }
    }
}
