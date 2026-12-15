using System.Windows;
using System.Text.Json;
using Microsoft.Web.WebView2.Core;
using Atlas;

class Program
{
    static async Task CheckTerminalCopy(TerminalSurface surface, CoreWebView2 browser)
    {
        // Capture requests before the desktop clipboard, including duplicates and accidental input.
        var events = new List<string>();
        var done = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        surface.CopyRequested += text => events.Add("copy:" + text);
        surface.Input += text =>
        {
            events.Add("input:" + text);
            if (text == "end") done.TrySetResult();
        };
        async Task RightClick()
        {
            foreach (string type in new[] { "mousePressed", "mouseReleased" })
                await browser.CallDevToolsProtocolMethodAsync("Input.dispatchMouseEvent",
                    JsonSerializer.Serialize(new { type, x = 130, y = 40, button = "right",
                        buttons = type == "mousePressed" ? 2 : 0, clickCount = 1 }));
        }
        async Task CtrlC(int modifiers)
        {
            foreach (string type in new[] { "keyDown", "keyUp" })
                await browser.CallDevToolsProtocolMethodAsync("Input.dispatchKeyEvent",
                    JsonSerializer.Serialize(new { type, modifiers, key = "c", code = "KeyC", windowsVirtualKeyCode = 67 }));
        }

        await browser.ExecuteScriptAsync("term.clearSelection()");
        await RightClick();
        await browser.ExecuteScriptAsync("term.select(0, 0, 4)");
        await RightClick();
        await browser.ExecuteScriptAsync("term.select(0, 0, 2)");
        await CtrlC(10); // Ctrl+Shift+C
        await browser.ExecuteScriptAsync("term.select(0, 0, 4)");
        await CtrlC(2);
        await browser.CallDevToolsProtocolMethodAsync("Input.insertText", """{"text":"end"}""");
        await done.Task.WaitAsync(TimeSpan.FromSeconds(3));
        if (!events.SequenceEqual(["copy:中文", "copy:中", "input:\x03", "input:end"]))
            throw new InvalidOperationException("Unexpected copy/input sequence " + JsonSerializer.Serialize(events));
        Console.WriteLine("PASS right-click selection, empty selection, Ctrl+Shift+C and Ctrl+C interrupt");
    }

    [STAThread]
    static int Main()
    {
        var app = new Application();
        using var surface = new TerminalSurface();
        var window = new Window { Width = 600, Height = 300, Content = surface, ShowActivated = false };
        var result = new TaskCompletionSource<string>(TaskCreationOptions.RunContinuationsAsynchronously);
        surface.Failed += message => result.TrySetResult(message);
        surface.Input += data => result.TrySetResult(data);
        surface.Append("\x1b[2J\x1b[H中文\u001b[6n");
        window.Loaded += async (_, _) =>
        {
            var reply = await Task.WhenAny(result.Task, Task.Delay(15000));
            if (reply != result.Task) Console.Error.WriteLine("Timed out waiting for WebView2");

            if (reply != result.Task || result.Task.Result != "\x1b[1;5R") { app.Shutdown(1); return; }
            result = new(TaskCreationOptions.RunContinuationsAsynchronously);
            window.Content = null;
            await Task.Delay(150);
            surface.Append("</script><script>chrome.webview.postMessage('ibad')</script>");
            window.Content = surface;
            surface.FocusTerminal();
            var resized = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            surface.Resized += (cols, _) => { if (cols > 80) resized.TrySetResult(); };
            window.Width = 980;
            await Task.WhenAny(resized.Task, Task.Delay(5000));
            surface.Append("\x1b[3;9H\x1b[6n");
            await Task.WhenAny(result.Task, Task.Delay(5000));

            if (!resized.Task.IsCompleted || !result.Task.IsCompleted || result.Task.Result != "\x1b[3;9R") { app.Shutdown(2); return; }

            // Drive the browser with native input events without taking the desktop mouse or keyboard.
            var browser = ((Microsoft.Web.WebView2.Wpf.WebView2)surface.Content).CoreWebView2;
            var dropped = new TaskCompletionSource<string[]>(TaskCreationOptions.RunContinuationsAsynchronously);
            surface.FilesDropped += files => dropped.TrySetResult(files);
            result = new(TaskCreationOptions.RunContinuationsAsynchronously);
            await browser.CallDevToolsProtocolMethodAsync("Input.insertText", """{"text":"中文"}""");
            await Task.WhenAny(result.Task, Task.Delay(2000));
            if (!result.Task.IsCompleted || result.Task.Result != "中文") { app.Shutdown(5); return; }
            try { await CheckTerminalCopy(surface, browser); }
            catch (Exception e) { Console.Error.WriteLine(e); app.Shutdown(6); return; }
            result = new(TaskCreationOptions.RunContinuationsAsynchronously);
            var file = Environment.ProcessPath!;
            foreach (var type in new[] { "dragEnter", "dragOver", "drop" })
            {
                var data = new { items = Array.Empty<object>(), files = new[] { file }, dragOperationsMask = 1 };
                await browser.CallDevToolsProtocolMethodAsync("Input.dispatchDragEvent",
                    JsonSerializer.Serialize(new { type, x = 40, y = 40, data }));
            }
            await Task.WhenAny(dropped.Task, Task.Delay(2000));
            if (!dropped.Task.IsCompleted || !dropped.Task.Result.SequenceEqual(new[] { file }) || result.Task.IsCompleted)
            {
                Console.WriteLine("Drop failed");
                app.Shutdown(3);
                return;
            }
            var toggled = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
            surface.ToggleRequested += () => toggled.TrySetResult();
            await browser.CallDevToolsProtocolMethodAsync("Input.dispatchKeyEvent",
                """{"type":"keyDown","modifiers":2,"key":"`","code":"Backquote","windowsVirtualKeyCode":192}""");
            await Task.WhenAny(toggled.Task, Task.Delay(2000));
            app.Shutdown(toggled.Task.IsCompleted && !result.Task.IsCompleted ? 0 : 4);
        };
        int code = app.Run(window);
        Console.WriteLine(code == 0 ? "PASS VT, resize, remount, input, drop, toggle" : $"FAIL terminal check {code}");
        return code;
    }
}
