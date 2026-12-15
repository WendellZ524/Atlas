using Atlas;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

internal static class Program
{
    [STAThread]
    static void Main()
    {
        var app = new App();
        app.InitializeComponent();
        var temp = Directory.CreateTempSubdirectory();
        try
        {
            var path = Path.Combine(temp.FullName, "theme.txt");
            var window = new MainWindow(null, path);
            var terminal = (Button)window.FindName("TerminalButton");
            window.Measure(new Size(920, 640));
            if (ColorOf(window.Background).R < 200) throw new Exception("Expected light default");
            var browser = new BrowserView();
            ((ContentControl)window.FindName("Surface")).Content = browser;
            browser.NavigateAsync("").GetAwaiter().GetResult();
            var status = (TextBlock)browser.FindName("Status");
            if (ColorOf(status.Foreground).G > 100) throw new Exception("Expected dark red on light theme");
            Toggle(window);
            if (ColorOf(status.Foreground).G < 130) throw new Exception("Error text should brighten on dark theme");
            if (ColorOf(window.Background).R > 80 || ColorOf(terminal.Background).R > 80)
                throw new Exception("Existing controls should switch to dark");
            var grid = new DataGrid();
            grid.Style = (Style)app.FindResource(typeof(DataGrid));
            if (ColorOf(grid.Foreground).R < 200 || ColorOf(grid.RowBackground).R > 80)
                throw new Exception("New tables should display light text on dark rows");
            var help = new ShortcutsWindow();
            var filter = (TextBox)help.FindName("Filter");
            var rows = (ItemsControl)help.FindName("Rows");
            filter.Text = "ctrl+c";
            if (rows.Items.Count != 2) throw new Exception("Ctrl+C should show both file copy and terminal interrupt");
            filter.Text = "右键";
            if (rows.Items.Count != 1) throw new Exception("Missing terminal context click shortcut");
            filter.Text = "双栏";
            if (rows.Items.Count != 1) throw new Exception("Chinese action search failed");
            filter.Clear();
            if (rows.Items.Count < 20) throw new Exception("Clearing the filter lost shortcuts");
            help.Close();
            var reopened = new MainWindow(null, path);
            if (ColorOf(reopened.Background).R > 80) throw new Exception("Dark mode lost on restart");
            Toggle(reopened);
            if (ColorOf(new MainWindow(null, path).Background).R < 200)
                throw new Exception("Light mode lost on restart");
        }
        finally { temp.Delete(true); }
    }

    static Color ColorOf(Brush brush) => ((SolidColorBrush)brush).Color;

    static void Toggle(Window window) =>
        ((Button)window.FindName("ThemeButton")).RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
}
