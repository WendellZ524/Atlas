using Atlas;
using System.IO;
using System.Windows;
using System.Windows.Controls;

internal static class Program
{
    [STAThread]
    static int Main(string[] args)
    {
        var app = new App { ShutdownMode = ShutdownMode.OnExplicitShutdown };
        Application.LoadComponent(app, new Uri("/Atlas;component/App.xaml", UriKind.Relative));
        int code = 1;
        app.Dispatcher.InvokeAsync(async () =>
        {
            var temp = Directory.CreateTempSubdirectory("AtlasDock-");
            try
            {
                await CheckLinks(temp.FullName);
                code = 0;
            }
            catch (Exception e) { Console.Error.WriteLine(e); }
            finally { app.Shutdown(); }
        });
        app.Run();
        return code;
    }

    static void Check(bool condition, string message)
    {
        if (!condition) throw new InvalidOperationException(message);
    }

    static async Task CheckLinks(string root)
    {
        var tabs = new BrowserTabs();
        await tabs.NavigateAsync(root);
        var page = tabs.Active;
        string literal = Directory.CreateDirectory(Path.Combine(root, "100%TEMP% [1] 中文")).FullName;
        string other = Directory.CreateDirectory(Path.Combine(root, "other")).FullName;
        var sends = new List<string>();
        bool idle = true;
        using var link = new DirectoryLink(page, path =>
        {
            if (idle) sends.Add(path);
            return idle;
        });
        await link.ReportAsync(root);
        await link.ReportAsync(literal);
        Check(page.CurrentDirectory == literal && sends.Count == 0, "Shell cd must not echo back");
        await page.NavigateAsync(other);
        Check(sends.SequenceEqual([other]), "Committed navigation did not reach shell");
        await link.ReportAsync(other);
        link.Active = false;
        await link.ReportAsync(literal);
        Check(page.CurrentDirectory == other, "Inactive shell changed browser");
        await link.ActivateAsync();
        Check(page.CurrentDirectory == literal && sends.Count == 1, "Reactivating did not restore the session directory");
        idle = false;
        await page.NavigateAsync(root);
        Check(sends.Count == 1 && link.OutOfSync, "Busy shell received input");
        idle = true;
        link.Follow = false;
        await link.ReportAsync(literal);
        Check(page.CurrentDirectory == root, "Unlinked shell changed browser");
        await page.NavigateAsync(other);
        Check(sends.Count == 1 && page.CurrentDirectory == other, "Unlinked navigation crossed sides");
        link.Follow = true;
        await link.ReportAsync(other);
        await tabs.OpenNewTabAsync();
        await link.ReportAsync(root);
        Check(page.CurrentDirectory == root && tabs.CurrentDirectory == other, "Background tab changed foreground");
        await link.ReportAsync(Path.Combine(root,"missing"));
        Check(page.CurrentDirectory == root && link.OutOfSync, "Invalid path changed browser state");
        Check(!DirectoryLink.Allowed(@"\\not-a-local-drive\share", false) &&
              !DirectoryLink.Allowed(@"\\?\UNC\server\share", true) &&
              !DirectoryLink.Allowed(@"\\wsl.localhost\Ubuntu\home", false) &&
              !DirectoryLink.Allowed("relative", false), "Invalid shell directory accepted");
        Console.WriteLine("PASS tab isolation, literal directories, no echo, busy, unlink and invalid path");
        Directory.Delete(literal);
        Directory.Delete(other);
        Directory.Delete(root);
    }
}
