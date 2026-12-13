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

    private void OnKey(object sender, KeyEventArgs e)
    {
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
            Picture.Visibility = Visibility.Visible;
            Hint.Text = $"{image.PixelWidth} × {image.PixelHeight}";
        }
        else if (preview.Text is { } text)
        {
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
