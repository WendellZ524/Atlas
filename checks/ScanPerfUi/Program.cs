using System.Diagnostics;
using System.Globalization;
using System.Text.Json;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Threading;
using Atlas;

internal static class Program
{
    [STAThread]
    private static int Main(string[] args)
    {
        if (args is not ["volume", var path]) return 2;
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        var view = new ScanView();
        // This benchmark compares directory enumeration across releases. Keep the same engine on NTFS roots.
        if (view.FindName("ScanMethod") is ComboBox method) method.SelectedIndex = 1;
        var window = new Window
        {
            Content = view, Width = 1060, Height = 720, ShowActivated = false, ShowInTaskbar = false,
            WindowStartupLocation = WindowStartupLocation.Manual, Left = -30000, Top = -30000
        };
        window.ContentRendered += async (_, _) =>
        {
            try
            {
                using var process = Process.GetCurrentProcess();
                long before = GC.GetTotalAllocatedBytes(true);
                var clock = Stopwatch.StartNew();
                await view.ScanAsync(path);
                view.UpdateLayout();
                await view.Dispatcher.InvokeAsync(() => { }, DispatcherPriority.ContextIdle);
                clock.Stop();
                long allocated = GC.GetTotalAllocatedBytes(true) - before;
                process.Refresh();
                var rows = (DataGrid)view.FindName("Rows");
                var map = (Canvas)view.FindName("Map");
                var status = (TextBlock)view.FindName("State");
                if (!status.Text.StartsWith("扫描用时") || rows.Items.Count == 0 || map.Children.Count == 0 ||
                    rows.ItemContainerGenerator.ContainerFromIndex(0) == null)
                    throw new InvalidOperationException("Result page was not laid out.");
                Console.WriteLine(JsonSerializer.Serialize(new { ready = true, scanMs = clock.Elapsed.TotalMilliseconds,
                    allocated, peak = process.PeakWorkingSet64, privateBytes = process.PrivateMemorySize64 }));
                long Count(string name) => long.Parse(((TextBlock)view.FindName(name)).Text, NumberStyles.Number);
                Console.WriteLine(JsonSerializer.Serialize(new { files = Count("FileValue"), directories = Count("DirValue"),
                    rootRows = rows.Items.Count, mapTiles = map.Children.Count }));
                app.Shutdown(0);
            }
            catch (Exception ex)
            {
                Console.Error.WriteLine(ex.GetType().Name);
                app.Shutdown(1);
            }
        };
        window.Show();
        return app.Run();
    }
}
