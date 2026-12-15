using System.IO;
using System.Windows;
using System.Windows.Threading;

namespace Atlas;

internal partial class TerminalPane
{
    private sealed class Instance : IDisposable
    {
        internal ShellSession Session { get; }
        internal DirectoryLink Link { get; }
        internal TerminalSurface Screen { get; } = new() { Visibility = Visibility.Collapsed };
        internal string Engine { get; }
        internal string? Status { get; private set; }
        internal bool Ended => Status != null;
        internal bool Busy => started && !Ended && !Session.IsIdle;
        private bool started, closed;

        internal Instance(TerminalPane owner, string engine)
        {
            Engine = engine;
            Session = new(engine, owner.page.CurrentDirectory);
            Link = new(owner.page, SendDirectory, engine == "WSL Bash");
            Link.Changed += owner.Refresh;
            void Post(Action action)
            {
                if (!owner.Dispatcher.HasShutdownStarted)
                    owner.Dispatcher.InvokeAsync(() => { if (!closed) action(); }, DispatcherPriority.Background);
            }
            void End(string message)
            {
                if (Ended) return;
                Status = message;
                Link.Dispose();
                Session.Dispose();
                owner.Refresh();
            }
            Session.Output += chunk => Post(() => Screen.Append(chunk));
            Session.DirectoryChanged += path => Post(async () =>
            {
                if (!Ended) await Link.ReportAsync(path);
            });
            Session.Exited += code => Post(() => End($"会话已结束 · 退出码 {code} · 点 ＋ 重新打开"));
            Screen.Failed += error => Post(() => End("终端显示失败，请检查 WebView2 · " + error));
            Screen.Resized += (cols, rows) =>
            {
                if (closed || Ended) return;
                try
                {
                    if (started) Session.Resize(cols, rows);
                    else
                    {
                        started = true;
                        Session.Start(cols, rows);
                    }
                }
                catch (Exception ex) { Post(() => End(ex.Message)); }
            };
            Screen.Input += input =>
            {
                if (closed || Ended || owner.current != this) return;
                try { Session.Write(input); }
                catch (IOException ex) { Post(() => End(ex.Message)); }
            };
            Screen.CopyRequested += text =>
            {
                if (closed || owner.current != this) return;
                try { Clipboard.SetText(text); }
                catch (System.Runtime.InteropServices.ExternalException)
                {
                    owner.Message("无法写入剪贴板，请稍后重试。");
                }
            };
            Screen.ToggleRequested += () => Post(() =>
            {
                if (owner.current == this) owner.Toggle();
            });
            Screen.FilesDropped += paths =>
            {
                if (closed || Ended || owner.current != this) return;
                try
                {
                    if (Session.TryInsertPaths(paths)) Screen.FocusTerminal();
                    else owner.Message("当前程序或路径不支持插入。没有发送任何输入。");
                }
                catch (IOException ex) { owner.Message(ex.Message); }
            };
        }

        private bool SendDirectory(string path)
        {
            if (!started || closed || Ended) return false;
            try { return Session.TryNavigate(path); }
            catch (IOException) { return false; }
        }

        public void Dispose()
        {
            if (closed) return;
            closed = true;
            Link.Dispose();
            Session.Dispose();
            Screen.Dispose();
        }
    }
}
