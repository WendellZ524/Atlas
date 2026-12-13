using System.Collections.ObjectModel;
using System.ComponentModel;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using Microsoft.Win32;

namespace Atlas;

public partial class TransferView : UserControl
{
    private sealed class Job : INotifyPropertyChanged
    {
        internal Job(CopyRequest request) { Native = request; }
        internal Job(RoboRequest request) { Robo = request; Amount = "待分批"; }
        internal CopyRequest? Native { get; }
        internal RoboRequest? Robo { get; }
        internal string Destination => Native?.Destination ?? Robo!.Destination;
        private string[] Sources => Native?.Sources ?? Robo!.Sources;
        internal string Options => Robo is { } robo
            ? $"Windows Robocopy · {(robo.Differential ? "差异更新" : "跳过已有文件")} · /MT:{robo.Threads} /R:{robo.Retries} /W:1{(robo.Restartable ? " /Z" : "")}"
            : $"Atlas 安全复制 · {(Native!.Overwrite ? "覆盖已有文件" : "跳过已有文件")}{(Native.Verify ? " · SHA-256 校验" : "")}";
        internal bool Waiting = true, Active;
        internal CancellationTokenSource? Cancellation;
        internal string Detail = "", Notes = "";
        public string Name => Sources.Length == 1
            ? Path.GetFileName(Path.TrimEndingDirectorySeparator(Sources[0]))
            : $"{Sources.Length} 个来源";
        public string Engine => Robo == null ? "Atlas" : "Robocopy";
        public bool Indeterminate => Active && Robo != null;
        public string State { get; set; } = "等待中";
        public string Amount { get; set; } = "0 B";
        public double Percent { get; set; }
        public event PropertyChangedEventHandler? PropertyChanged;
        internal void Refresh() => PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(null));
    }

    private readonly ObservableCollection<Job> jobs = [];
    private Task? runner;
    private bool stopping;
    public bool IsBusy => jobs.Any(j => j.Waiting || j.Active);
    public bool IsRobocopyRunning => jobs.Any(j => j.Active && j.Robo != null);
    public event Action<string>? FilesChanged;
    public event Action<string>? ActivityChanged;

    private long lastProgress;
    private void Announce(Job job)
    {
        lastProgress = Environment.TickCount64;
        var progress = job.Active
            ? job.Robo != null ? job.Amount : $"{job.Percent:F0}%"
            : job.State;
        ActivityChanged?.Invoke($"复制 · {progress} · {job.Name}");
    }

    public TransferView()
    {
        InitializeComponent();
        JobGrid.ItemsSource = jobs;
    }

    public void Prepare(string[] sources, string? destination)
    {
        SourcesBox.Text = string.Join(Environment.NewLine, sources);
        DestinationBox.Text = destination ?? "";
        InputError.Visibility = Visibility.Collapsed;
    }

    private void PickFiles(object sender, RoutedEventArgs e)
    {
        var dialog = new OpenFileDialog { Multiselect = true, Title = "添加要复制的文件" };
        if (dialog.ShowDialog(Window.GetWindow(this)) == true) AddSources(dialog.FileNames);
    }

    private void PickFolder(object sender, RoutedEventArgs e)
    {
        var dialog = new OpenFolderDialog { Multiselect = true, Title = "添加要复制的文件夹" };
        if (dialog.ShowDialog(Window.GetWindow(this)) == true) AddSources(dialog.FolderNames);
    }

    private void PickDestination(object sender, RoutedEventArgs e)
    {
        var dialog = new OpenFolderDialog { Title = "选择目标文件夹" };
        if (dialog.ShowDialog(Window.GetWindow(this)) == true) DestinationBox.Text = dialog.FolderName;
    }

    private string[] Sources() => SourcesBox.Text.Split(['\r', '\n'], StringSplitOptions.RemoveEmptyEntries)
        .Select(s => s.Trim().Trim('"')).Where(s => s.Length > 0).ToArray();

    internal void AddSources(string[] paths) => SourcesBox.Text = string.Join(Environment.NewLine,
        Sources().Concat(paths).Distinct(StringComparer.Ordinal));

    private bool IsRobocopy => EngineBox.SelectedIndex == 1;

    private void ChangeEngine(object sender, SelectionChangedEventArgs e)
    {
        if (PolicyHint == null) return;
        ConflictBox.SelectedIndex = 0;
        UpdateOption.Content = IsRobocopy ? "差异更新（大小或时间不同）" : "覆盖已有文件";
        VerifyBox.IsEnabled = !IsRobocopy;
        if (IsRobocopy) VerifyBox.IsChecked = false;
        RestartBox.Visibility = IsRobocopy ? Visibility.Visible : Visibility.Collapsed;
        UpdatePolicy();
    }

    private void ChangePolicy(object sender, SelectionChangedEventArgs e)
    {
        if (PolicyHint != null) UpdatePolicy();
    }

    private void UpdatePolicy()
    {
        bool differential = IsRobocopy && ConflictBox.SelectedIndex == 1;
        RestartBox.IsEnabled = differential;
        if (!differential) RestartBox.IsChecked = false;
        PolicyHint.Text = IsRobocopy
            ? "同目录文件合批，每批使用 8 线程。重试 2 次，间隔 1 秒。直接写入目标，中断可能留下部分文件。"
            : "逐文件暂存并提交，取消会清理当前临时文件。";
    }

    private void QueueRequest(object sender, RoutedEventArgs e)
    {
        if (stopping) return;
        var sources = Sources();
        string destination = DestinationBox.Text.Trim().Trim('"');
        if (sources.Length == 0 || string.IsNullOrWhiteSpace(destination))
        {
            InputError.Text = "请选择来源和目标文件夹，再加入队列。";
            InputError.Visibility = Visibility.Visible;
            return;
        }
        InputError.Visibility = Visibility.Collapsed;
        bool update = ConflictBox.SelectedIndex == 1;
        var job = IsRobocopy
            ? new Job(new RoboRequest(sources, destination, update, update && RestartBox.IsChecked == true, 8, 2))
            : new Job(new CopyRequest(sources, destination, update, VerifyBox.IsChecked == true));
        jobs.Add(job);
        JobGrid.SelectedItem = job;
        JobGrid.ScrollIntoView(job);
        if (runner == null || runner.IsCompleted) runner = DrainAsync();
    }

    private async Task DrainAsync()
    {
        while (!stopping && jobs.FirstOrDefault(j => j.Waiting) is { } job)
        {
            job.Waiting = false;
            job.Active = true;
            using var cts = new CancellationTokenSource();
            job.Cancellation = cts;
            job.State = "准备中";
            try
            {
                Refresh(job);
                Announce(job);
                bool changed = job.Robo is { } robo
                    ? await RunRobocopy(job, robo, cts.Token)
                    : await RunNative(job, job.Native!, cts.Token);
                if (changed) FilesChanged?.Invoke(job.Destination);
            }
            catch (OperationCanceledException) when (cts.IsCancellationRequested)
            {
                job.State = "已取消";
                job.Detail = job.Robo == null ? "已提交的文件保留。" : "目标中可能保留已写入的数据。";
                FilesChanged?.Invoke(job.Destination);
            }
            catch (Exception ex)
            {
                job.State = "失败";
                job.Detail = ex.Message;
                FilesChanged?.Invoke(job.Destination);
            }
            finally
            {
                job.Cancellation = null;
                job.Active = false;
                Refresh(job);
                Announce(job);
            }
        }
    }

    private async Task<bool> RunNative(Job job, CopyRequest request, CancellationToken token)
    {
        IProgress<CopyUpdate> updates = new Progress<CopyUpdate>(u =>
        {
            if (!job.Active || token.IsCancellationRequested) return;
            job.State = u.Phase;
            job.Amount = Bytes(u.CopiedBytes);
            job.Percent = u.TotalBytes == 0 ? 0 : Math.Clamp(100.0 * u.AccountedBytes / u.TotalBytes, 0, 100);
            job.Detail = $"{u.Phase}　{u.Path}\n已提交 {u.Files} 个文件　跳过 {u.Skipped} 项　错误 {u.Errors} 项";
            if (u.BytesPerSecond > 0)
            {
                job.Detail += $"　传输 {Bytes((long)u.BytesPerSecond)}/s";
                double seconds = Math.Max(0, u.TotalBytes - u.AccountedBytes) / u.BytesPerSecond;
                if (!request.Verify && seconds >= 1)
                    job.Detail += seconds >= 60 ? $"　剩余约 {Math.Ceiling(seconds / 60):N0} 分钟"
                        : $"　剩余约 {Math.Ceiling(seconds):N0} 秒";
            }
            Refresh(job);
            if (Environment.TickCount64 - lastProgress >= 500) Announce(job);
        });
        var result = await TransferEngine.RunAsync(request, updates.Report, token);
        job.Amount = Bytes(result.Bytes);
        job.State = result.Canceled ? "已取消" : result.Errors != 0
            ? (result.Changed ? "部分失败" : "失败") : result.Skipped != 0 ? "完成（有跳过）" : "已完成";
        if (!result.Canceled && result.Errors == 0) job.Percent = 100;
        job.Detail = $"已提交 {result.Files} 个文件　跳过 {result.Skipped} 项　错误 {result.Errors} 项";
        job.Notes = string.Join(Environment.NewLine, result.Notes);
        if (result.Errors + result.Skipped > result.Notes.Count)
            job.Notes += $"{Environment.NewLine}仅显示前 {result.Notes.Count} 条明细。";
        return result.Changed;
    }

    private async Task<bool> RunRobocopy(Job job, RoboRequest request, CancellationToken token)
    {
        IProgress<RoboUpdate> updates = new Progress<RoboUpdate>(u =>
        {
            if (!job.Active || token.IsCancellationRequested) return;
            job.State = u.Phase;
            job.Amount = u.TotalBatches == 0 ? "准备中" : $"{u.CompletedBatches} / {u.TotalBatches} 批";
            job.Detail = $"{u.Phase}　{u.Source}";
            Refresh(job);
            if (Environment.TickCount64 - lastProgress >= 500) Announce(job);
        });
        var result = await RobocopyEngine.RunAsync(request, updates.Report, token);
        job.Amount = result.TotalBatches == 0 ? "0 批" : $"{result.CompletedBatches} / {result.TotalBatches} 批";
        job.Percent = result.TotalBatches > 0 ? 100.0 * result.CompletedBatches / result.TotalBatches : 0;
        if (result.Canceled) job.State = "已取消";
        else if (result.Errors > 0) job.State = result.CompletedBatches > 0 ? "部分失败" : "失败";
        else if (result.NoCopyBatches == result.TotalBatches) job.State = "完成（未复制文件）";
        else if (result.NoCopyBatches > 0) job.State = "完成（有跳过）";
        else job.State = "已完成";
        job.Detail = $"成功处理 {result.CompletedBatches} / {result.TotalBatches} 批，错误 {result.Errors} 处。";
        if (result.Changed && (result.Canceled || result.Errors > 0))
        {
            job.Detail += " 该批可能已复制部分文件，写入中的文件可能不完整。";
            if (request.Restartable) job.Detail += " 可用相同路径和设置重新加入队列以续传。";
        }
        job.Notes = string.Join(Environment.NewLine, result.Notes);
        return result.Changed;
    }

    private static string Bytes(long bytes)
    {
        if (bytes < 1024) return $"{bytes} B";
        if (bytes < 1024L * 1024) return $"{bytes / 1024.0:F1} KiB";
        if (bytes < 1024L * 1024 * 1024) return $"{bytes / 1048576.0:F1} MiB";
        return $"{bytes / 1073741824.0:F2} GiB";
    }

    private void SelectJob(object sender, SelectionChangedEventArgs e) => UpdateSelection();

    private void Refresh(Job job)
    {
        job.Refresh();
        if (ReferenceEquals(JobGrid.SelectedItem, job)) UpdateSelection();
    }

    private void UpdateSelection()
    {
        if (Details == null) return;
        var job = JobGrid.SelectedItem as Job;
        CancelButton.IsEnabled = job != null && (job.Waiting || (job.Active && job.Cancellation?.IsCancellationRequested == false));
        if (job == null)
        {
            Details.Text = jobs.Count == 0 ? "队列为空" : "选择任务可查看详情";
            Notes.Visibility = Visibility.Collapsed;
            return;
        }
        Details.Text = $"{job.Options}\n目标　{job.Destination}\n{job.Detail}".TrimEnd();
        Notes.Text = job.Notes;
        Notes.Visibility = job.Notes.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
    }

    private void CancelSelected(object sender, RoutedEventArgs e)
    {
        if (JobGrid.SelectedItem is Job job) Cancel(job);
    }

    private void Cancel(Job job)
    {
        if (job.Waiting)
        {
            job.Waiting = false;
            job.State = "已取消";
            job.Detail = "在开始复制前取消";
            Announce(jobs.FirstOrDefault(j => j.Active) ?? job);
        }
        else if (job.Active)
        {
            job.State = "取消中";
            job.Cancellation?.Cancel();
        }
        Refresh(job);
    }

    public async Task StopAsync()
    {
        stopping = true;
        QueueButton.IsEnabled = false;
        try
        {
            foreach (var job in jobs.Where(j => j.Waiting || j.Active).ToArray()) Cancel(job);
            if (runner != null) await runner;
        }
        finally
        {
            stopping = false;
            QueueButton.IsEnabled = true;
        }
    }
}
