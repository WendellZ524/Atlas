using Atlas;
using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;

internal static class Program
{
    [STAThread]
    static int Main(string[] args)
    {
        var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        var button = new Style(typeof(Button));
        app.Resources.Add(typeof(Button), button);
        app.Resources.Add("PrimaryButton", new Style(typeof(Button), button));
        int code = 1;
        app.Dispatcher.BeginInvoke(async () =>
        {
            try { await CheckBrowser(args.Contains("--recycle")); code = 0; }
            catch (Exception ex) { Console.Error.WriteLine(ex); }
            finally { app.Shutdown(); }
        });
        app.Run();
        return code;
    }

    static void Require(bool value, string message)
    {
        if (!value) throw new InvalidOperationException(message);
    }

    static async Task CheckBrowser(bool checkRecycle)
    {
        string root = Directory.CreateTempSubdirectory("AtlasBrowserCheck-").FullName;
        try
        {
            string literal = Directory.CreateDirectory(Path.Combine(root, "%TEMP%")).FullName;
            var literalPage = new BrowserView();
            await literalPage.NavigateAsync(literal);
            Require(literalPage.CurrentDirectory == literal, "外部提供的路径被当作环境变量展开");
            Directory.Delete(literal);
            string source = BrowserFiles.CreateFolder(root, "来源");
            string destination = BrowserFiles.CreateFolder(root, "目标");
            string selected = Path.Combine(source, "file10.txt");
            string second = Path.Combine(source, "file2.txt");
            File.WriteAllText(selected, "十");
            File.WriteAllText(second, "二");
            Require(QuickPreview.Read(selected).Text == "十", "中文文本预览异常");
            string sample = Path.Combine(root, "sample.txt");
            File.WriteAllText(sample, new string('a', 100_000));
            Require(QuickPreview.Read(sample) is { Text.Length: 32768, Truncated: true }, "长文本必须限制预览");
            File.WriteAllBytes(sample, [0,1,2]);
            Require(QuickPreview.Read(sample).Text is null, "二进制文件不能当文本显示");
            string png = Path.Combine(root, "pixel.png");
            File.WriteAllBytes(png, Convert.FromBase64String("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="));
            Require(QuickPreview.Read(png).Image is { PixelWidth: 1, IsFrozen: true }, "PNG 预览异常");
            var icon = await Task.Run(() => FileThumbnail.Read(png, 96));
            Require(icon is { IsFrozen: true }, "Windows PNG thumbnail missing");
            Require(await Task.Run(() => FileThumbnail.Read(selected, 48)) is { IsFrozen: true }, "File icon missing");
            var photo = new BrowserItem("pixel.png", png, false, new FileInfo(png).Length, File.GetLastWriteTime(png));
            var pictureWindow = new PreviewWindow(photo);
            pictureWindow.Show();
            try
            {
                for (int i = 0; i < 100 && !(pictureWindow.Picture.Width > 0); i++) await Task.Delay(20);
                double fit = pictureWindow.Picture.Width;
                Require(fit > 0, "Image failed to fit viewport");
                pictureWindow.Larger.RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
                Require(pictureWindow.Picture.Width > fit && pictureWindow.Viewport.ScrollableHeight > 0, "No image scroll after zoom");
                pictureWindow.Fit.RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
                Require(pictureWindow.Picture.Width == fit, "Image reset failed");
            }
            finally { pictureWindow.Close(); }
            File.WriteAllBytes(png, [1,2,3]);
            Require(QuickPreview.Read(png).Image is null, "损坏图片应回退到文件信息");
            File.WriteAllBytes(png, [137,80,78,71,13,10,26,10,0,0]);
            Require(QuickPreview.Read(png).Image is null, "损坏图片应回退到文件信息");
            string hidden = Path.Combine(source, "隐藏.txt");
            File.WriteAllText(hidden, "隐藏");
            File.SetAttributes(hidden, FileAttributes.Hidden);
            string created = BrowserFiles.CreateFolder(source, "待更名");
            try { BrowserFiles.CreateFolder(source, "待更名"); throw new Exception("同名目录创建未被拒绝"); }
            catch (System.ComponentModel.Win32Exception) { }
            foreach (var invalid in new[] { "..", "bad\\child", "con.txt", "LPT1", "a." })
            {
                try { BrowserFiles.ValidChild(source, invalid); throw new Exception("接受了非法名称 " + invalid); }
                catch (ArgumentException) { }
            }
            var browser = new BrowserView();
            var grid = (DataGrid)browser.FindName("FilesGrid");
            var filter = (TextBox)browser.FindName("Search");
            await browser.NavigateAsync(source, selected);
            browser.Measure(new Size(460, 480));
            browser.Arrange(new Rect(0, 0, 460, 480));
            Require(filter.ActualWidth >= 125 && filter.TranslatePoint(new Point(filter.ActualWidth, 0), browser).X <= 460,
                "窄窗筛选框不可裁切");
            void Click(string name) => ((Button)browser.FindName(name)).RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
            var host = new Window { Content = browser, Width = 720, Height = 540, ShowActivated = false };
            host.Show();
            try
            {
                static IEnumerable<Image> Images(DependencyObject node)
                {
                    if (node is Image image) yield return image;
                    for (int n = 0; n < VisualTreeHelper.GetChildrenCount(node); n++)
                        foreach (var child in Images(VisualTreeHelper.GetChild(node, n))) yield return child;
                }
                static IEnumerable<FileThumbnail> Thumbs(DependencyObject node) => Images(node).OfType<FileThumbnail>();
                DrawingImage? folderIcon = null;
                void CheckFolder(DependencyObject view, int size)
                {
                    var image = Images(view).Single(i => i.DataContext is BrowserItem { IsFolder: true });
                    Require(image is not FileThumbnail && image.Source is DrawingImage { IsFrozen: true, Width: > 0 },
                        "Folder must use a frozen vector without a file preview control");
                    folderIcon ??= (DrawingImage)image.Source;
                    Require(ReferenceEquals(image.Source, folderIcon) && image.ActualWidth == size && image.ActualHeight == size,
                        $"Folder drawing not shared or wrong size at {size}");
                }
                host.UpdateLayout();
                CheckFolder(grid, 26);
                grid.SelectedItems.Add(grid.Items[0]);
                foreach (var mode in new[] { "列表", "小图标", "大图标", "超大图标", "大图标" })
                {
                    Click(mode == "大图标" && !browser.ZoomIn.IsEnabled ? "ZoomOut" : "ZoomIn");
                    host.UpdateLayout();
                    CheckFolder(browser.Tiles, mode switch { "列表" => 20, "小图标" => 40, "大图标" => 96, _ => 168 });
                    var first = (ListBoxItem)browser.Tiles.ItemContainerGenerator.ContainerFromIndex(0);
                    var next = (ListBoxItem)browser.Tiles.ItemContainerGenerator.ContainerFromIndex(1);
                    var delta = next.TranslatePoint(new Point(), first);
                    Require(mode == "列表" ? delta.Y > 0 && delta.X == 0 : delta.X > 0 && delta.Y == 0,
                        "Wrong item flow " + mode);
                    Require(browser.ZoomReset.Content.Equals(mode) && browser.Tiles.IsVisible && !grid.IsVisible &&
                        browser.Selection.Count == 2 && literalPage.FileList == literalPage.FilesGrid, "Mode or selection lost " + mode);
                }
                for (int i = 0; i < 100 && !Thumbs(browser.Tiles).Any(t => t.Snippet == "十"); i++) await Task.Delay(20);
                Require(Thumbs(browser.Tiles).Any(t => t.Snippet == "十" && t.Source == null && ((Grid)t.Parent).ActualWidth > 0), "Text thumbnail missing in row");
                Click("ZoomOut"); Click("ZoomOut"); Click("ZoomOut");
                Require(grid.IsVisible && grid.SelectedItems.Count == 2, "Reset lost selection");
                grid.SelectedItems.Remove(grid.Items[0]);
                filter.Text = "10";
                Click("ZoomIn"); Click("ZoomIn");
                Require(browser.Tiles.Items.Count == 1 && browser.Tiles.SelectedItem is BrowserItem { Name: "file10.txt" }, "Filter or selection lost");
                Click("ZoomReset");
                filter.Clear();
                for (int i = 0; i < 100 && !Thumbs(grid).Any(t => t.Source is BitmapSource && t.ActualWidth > 0); i++) await Task.Delay(20);
                Require(Thumbs(grid).Any(t => t.Source is BitmapSource && t.ActualWidth > 0), "File thumbnail missing in row");
                CheckFolder(grid, 26);
                var recycled = Thumbs(grid).First(t => t.Source is BitmapSource);
                recycled.DataContext = photo with { FullPath = Path.Combine(root, "missing.png") };
                Require(recycled.Source is DrawingImage { IsFrozen: true } && recycled.Source != folderIcon,
                    "A recycled file row must replace the previous bitmap with a document icon");
                recycled.ClearValue(FrameworkElement.DataContextProperty);
                Require(recycled.Source is BitmapSource, "Cached thumbnail did not replace the document icon");
            }
            finally { host.Content = null; host.Close(); }
            Console.WriteLine("PASS shared folder vectors, zoom, image viewport, visible thumbnail and text snippet");
            var preview = grid.ContextMenu!.Items.OfType<MenuItem>().Single(item => item.InputGestureText == "Space");
            var checkPreview = browser.Dispatcher.InvokeAsync(async () =>
            {
                var dialog = Application.Current.Windows.OfType<PreviewWindow>().Single();
                try
                {
                    var content = (TextBox)dialog.FindName("Contents");
                    for (int i = 0; i < 100 && !content.IsVisible; i++) await Task.Delay(20);
                    Require(content.IsVisible && content.Text == "十", "预览窗口未显示选中内容");
                    var original = content.FontSize;
                    dialog.Larger.RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
                    Require(content.FontSize > original, "Text zoom failed");
                    dialog.Fit.RaiseEvent(new RoutedEventArgs(Button.ClickEvent));
                    Require(content.FontSize == original, "Text zoom reset failed");
                }
                finally { dialog.Close(); }
            });
            preview.RaiseEvent(new RoutedEventArgs(MenuItem.ClickEvent));
            await await checkPreview;
            Console.WriteLine("PASS: narrow browser, preview dialog, text limit, binary fallback and PNG decoding");
            BrowserItem[] Items() => grid.Items.Cast<BrowserItem>().ToArray();
            Require(Items().Select(x => x.Name).SequenceEqual(new[] { "待更名", "file2.txt", "file10.txt" }), "名称排序或隐藏项过滤异常");
            Require(((BrowserItem?)grid.SelectedItem)?.FullPath == selected, "定位选择异常");
            filter.Text = "10";
            Require(Items().Length == 1 && Items()[0].FullPath == selected, "文件筛选异常");
            filter.Clear();
            var folder = Items().Single(x => x.FullPath == created);
            string renamed = BrowserFiles.Rename(folder, "新名称");
            Require(Directory.Exists(renamed) && !Directory.Exists(created), "目录重命名异常");
            await browser.NavigateAsync(Path.Combine(root, "失效位置"));
            Require(browser.CurrentDirectory == source && Items().Length == 3, "失败导航更改了已显示的位置");
            await Task.WhenAll(browser.NavigateAsync(root), browser.NavigateAsync(destination));
            Require(browser.CurrentDirectory == destination && Items().Length == 0, "较早的导航覆盖了最终请求");
            await browser.NavigateAsync(source, hidden);
            Require(((BrowserItem?)grid.SelectedItem)?.FullPath == hidden, "显式定位隐藏项失败");

            Require(await BrowserShell.RunAsync([second], destination, 0), "Shell 报告中止");
            Require(!File.Exists(second) && File.ReadAllText(Path.Combine(destination, "file2.txt")) == "二", "Shell 移动未保持内容");
            File.WriteAllText(second, "原始");
            try { await BrowserShell.RunAsync([second], destination, 0); throw new Exception("同名移动覆盖了目标"); }
            catch (IOException) { }
            Require(File.ReadAllText(second) == "原始" && File.ReadAllText(Path.Combine(destination, "file2.txt")) == "二", "冲突移动损坏了文件");
            Console.WriteLine("PASS: create, name validation, collision, rename, natural sort, filter, selection, navigation race, failed navigation, hidden reveal, Shell move and conflict");
            await CheckTabs(source, destination, selected);
            await CheckTargetRefresh(root);
            if (checkRecycle) await CheckRecycle(source);
        }
        finally
        {
            var temp = Path.GetFullPath(Path.GetTempPath());
            if (Path.GetDirectoryName(root) == Path.TrimEndingDirectorySeparator(temp)
                && Path.GetFileName(root).StartsWith("AtlasBrowserCheck-", StringComparison.Ordinal))
                Directory.Delete(root, true);
        }
    }

    static async Task CheckTabs(string source, string destination, string selected)
    {
        var workspace = new BrowserTabs();
        var strip = (TabControl)workspace.FindName("Tabs");
        BrowserView Page() => (BrowserView)((TabItem)strip.SelectedItem).Content;
        TextBox Search() => (TextBox)Page().FindName("Search");
        DataGrid List() => (DataGrid)Page().FindName("FilesGrid");
        Require(strip.Items.Count == 1, "启动时标签数量异常");
        await workspace.NavigateAsync(Path.Combine(source, "不存在的位置"));
        Require(workspace.CurrentDirectory.Length == 0 && strip.Items.Count == 1, "首次导航失败时未保留可用标签");
        await workspace.NavigateAsync(destination);
        await workspace.NavigateAsync(source, selected);
        Search().Text = "10";
        await workspace.OpenNewTabAsync();
        Require(strip.SelectedIndex == 1 && workspace.CurrentDirectory == source && Search().Text == "", "新标签初始化异常");
        string other = Path.Combine(destination, "file2.txt");
        await workspace.NavigateAsync(destination, other);
        Search().Text = "file2";
        strip.SelectedIndex = 0;
        Require(workspace.CurrentDirectory == source && Search().Text == "10"
            && ((BrowserItem?)List().SelectedItem)?.FullPath == selected, "切换标签丢失第一组选区");
        Require(((Button)Page().FindName("Back")).IsEnabled, "切换标签丢失目录历史");
        strip.SelectedIndex = 1;
        Require(workspace.CurrentDirectory == destination && Search().Text == "file2"
            && ((BrowserItem?)List().SelectedItem)?.FullPath == other, "第二个标签继承了其他标签的筛选或选区");
        var second = Page();
        workspace.CanCloseTab = _ => false;
        workspace.CloseActiveTab();
        Require(workspace.Active == second && strip.Items.Count == 2, "拒绝结束终端后关闭了文件标签");
        var closed = new List<BrowserView>();
        workspace.TabClosed += closed.Add;
        workspace.CanCloseTab = _ => true;
        workspace.CloseActiveTab();
        workspace.CloseActiveTab();
        Require(closed.Count == 1 && closed.Single() == second, "关闭文件标签时没有准确释放对应的终端");
        Require(strip.Items.Count == 1 && workspace.CurrentDirectory == source && Search().Text == "10"
            && ((BrowserItem?)List().SelectedItem)?.FullPath == selected, "关闭标签未还原先前视图");
        Console.WriteLine("PASS: tabs preserve independent locations, history, filters and selections; initial failure and final tab protected");
    }

    static async Task CheckRecycle(string source)
    {
        string name = $"AtlasRecycleCheck-{Guid.NewGuid():N}.txt";
        string path = Path.Combine(source, name);
        string content = Guid.NewGuid().ToString();
        File.WriteAllText(path, content);
        Require(await BrowserShell.RunAsync([path], null, 0), "回收操作中止");
        Require(!File.Exists(path), "回收后文件仍在原处");
        dynamic shell = Activator.CreateInstance(Type.GetTypeFromProgID("Shell.Application", true)!)!;
        dynamic bin = shell.NameSpace(10);
        dynamic? match = null;
        foreach (dynamic entry in bin.Items())
        {
            string? from = entry.ExtendedProperty("System.Recycle.DeletedFrom") as string;
            if (!string.Equals(from, source, StringComparison.OrdinalIgnoreCase)) continue;
            string display = entry.Name;
            if (display == name || display == Path.GetFileNameWithoutExtension(name))
            {
                Require(match is null, "回收站中有多个匹配的测试条目");
                match = entry;
            }
        }
        Require(match is not null, "在回收站中未找到本次测试文件");
        match!.InvokeVerb("undelete");
        for (int i = 0; i < 50 && !File.Exists(path); i++) await Task.Delay(100);
        Require(File.Exists(path) && File.ReadAllText(path) == content, "从回收站恢复后内容不符");
        Console.WriteLine("PASS: Recycle Bin metadata matched unique source and name; restored to original path with identical content");
    }

    static async Task CheckTargetRefresh(string root)
    {
        string destination = Directory.CreateDirectory(Path.Combine(root, "copy")).FullName;
        string child = Directory.CreateDirectory(Path.Combine(destination, "inside")).FullName;
        string sibling = Directory.CreateDirectory(Path.Combine(root, "copy-other")).FullName;
        File.WriteAllText(Path.Combine(child, "item-a.txt"), "a");
        File.WriteAllText(Path.Combine(child, "item-b.txt"), "b");
        var workspace = new BrowserTabs();
        var strip = (TabControl)workspace.FindName("Tabs");
        await workspace.NavigateAsync(child);
        var page = (BrowserView)((TabItem)strip.SelectedItem).Content;
        var list = (DataGrid)page.FindName("FilesGrid");
        var filter = (TextBox)page.FindName("Search");
        filter.Text = "item-";
        list.SelectAll();
        await workspace.OpenNewTabAsync();
        await workspace.NavigateAsync(sibling);
        var siblingPage = (BrowserView)((TabItem)strip.SelectedItem).Content;
        var siblingList = (DataGrid)siblingPage.FindName("FilesGrid");
        var before = siblingList.ItemsSource;
        File.WriteAllText(Path.Combine(child, "item-c.txt"), "c");
        await workspace.TargetChangedAsync(destination, true);
        Require(ReferenceEquals(before, siblingList.ItemsSource) && list.Items.Count == 2,
            "通知刷新了名称前缀相同的其他目录，或提前刷新了后台标签");
        strip.SelectedIndex = 0;
        await workspace.RefreshActiveIfNeededAsync();
        Require(list.Items.Count == 3 && list.SelectedItems.Count == 2 && filter.Text == "item-", "按需刷新丢失筛选或多选");
        File.Delete(Path.Combine(child, "item-a.txt"));
        await workspace.TargetChangedAsync(destination, false);
        Require(list.Items.Count == 3, "浏览页隐藏时提前刷新");
        await workspace.RefreshActiveIfNeededAsync();
        Require(list.Items.Count == 2 && list.SelectedItems.Count == 1 && ((BrowserItem)list.SelectedItems[0]!).Name == "item-b.txt",
            "返回浏览页后未更新删除项或丢失保留的选区");
        File.WriteAllText(Path.Combine(child, "item-d.txt"), "d");
        await workspace.TargetChangedAsync(child, true);
        Require(list.Items.Count == 3, "可见标签未立即刷新");
        var navigation = workspace.NavigateAsync(sibling);
        await Task.WhenAll(navigation, workspace.TargetChangedAsync(child, true));
        Require(workspace.CurrentDirectory == sibling, "刷新覆盖了用户导航");
        var committed = list.ItemsSource;
        await workspace.RefreshActiveIfNeededAsync();
        Require(ReferenceEquals(committed, list.ItemsSource), "失效的刷新标记未清理");
        Console.WriteLine("PASS: copy changes target only destination tabs, preserve filter and multiselection, defer hidden refresh and yield to navigation");
    }
}
