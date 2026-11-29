using System.Text.Json;
using System.Windows;

namespace Atlas;

public partial class App : Application
{
    protected override async void OnStartup(StartupEventArgs e)
    {
        base.OnStartup(e);
        if (e.Args.FirstOrDefault() == "--mft-worker")
        {
            ShutdownMode = ShutdownMode.OnExplicitShutdown;
            Shutdown(await Scan.MftBroker.RunWorkerAsync(e.Args));
            return;
        }
        if (e.Args is ["--disk-info"])
        {
            ShutdownMode = ShutdownMode.OnExplicitShutdown;
            try
            {
                var result = await DiskInventory.ReadAsync();
                var snapshot = new
                {
                    SchemaVersion = 1,
                    result.Notice,
                    Volumes = result.Volumes.Select(v => new
                    {
                        v.Letter, v.Label, v.DiskNumber, v.Partition, v.Bus, v.Model, v.DeviceModel,
                        v.Medium, v.MediaSource, v.Size, v.Free, v.FileSystem, v.Members
                    })
                };
                await using var output = Console.OpenStandardOutput();
                await JsonSerializer.SerializeAsync(output, snapshot);
                await output.FlushAsync();
                Shutdown(0);
            }
            catch (Exception ex)
            {
                Console.Error.WriteLine(ex.Message);
                Shutdown(1);
            }
            return;
        }
        new MainWindow(e.Args.FirstOrDefault()).Show();
    }
}
