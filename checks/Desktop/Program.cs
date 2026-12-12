using System.Diagnostics;
using System.IO;
using System.Security.Cryptography;
using System.Text.Json;
using System.Windows.Automation;

// Drive the published executable through Windows UI Automation, in a new fixture on each run.
internal static class Program
{
    private static AutomationElement window = null!;
    private static Process app = null!;
    private static readonly TimeSpan Timeout = TimeSpan.FromSeconds(25);

    private static T Wait<T>(Func<T?> query, string description) where T : class
    {
        var watch = Stopwatch.StartNew();
        while (watch.Elapsed < Timeout)
        {
            if (app.HasExited) throw new InvalidOperationException($"Atlas exited ({app.ExitCode}) while waiting for {description}");
            try { if (query() is T hit) return hit; }
            catch (ElementNotAvailableException) { }
            Thread.Sleep(110);
        }
        throw new TimeoutException(description);
    }

    private static void Until(Func<bool> test, string description) => Wait(() => test() ? description : null, description);
    private static AutomationElement Element(string id) => Wait(() => window.FindFirst(TreeScope.Descendants,
        new PropertyCondition(AutomationElement.AutomationIdProperty, id)), id);
    private static T Pattern<T>(AutomationElement e, AutomationPattern pattern) => (T)e.GetCurrentPattern(pattern);
    private static void Invoke(string id) => Pattern<InvokePattern>(Element(id), InvokePattern.Pattern).Invoke();
    private static string Value(string id) => Pattern<ValuePattern>(Element(id), ValuePattern.Pattern).Current.Value;
    private static void SetValue(string id, string text) => Pattern<ValuePattern>(Element(id), ValuePattern.Pattern).SetValue(text);
    private static void Select(string id) => Pattern<SelectionItemPattern>(Element(id), SelectionItemPattern.Pattern).Select();
    private static void Choose(string comboId, string optionId)
    {
        var combo = Element(comboId);
        var dropdown = Pattern<ExpandCollapsePattern>(combo, ExpandCollapsePattern.Pattern);
        dropdown.Expand();
        var label = optionId == "RoboEngineOption" ? "Windows Robocopy" : "差异";
        var options = combo.FindAll(TreeScope.Descendants, Condition.TrueCondition).Cast<AutomationElement>().ToArray();
        var item = options.FirstOrDefault(option =>
            (option.Current.AutomationId == optionId || option.Current.Name.Contains(label)) &&
            option.TryGetCurrentPattern(SelectionItemPattern.Pattern, out _));
        if (item == null) throw new InvalidOperationException($"Missing selectable {optionId}: " +
            string.Join(" | ", options.Select(o => $"{o.Current.AutomationId} {o.Current.Name} {o.Current.ControlType.ProgrammaticName}")));
        Pattern<SelectionItemPattern>(item, SelectionItemPattern.Pattern).Select();
        if (dropdown.Current.ExpandCollapseState == ExpandCollapseState.Expanded) dropdown.Collapse();
    }
    private static AutomationElement DialogControl(string id) => Wait(() =>
    {
        var windows = AutomationElement.RootElement.FindAll(TreeScope.Children,
            new PropertyCondition(AutomationElement.ProcessIdProperty, app.Id));
        foreach (AutomationElement owned in windows)
        {
            var control = owned.FindFirst(TreeScope.Descendants, new PropertyCondition(AutomationElement.AutomationIdProperty, id));
            if (control != null) return control;
        }
        return null;
    }, id);
    private static string Hash(string file)
    {
        using var stream = File.OpenRead(file);
        return Convert.ToHexString(SHA256.HashData(stream));
    }

    private static void VerifySystemCopy(DirectoryInfo source, DirectoryInfo target, string largest)
    {
        var destination = target.CreateSubdirectory("系统引擎");
        var copiedFolder = destination.CreateSubdirectory(source.Name);
        string sameName = Path.Combine(copiedFolder.FullName, Path.GetFileName(largest));
        File.WriteAllText(sameName, "保留已有文件");
        File.WriteAllText(Path.Combine(copiedFolder.FullName, "仅在目标.txt"), "保留");
        source.CreateSubdirectory("空目录");
        File.WriteAllText(Path.Combine(source.FullName, "追加.txt"), "跨目录复制");
        Choose("EngineBox", "RoboEngineOption");
        SetValue("SourcesBox", source.FullName);
        SetValue("DestinationBox", destination.FullName);
        Invoke("QueueButton");
        Until(() => Directory.Exists(Path.Combine(copiedFolder.FullName, "空目录"))
            && File.Exists(Path.Combine(copiedFolder.FullName, "追加.txt")), "Robocopy copied folder contents");
        if (File.ReadAllText(sameName) != "保留已有文件") throw new IOException("Robocopy default conflict policy");
        Choose("ConflictBox", "UpdateOption");
        Pattern<TogglePattern>(Element("RestartBox"), TogglePattern.Pattern).Toggle();
        Invoke("QueueButton");
        Until(() => File.Exists(sameName) && new FileInfo(sameName).Length == new FileInfo(largest).Length &&
            SameContent(sameName, largest), "Robocopy differential /Z copy");
        if (File.ReadAllText(Path.Combine(copiedFolder.FullName, "仅在目标.txt")) != "保留")
            throw new IOException("Robocopy removed a destination-only item");
        Until(() => Element("Notes").Current.IsOffscreen == false && Value("Notes").Contains("退出码"),
            "Robocopy native exit status visible");
    }

    private static bool SameContent(string left, string right)
    {
        try { return Hash(left) == Hash(right); }
        catch (IOException) { return false; } // Native copy can still own the output handle.
    }

    private static JsonElement ReadDeviceSnapshot(string executable)
    {
        var start = new ProcessStartInfo(Path.GetFullPath(executable))
        {
            UseShellExecute = false, RedirectStandardOutput = true, CreateNoWindow = true
        };
        start.ArgumentList.Add("--disk-info");
        using var probe = Process.Start(start)!;
        var output = probe.StandardOutput.ReadToEndAsync();
        if (!probe.WaitForExit(45000))
        {
            probe.Kill(entireProcessTree: true);
            throw new TimeoutException("disk-info export");
        }
        if (probe.ExitCode != 0) throw new IOException("disk-info failed");
        using var data = JsonDocument.Parse(output.GetAwaiter().GetResult());
        if (data.RootElement.GetProperty("SchemaVersion").GetInt32() != 1) throw new IOException("disk-info schema");
        return data.RootElement.GetProperty("Volumes").Clone();
    }

    private static string CellText(AutomationElement cell)
    {
        if (cell.TryGetCurrentPattern(ValuePattern.Pattern, out var value))
            return ((ValuePattern)value).Current.Value;
        var content = cell.FindFirst(TreeScope.Descendants, new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.Text));
        return content?.Current.Name ?? cell.Current.Name;
    }

    private static void VerifyInventory(JsonElement snapshot)
    {
        Select("StorageMode");
        var inventory = Element("VolumeGrid");
        Until(() => Pattern<GridPattern>(inventory, GridPattern.Pattern).Current.RowCount > 0,
            "Windows disk inventory loaded");
        Until(() => Element("DiskMapping").Current.Name.Contains(@":\"), "physical mapping for selected drive");
        if (string.IsNullOrWhiteSpace(Element("DiskDetails").Current.Name))
            throw new InvalidOperationException("No hardware information or reason for unavailable data");
        var table = Pattern<GridPattern>(inventory, GridPattern.Pattern);
        // Compare the actual visible medium, bus and resolved model to Atlas's live export.
        foreach (var expected in snapshot.EnumerateArray().Where(v => v.GetProperty("Size").GetInt64() > 0))
        {
            string prefix = expected.GetProperty("Letter").GetString() + ":";
            int row = Enumerable.Range(0, table.Current.RowCount)
                .First(index => CellText(table.GetItem(index, 0)).StartsWith(prefix, StringComparison.OrdinalIgnoreCase));
            string bus = expected.GetProperty("Bus").GetString() ?? "";
            if (CellText(table.GetItem(row, 1)) != expected.GetProperty("Medium").GetString()
                || CellText(table.GetItem(row, 2)) != (bus.Length > 0 ? bus : "—")
                || CellText(table.GetItem(row, 3)) != expected.GetProperty("DeviceModel").GetString())
                throw new IOException($"Displayed disk properties differ from live export for {prefix}");
        }
        Invoke("ReloadStorage");
        Until(() => Element("ReloadStorage").Current.IsEnabled, "refresh disk information");
    }

    // Opt-in interactive check: the Windows consent prompt belongs to the user.
    private static int VerifyVolumeWindow(string executable, char drive, bool expectMft)
    {
        var start = new ProcessStartInfo(Path.GetFullPath(executable)) { UseShellExecute = false };
        start.ArgumentList.Add(Path.GetDirectoryName(start.FileName)!);
        using var probe = Process.Start(start)!;
        app = probe;
        try
        {
            window = Wait(() =>
            {
                app.Refresh();
                return app.MainWindowHandle == 0 ? null : AutomationElement.FromHandle(app.MainWindowHandle);
            }, "MFT desktop window");
            Select("ScanMode");
            if (!expectMft)
            {
                var selector = Element("ScanMethod");
                Pattern<ExpandCollapsePattern>(selector, ExpandCollapsePattern.Pattern).Expand();
                var option = Wait(() => selector.FindFirst(TreeScope.Descendants,
                    new AndCondition(new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.ListItem),
                    new PropertyCondition(AutomationElement.NameProperty, "普通目录扫描"))), "directory mode");
                Pattern<SelectionItemPattern>(option, SelectionItemPattern.Pattern).Select();
            }
            SetValue("RootInput", $"{drive}:\\");
            Invoke("ScanAction");
            var clock = Stopwatch.StartNew();
            while (clock.Elapsed < TimeSpan.FromMinutes(3))
            {
                string status = Element("State").Current.Name;
                if (status.StartsWith("扫描用时") || status.StartsWith("读取失败") || status.Contains("已取消"))
                {
                    // A fallback is useful to the UI, but must never pass as a successful MFT check.
                    bool mft = status.StartsWith("扫描用时") && status.Contains(" · NTFS 主文件表（MFT）");
                    Console.WriteLine(status.Split("。首个错误")[0]);
                    if (!status.StartsWith("扫描用时") || mft != expectMft) return 1;
                    Console.WriteLine($"Files={Element("FileValue").Current.Name}; folders={Element("DirValue").Current.Name}; logical={Element("SizeValue").Current.Name}");
                    Select("TopMode");
                    if (Pattern<GridPattern>(Element("Rows"), GridPattern.Pattern).Current.RowCount == 0)
                        throw new IOException("Expected a nonempty ranking on the test volume");
                    return 0;
                }
                Thread.Sleep(130);
            }
            throw new TimeoutException("Windows consent or MFT scan completion");
        }
        finally
        {
            if (!probe.HasExited) probe.CloseMainWindow();
        }
    }

    [MTAThread]
    private static int Main(string[] args)
    {
        if (args is [var exe, var mode, var letter] && mode is "--mft" or "--directory"
            && letter.Length == 1 && char.IsAsciiLetter(letter[0]))
            return VerifyVolumeWindow(exe, char.ToUpperInvariant(letter[0]), mode == "--mft");
        if (args.Length != 1 || !File.Exists(args[0])) throw new ArgumentException("Pass the path to Atlas.exe");
        var snapshot = ReadDeviceSnapshot(args[0]);
        var fixture = Directory.CreateTempSubdirectory("AtlasDesktop-");
        var workspace = fixture.CreateSubdirectory("工作目录");
        var source = workspace.CreateSubdirectory("素材");
        var target = fixture.CreateSubdirectory("目标目录");
        var largest = Path.Combine(source.FullName, "地形数据.bin");
        File.WriteAllBytes(largest, RandomNumberGenerator.GetBytes(256 * 1024));
        File.WriteAllText(Path.Combine(workspace.FullName, "说明.txt"), "测试目录");

        var start = new ProcessStartInfo(Path.GetFullPath(args[0])) { UseShellExecute = false };
        start.ArgumentList.Add(workspace.FullName);
        app = Process.Start(start)!;
        bool success = false;
        try
        {
            window = Wait(() =>
            {
                app.Refresh();
                return app.MainWindowHandle == 0 ? null : AutomationElement.FromHandle(app.MainWindowHandle);
            }, "main window");
            Until(() => Value("BrowserAddress") == workspace.FullName, "command-line directory navigation");
            Invoke("TerminalButton");
            Until(() => Element("TerminalLocation").Current.Name.Equals(workspace.FullName, StringComparison.OrdinalIgnoreCase),
                "packaged terminal prompt in the requested directory");
            Invoke("EndSession");
            Console.WriteLine("PASS packaged terminal startup and shutdown");
            SetValue("BrowserSearch", "说明.txt");
            Until(() => Element("BrowserList").FindAll(TreeScope.Children,
                new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.DataItem)).Count == 1, "filename filter");
            Invoke("BrowserNewTab");
            Until(() => Value("BrowserAddress") == workspace.FullName && Value("BrowserSearch") == "", "new tab");
            Invoke("BrowserCloseTab");
            Until(() => Value("BrowserSearch") == "说明.txt", "original tab preserved filter");
            SetValue("BrowserSearch", "");
            Invoke("BrowserAnalyze");
            Until(() => Element("FileValue").Current.Name.Trim() == "2", "scan of the current folder");
            Select("TopMode");
            var row = Wait(() => Element("Rows").FindFirst(TreeScope.Children,
                new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.DataItem)), "top file");
            Pattern<SelectionItemPattern>(row, SelectionItemPattern.Pattern).Select();
            Invoke("RevealButton");
            Until(() => Value("BrowserAddress") == source.FullName, "reveal largest file in its parent");
            Invoke("BrowserCopyTo");
            Until(() => Value("SourcesBox").Trim() == largest, "pass selected file to transfer");
            SetValue("DestinationBox", target.FullName);
            Pattern<TogglePattern>(Element("VerifyBox"), TogglePattern.Pattern).Toggle();
            Invoke("QueueButton");
            string copy = Path.Combine(target.FullName, Path.GetFileName(largest));
            Until(() => File.Exists(copy) && Hash(copy) == Hash(largest), "verified file at destination");
            VerifySystemCopy(source, target, largest);
            VerifyInventory(snapshot);
            Select("BrowserMode");
            Until(() => Value("BrowserAddress") == source.FullName, "browser location survives page changes");
            var invokeDialog = Task.Run(() => Invoke("BrowserNewFolder"));
            Pattern<ValuePattern>(DialogControl("NameInput"), ValuePattern.Pattern).SetValue("新样本");
            Pattern<InvokePattern>(DialogControl("NameAccept"), InvokePattern.Pattern).Invoke();
            invokeDialog.GetAwaiter().GetResult();
            Until(() => Directory.Exists(Path.Combine(source.FullName, "新样本")), "new folder submitted");
            Console.WriteLine("PASS  published desktop: browser/tabs, scan/reveal, Atlas SHA-256, Robocopy skip/update+/Z, disk inventory/refresh, folder creation");
            success = true;
            return 0;
        }
        finally
        {
            if (!app.HasExited)
            {
                app.CloseMainWindow();
                if (!app.WaitForExit(5000)) app.Kill();
            }
            app.Dispose();
            // On failure keep the generated test inputs for inspection.
            var temp = Path.TrimEndingDirectorySeparator(Path.GetFullPath(Path.GetTempPath()));
            if (success && string.Equals(fixture.Parent?.FullName, temp, StringComparison.OrdinalIgnoreCase)
                && fixture.Name.StartsWith("AtlasDesktop-", StringComparison.Ordinal))
                fixture.Delete(true);
            else Console.WriteLine("Fixture: " + fixture.FullName);
        }
    }
}
