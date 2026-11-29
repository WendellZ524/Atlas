using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Threading;
using Atlas.Scan;
using Microsoft.Win32;

namespace Atlas;

public partial class ScanView : UserControl
{
    private static readonly string[] TileColors =
        ["#96D2C3", "#B1CCD8", "#E7C990", "#A8C6B2", "#ADC2E4", "#DBB9AA", "#A5D7D5", "#C5C6DC"];
    private static readonly Brush[] TileBrushes = TileColors.Select(color =>
    {
        var brush = new SolidColorBrush((Color)ColorConverter.ConvertFromString(color));
        brush.Freeze();
        return (Brush)brush;
    }).ToArray();
    private CancellationTokenSource? active;
    private SpaceResult? result;
    private SpaceNode? level;
    private readonly Func<char, CancellationToken, IProgress<MftReadProgress>, Task<MftSnapshot>> readMft;
    private readonly Func<string, char?> selectVolume;
    public event Action<string>? RevealRequested;

    public ScanView() : this(MftVolume.EligibleDrive, MftBroker.ScanAsync) { }

    internal ScanView(Func<string, char?> selectVolume, Func<char, CancellationToken, IProgress<MftReadProgress>, Task<MftSnapshot>> readMft)
    {
        this.selectVolume = selectVolume;
        this.readMft = readMft;
        InitializeComponent();
        RootInput.Text = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
    }

    public void Cancel() => active?.Cancel();

    public async Task ScanAsync(string directory)
    {
        Cancel();
        using var current = new CancellationTokenSource();
        active = current;
        SpaceScanner? scanner = null;
        MftReadProgress mftProgress = default;
        var elapsed = Stopwatch.StartNew();
        var timer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(175) };
        timer.Tick += (_, _) =>
        {
            if (active != current) return;
            if (scanner != null) UpdateMetrics(scanner.Bytes, scanner.FileCount, scanner.DirectoryCount);
            else if (mftProgress.BuildingTree)
                MapHint.Text = $"已读 {mftProgress.Records:N0} 条 MFT 记录，正在汇总目录…";
            else if (mftProgress.Records > 0)
                MapHint.Text = $"已读 {mftProgress.Records:N0} 条 MFT 记录 · {elapsed.Elapsed.TotalSeconds:0} 秒";
            else MapHint.Text = $"等待读取 NTFS 主文件表… {elapsed.Elapsed.TotalSeconds:0} 秒";
        };
        RootInput.Text = directory;
        ScanAction.Content = "取消扫描";
        result = null;
        level = null;
        LevelPath.Text = "";
        Rows.ItemsSource = null;
        Map.Children.Clear();
        UpButton.IsEnabled = false;
        MapHint.Text = "正在读取目录…";
        MapHint.Visibility = Visibility.Visible;
        State.Text = "正在扫描，可继续使用文件浏览和传输。";
        SizeValue.Text = FileValue.Text = DirValue.Text = "—";
        SizeValue.ToolTip = null;
        bool automatic = ScanMethod.SelectedIndex == 0;
        ScanMethod.IsEnabled = false;
        timer.Start();
        try
        {
            MftSnapshot? mft = null;
            string? fallback = null;
            char? volume = automatic ? await Task.Run(() => selectVolume(directory), current.Token) : null;
            current.Token.ThrowIfCancellationRequested();
            if (volume is char letter)
            {
                State.Text = $"NTFS 整盘扫描 · 正在请求授权并读取 {letter}: 的主文件表。";
                var progress = new Progress<MftReadProgress>(value => mftProgress = value);
                try { mft = await readMft(letter, current.Token, progress); }
                catch (Exception ex) when (ex is Win32Exception or IOException or UnauthorizedAccessException
                    or InvalidDataException or NotSupportedException or TimeoutException)
                {
                    current.Token.ThrowIfCancellationRequested();
                    fallback = ex is Win32Exception { NativeErrorCode: 1223 } ? "未获管理员授权" : $"MFT 未完成（{ex.Message}）";
                }
            }
            current.Token.ThrowIfCancellationRequested();
            SpaceResult found;
            string summary;
            if (mft != null)
            {
                found = mft.Result;
                UpdateMetrics(found.Root.Bytes, mft.Files, mft.Directories);
                summary = $"扫描用时 {found.Elapsed.TotalSeconds:0.##} 秒 · NTFS 主文件表（MFT），含授权等待共 {elapsed.Elapsed.TotalSeconds:0.##} 秒";
                if (mft.Skipped != 0) summary += $"，跳过重解析点 {mft.Skipped:N0} 项";
                if (mft.Omitted != 0) summary += $"，有 {mft.Omitted:N0} 项记录无法完整归入目录";
            }
            else
            {
                scanner = new SpaceScanner();
                MapHint.Text = "正在读取目录…";
                State.Text = fallback == null ? "正在扫描目录，可继续使用文件浏览和传输。" : $"{fallback}，已改用目录扫描。";
                found = await scanner.ScanAsync(directory, current.Token);
                if (active != current) return;
                current.Token.ThrowIfCancellationRequested();
                UpdateMetrics(scanner.Bytes, scanner.FileCount, scanner.DirectoryCount);
                summary = $"扫描用时 {found.Elapsed.TotalSeconds:0.##} 秒 · 目录扫描";
                if (fallback != null) summary += $"（{fallback}）";
                if (scanner.SkippedLinks > 0) summary += $"，跳过重解析点 {scanner.SkippedLinks:N0} 项";
                if (scanner.ErrorCount > 0) summary += $"，读取失败 {scanner.ErrorCount:N0} 处。首个错误 {scanner.FirstError}";
            }
            if (active != current) return;
            current.Token.ThrowIfCancellationRequested();
            result = found;
            LevelMode.IsChecked = true;
            ShowLevel(found.Root);
            State.Text = summary + "。按目录项统计，硬链接分别计数。";
        }
        catch (OperationCanceledException)
        {
            if (active != current) return;
            if (scanner != null) UpdateMetrics(scanner.Bytes, scanner.FileCount, scanner.DirectoryCount);
            State.Text = scanner == null ? "扫描已取消。" : "扫描已取消。计数显示已读取部分。";
            MapHint.Text = "扫描已取消";
        }
        catch (Exception ex)
        {
            if (active != current) return;
            State.Text = "读取失败 · " + ex.Message;
            MapHint.Text = "请检查路径并重试";
        }
        finally
        {
            timer.Stop();
            if (active == current)
            {
                active = null;
                ScanMethod.IsEnabled = true;
                ScanAction.Content = "开始扫描";
            }
        }
    }

    private void UpdateMetrics(long bytes, long files, long directories)
    {
        SizeValue.Text = SpaceNode.FormatSize(bytes);
        SizeValue.ToolTip = $"{bytes:N0} 字节";
        FileValue.Text = files.ToString("N0");
        DirValue.Text = directories.ToString("N0");
    }

    private async void ScanClick(object sender, RoutedEventArgs e)
    {
        if (active != null) Cancel();
        else await StartInput();
    }

    private async Task StartInput()
    {
        string path = RootInput.Text.Trim().Trim('"');
        if (!Path.IsPathFullyQualified(path))
        {
            State.Text = "请输入完整的文件夹或驱动器路径。";
            return;
        }
        await ScanAsync(path);
    }

    private async void RootKeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key != Key.Enter) return;
        e.Handled = true;
        await StartInput();
    }

    private async void ChooseClick(object sender, RoutedEventArgs e)
    {
        var dialog = new OpenFolderDialog { Title = "选择要分析的文件夹或驱动器" };
        if (dialog.ShowDialog(Window.GetWindow(this)) == true) await ScanAsync(dialog.FolderName);
    }

    private void ShowLevel(SpaceNode node)
    {
        level = node;
        LevelPath.Text = node.FullPath;
        LevelPath.ToolTip = LevelPath.Text;
        UpButton.IsEnabled = node.Parent != null;
        RefreshRows();
        DrawMap();
    }

    private void RefreshRows()
    {
        if (Rows == null) return;
        Rows.ItemsSource = TopMode?.IsChecked == true ? result?.Largest : level?.Children;
    }

    private void DrawMap()
    {
        Map.Children.Clear();
        if (level == null) return;
        var tiles = TreemapLayout.Compute(level, (float)Map.ActualWidth, (float)Map.ActualHeight);
        MapHint.Visibility = tiles.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        MapHint.Text = level.IsSkipped ? "此目录已跳过" : "当前目录没有可绘制的文件数据";
        int index = 0;
        foreach (var tile in tiles)
        {
            double width = Math.Max(0, tile.Rect.Width - 1.5);
            double height = Math.Max(0, tile.Rect.Height - 1.5);
            string name = tile.IsAggregate ? "其他项目" : tile.Node.Name;
            string label = name;
            if (!tile.IsAggregate) label += " · " + tile.Node.DisplaySize;
            var content = new StackPanel { ClipToBounds = true };
            if (width > 24 && height > 19)
            {
                content.Children.Add(new TextBlock
                {
                    Text = name, TextTrimming = TextTrimming.CharacterEllipsis,
                    FontWeight = FontWeights.SemiBold, FontSize = 12, MaxWidth = Math.Max(0, width - 12)
                });
                if (!tile.IsAggregate && height > 44 && width > 56)
                    content.Children.Add(new TextBlock { Text = tile.Node.DisplaySize, FontSize = 11 });
            }
            var button = new Button
            {
                Content = content, ToolTip = label, Tag = tile,
                Background = tile.IsAggregate ? Brushes.Gainsboro : TileBrushes[index % TileBrushes.Length],
                Foreground = Brushes.Black, Cursor = Cursors.Hand, Width = width, Height = height,
                MinWidth = 0, MinHeight = 0, Padding = width > 24 ? new Thickness(5, 3, 1, 1) : new Thickness(0),
                BorderThickness = new Thickness(0), Margin = new Thickness(0),
                HorizontalContentAlignment = HorizontalAlignment.Left, VerticalContentAlignment = VerticalAlignment.Top
            };
            AutomationProperties.SetName(button, label);
            button.Click += TileClick;
            Canvas.SetLeft(button, tile.Rect.X);
            Canvas.SetTop(button, tile.Rect.Y);
            Map.Children.Add(button);
            index++;
        }
    }

    private void TileClick(object sender, RoutedEventArgs e)
    {
        if (((Button)sender).Tag is not Tile tile || level == null) return;
        LevelMode.IsChecked = true;
        if (tile.IsAggregate)
        {
            var drawn = Map.Children.OfType<Button>()
                .Select(button => (Tile)button.Tag).Where(item => !item.IsAggregate)
                .Select(item => item.Node).ToHashSet();
            var first = level.Children.FirstOrDefault(child => !drawn.Contains(child));
            if (first != null) SelectRow(first);
        }
        else if (tile.Node.IsDirectory) ShowLevel(tile.Node);
        else SelectRow(tile.Node);
    }

    private void SelectRow(SpaceNode node)
    {
        Rows.SelectedItem = node;
        Rows.ScrollIntoView(node);
    }

    private void ModeChanged(object sender, RoutedEventArgs e) => RefreshRows();
    private void UpClick(object sender, RoutedEventArgs e)
    {
        if (level?.Parent is { } parent)
        {
            LevelMode.IsChecked = true;
            ShowLevel(parent);
        }
    }
    private void MapSizeChanged(object sender, SizeChangedEventArgs e) => DrawMap();
    private void SelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        if (RevealButton != null) RevealButton.IsEnabled = Rows.SelectedItem != null;
    }
    private void ActivateSelected()
    {
        if (Rows.SelectedItem is not SpaceNode selected) return;
        if (selected.IsDirectory) ShowLevel(selected);
        else RevealRequested?.Invoke(selected.FullPath);
    }
    private void RowDoubleClick(object sender, MouseButtonEventArgs e)
    {
        if (ItemsControl.ContainerFromElement(Rows, (DependencyObject)e.OriginalSource) is DataGridRow) ActivateSelected();
    }
    private void RowKeyDown(object sender, KeyEventArgs e)
    {
        if (e.Key != Key.Enter) return;
        e.Handled = true;
        ActivateSelected();
    }
    private void RevealClick(object sender, RoutedEventArgs e)
    {
        if (Rows.SelectedItem is SpaceNode selected) RevealRequested?.Invoke(selected.FullPath);
    }
}
