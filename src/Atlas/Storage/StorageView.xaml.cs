using System.Windows;
using System.Windows.Controls;

namespace Atlas;

public partial class StorageView : UserControl
{
    public event Action<string>? BrowseRequested;
    public event Action<string>? ScanRequested;
    private bool reading;

    public StorageView() => InitializeComponent();

    public async Task RefreshAsync()
    {
        if (reading) return;
        reading = true;
        ReloadStorage.IsEnabled = false;
        var previous = (VolumeGrid.SelectedItem as StorageVolume)?.Letter;
        InventoryStatus.Text = "正在读取 Windows 存储信息…";
        try
        {
            var result = await DiskInventory.ReadAsync();
            VolumeGrid.ItemsSource = result.Volumes;
            VolumeGrid.SelectedItem = result.Volumes.FirstOrDefault(volume => volume.Letter == previous)
                ?? result.Volumes.FirstOrDefault(volume => volume.Size > 0);
            InventoryStatus.Text = result.Notice ?? $"{result.Volumes.Length} 个盘符　·　更新于 {DateTime.Now:HH:mm:ss}";
        }
        catch (Exception ex)
        {
            InventoryStatus.Text = "本次查询失败 · " + ex.Message;
        }
        finally
        {
            ReloadStorage.IsEnabled = true;
            reading = false;
        }
    }

    private async void ReloadClick(object sender, RoutedEventArgs e) => await RefreshAsync();

    private void VolumeSelected(object sender, SelectionChangedEventArgs e)
    {
        var volume = VolumeGrid.SelectedItem as StorageVolume;
        DiskMapping.Text = volume == null ? "选择一个卷，查看它的物理映射。" : $"{volume.Root}　{volume.Mapping}";
        DiskDetails.Text = volume?.DeviceDetails ?? "";
        OpenVolume.IsEnabled = AnalyzeVolume.IsEnabled = volume is { Size: > 0 };
    }

    private void OpenClick(object sender, RoutedEventArgs e)
    {
        if (VolumeGrid.SelectedItem is StorageVolume volume) BrowseRequested?.Invoke(volume.Root);
    }
    private void AnalyzeClick(object sender, RoutedEventArgs e)
    {
        if (VolumeGrid.SelectedItem is StorageVolume volume) ScanRequested?.Invoke(volume.Root);
    }
}
