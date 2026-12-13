using System.IO;
using System.Windows;

namespace Atlas;

public partial class MainWindow
{
    private readonly string themePath;
    private bool dark;

    private bool ReadDarkMode()
    {
        try { return File.ReadAllText(themePath).Trim() == "Dark"; }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { return false; }
    }

    private void ApplyTheme(bool useDark)
    {
        dark = useDark;
        string name = dark ? "Dark" : "Light";
        Application.Current.Resources.MergedDictionaries[0] = new ResourceDictionary
        {
            Source = new Uri($"/Atlas;component/Themes/{name}.xaml", UriKind.Relative)
        };
        ThemeButton.Content = dark ? "\uE706" : "\uE708";
        ThemeButton.ToolTip = dark ? "切换到浅色主题" : "切换到深色主题";
    }

    private void ToggleTheme(object sender, RoutedEventArgs e)
    {
        ApplyTheme(!dark);
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(themePath)!);
            File.WriteAllText(themePath, dark ? "Dark" : "Light");
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            MessageBox.Show(this, ex.Message, "主题已切换，无法保存偏好");
        }
    }
}
