using System.Diagnostics;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using Atlas;

internal static class Program
{
    [STAThread]
    private static int Main(string[] args)
    {
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        int code = 0;
        app.Dispatcher.InvokeAsync(async () =>
        {
            try { await CheckQueue(args); }
            catch (Exception ex) { Console.Error.WriteLine(ex); code = 1; }
            finally { app.Shutdown(); }
        });
        app.Run();
        return code;
    }

    private static void Require(bool condition, string description)
    {
        if (!condition) throw new Exception(description);
    }

    private static async Task CheckCase(TransferView view, string root)
    {
        string sensitive = Directory.CreateDirectory(Path.Combine(root, "sensitive")).FullName;
        using var setup = Process.Start(new ProcessStartInfo("fsutil.exe")
        {
            UseShellExecute = false, CreateNoWindow = true,
            ArgumentList = { "file", "setCaseSensitiveInfo", sensitive, "enable" }
        })!;
        await setup.WaitForExitAsync();
        if (setup.ExitCode != 0)
        {
            Console.WriteLine("SKIP case-sensitive fixture unavailable");
            return;
        }

        string upper = Path.Combine(sensitive, "A.txt"), lower = Path.Combine(sensitive, "a.txt");
        File.WriteAllText(upper, "upper");
        File.WriteAllText(lower, "lower");
        string[] sources = [upper, lower, upper];
        view.Prepare([upper], null);
        view.AddSources(sources);
        Require(view.SourcesBox.Text == upper + Environment.NewLine + lower, "case-sensitive selection");
        view.Prepare([], null);

        void Verify(string destination)
        {
            Require(File.ReadAllText(Path.Combine(destination, "A.txt")) == "upper" &&
                    File.ReadAllText(Path.Combine(destination, "a.txt")) == "lower", "case-sensitive contents");
        }

        string alias = Path.Combine(root, "Mixed.txt");
        File.WriteAllText(alias, "mixed");
        string[] aliases = [alias, Path.Combine(root, "mixed.txt")];
        string safe = Directory.CreateDirectory(Path.Combine(sensitive, "safe")).FullName;
        var copy = await TransferEngine.RunAsync(new(sources, safe, true, true), _ => { }, default);
        Require(copy.Files == 2 && copy.Errors == 0, $"Safe copied {copy.Files}: {string.Join(", ", copy.Notes)}");
        Verify(safe);
        copy = await TransferEngine.RunAsync(new(sources, root, true, true), _ => { }, default);
        Require(copy.Errors == 1 && !copy.Changed && copy.Notes.Any(n => n.Contains("大小写") && n.Contains(upper) && n.Contains(lower) && n.Contains("未写入")), "Safe case conflict");

        string robo = Directory.CreateDirectory(Path.Combine(sensitive, "robo")).FullName;
        var result = await RobocopyEngine.RunAsync(new(sources, robo), _ => { }, default);
        Require(result.CompletedBatches == 2 && result.Errors == 0, $"Robo batches {result.CompletedBatches}");
        Verify(robo);
        copy = await TransferEngine.RunAsync(new(aliases, safe, true, true), _ => { }, default);
        Require(copy.Files == 1 && copy.Errors == 0, "ordinary case aliases");
        result = await RobocopyEngine.RunAsync(new(aliases, robo), _ => { }, default);
        Require(result.CompletedBatches == 1 && result.Errors == 0, "ordinary Robo aliases");
        result = await RobocopyEngine.RunAsync(new(sources, root), _ => { }, default);
        Require(result.Errors == 1 && !result.Changed && result.Notes.Any(n => n.Contains("同一目标") && n.Contains(upper) && n.Contains(lower) && n.Contains("未写入")), "Robo case conflict");
        Console.WriteLine("PASS WPF selection, Safe and Robocopy case-sensitive files and conflicts");
    }

    private static async Task CheckQueue(string[] args)
    {
        string temp = Path.TrimEndingDirectorySeparator(Path.GetFullPath(Path.GetTempPath()));
        var fixture = Directory.CreateDirectory(Path.Combine(temp, "AtlasRoboUI-" + Guid.NewGuid().ToString("N")));
        var view = new TransferView();
        var window = new Window
        {
            Content = view, Width = 668, Height = 510, ShowInTaskbar = false, ShowActivated = false,
            Opacity = 0, WindowStyle = WindowStyle.None
        };
        var refreshed = new List<string>();
        view.FilesChanged += refreshed.Add;
        var activity = new List<string>();
        view.ActivityChanged += activity.Add;
        T Element<T>(string name) where T : FrameworkElement => (T)view.FindName(name);
        void Click(string name) => Element<Button>(name).RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
        string Detail() => Element<TextBlock>("Details").Text;
        string Notes() => Element<TextBox>("Notes").Text;
        var engine = Element<ComboBox>("EngineBox");
        var policy = Element<ComboBox>("ConflictBox");
        var verify = Element<CheckBox>("VerifyBox");
        var restart = Element<CheckBox>("RestartBox");
        var grid = Element<DataGrid>("JobGrid");
        string State(int index) => (string)grid.Items[index].GetType().GetProperty("State")!.GetValue(grid.Items[index])!;
        async Task WaitForDrain()
        {
            var clock = Stopwatch.StartNew();
            while (view.IsBusy && clock.Elapsed < TimeSpan.FromSeconds(25)) await Task.Delay(25);
            Require(!view.IsBusy, "queue did not finish");
        }
        try
        {
            window.Show();
            Require(view.FindName("QueueHint") is TextBlock { IsVisible: true }, "empty queue shows guidance");
            if (!args.Contains("--queue-only")) await CheckCase(view, fixture.FullName);
            if (args.Contains("--case-only")) return;
            Require(engine.SelectedIndex == 0 && verify.IsEnabled, "default Atlas verification");
            verify.IsChecked = true;
            engine.SelectedIndex = 1;
            Require(!verify.IsEnabled && verify.IsChecked == false && !restart.IsEnabled, "Robo skip options");
            policy.SelectedIndex = 1;
            Require(restart.IsEnabled, "differential mode enables /Z");
            restart.IsChecked = true;
            view.UpdateLayout();
            foreach (string name in new[] { "EngineBox", "ConflictBox", "QueueButton", "RestartBox", "DestinationBox", "PolicyHint" })
            {
                var control = Element<FrameworkElement>(name);
                var topLeft = control.TranslatePoint(new Point(0, 0), view);
                Require(topLeft.X >= 0 && topLeft.Y >= 0 && topLeft.X + control.ActualWidth <= view.ActualWidth + 1 &&
                    topLeft.Y + control.ActualHeight <= view.ActualHeight + 1, $"visible compact layout: {name}");
            }

            var source = fixture.CreateSubdirectory("来源");
            var targetA = fixture.CreateSubdirectory("目标 A");
            var targetB = fixture.CreateSubdirectory("目标 B");
            var nativeTarget = fixture.CreateSubdirectory("Atlas 目标");
            string file = Path.Combine(source.FullName, "样本 copy.txt");
            string waiting = Path.Combine(source.FullName, "锁定.txt");
            await File.WriteAllTextAsync(file, "更新后的测试数据");
            await File.WriteAllTextAsync(waiting, "locked fixture");
            string destinationFile = Path.Combine(targetB.FullName, Path.GetFileName(file));
            await File.WriteAllTextAsync(destinationFile, "old");
            using (File.Open(waiting, FileMode.Open, FileAccess.Read, FileShare.None))
            {
                view.Prepare([waiting], targetA.FullName);
                Click("QueueButton");
                Require(view.IsRobocopyRunning, "exit dialog knows active backend");
                view.Prepare([file], targetB.FullName);
                Click("QueueButton");
                engine.SelectedIndex = 0;
                verify.IsChecked = true;
                view.Prepare([file], nativeTarget.FullName);
                Click("QueueButton");
                grid.SelectedIndex = 1;
                Require(Detail().Contains("差异更新") && Detail().Contains("/Z"), "queued options were snapshotted");
                view.Prepare([file], targetA.FullName);
                Click("QueueButton");
                grid.SelectedIndex = 3;
                Click("CancelButton");
                Require(State(3) == "已取消" && activity[^1].Contains("锁定.txt"), "queued cancellation must preserve active header");
                grid.SelectedIndex = 0;
                Click("CancelButton");
                await WaitForDrain();
            }
            Require(!Element<TextBlock>("QueueHint").IsVisible, "jobs replace guidance");
            Require(activity[0].Contains("锁定.txt") && activity.Any(a => a.Contains("已取消")) &&
                activity[^1].Contains("已完成"), "queue activity follows jobs across engines");
            Require(State(0) == "已取消" && State(1) == "已完成" && State(2) == "已完成", "mixed-backend queue state");
            Require(!view.IsRobocopyRunning && refreshed.Contains(targetB.FullName) && refreshed.Contains(nativeTarget.FullName),
                "refresh destinations after both backends");
            Require(File.ReadAllText(destinationFile) == File.ReadAllText(file), "differential target contents");
            Require(File.ReadAllText(Path.Combine(nativeTarget.FullName, Path.GetFileName(file))) == File.ReadAllText(file),
                "native target contents");
            grid.SelectedIndex = 1;
            Require(Detail().Contains("/MT:8 /R:2 /W:1 /Z") && Detail().Contains("1 / 1 批") &&
                Notes().Contains("退出码"), "finished task settings and native batch report");
            grid.SelectedIndex = 2;
            Require(Detail().Contains("SHA-256"), "native verification retained");

            engine.SelectedIndex = 1;
            view.Prepare([file], targetB.FullName);
            Click("QueueButton");
            await WaitForDrain();
            Require(State(4) == "完成（未复制文件）" && !Detail().Contains("/Z"), "skip state and per-engine settings");
            view.Prepare([Path.Combine(source.FullName, "missing")], targetB.FullName);
            Click("QueueButton");
            await WaitForDrain();
            Require(activity[^1].Contains("失败"), "failure remains visible outside transfer view");
            Require(State(5) == "失败" && Notes().Length > 0, "error state with details");
            string sibling = Path.Combine(source.FullName, "同批.txt");
            await File.WriteAllTextAsync(sibling, "batched");
            view.Prepare([file, sibling], targetB.FullName);
            Click("QueueButton");
            await WaitForDrain();
            Require(State(6) == "已完成" && Detail().Contains("1 / 1 批") &&
                File.ReadAllText(Path.Combine(targetB.FullName, Path.GetFileName(sibling))) == "batched",
                "same-parent skip+copy reports one successful batch");
            Console.WriteLine("PASS WPF queue: Robo differential /Z, skip and batched progress, cancellation, errors, per-job options, native SHA-256, destination refresh.");
        }
        finally
        {
            await view.StopAsync();
            window.Close();
            if (fixture.Parent?.FullName == temp && fixture.Name.StartsWith("AtlasRoboUI-", StringComparison.Ordinal))
                fixture.Delete(true);
        }
    }
}
