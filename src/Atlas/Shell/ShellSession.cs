using System.IO;
using System.Text;
using Microsoft.Win32;

namespace Atlas;

internal sealed class ShellSession(string engine, string directory) : IDisposable
{
    private const string Git = "Git Bash", PS = "PowerShell 7", WinPS = "Windows PowerShell 5.1", Wsl = "WSL Bash";
    private static readonly string? Distro = DefaultDistro();
    private static readonly Dictionary<string, string> Engines = Discover();
    internal static IReadOnlyList<string> Available { get; } = Engines.Keys.ToArray();

    private static string? DefaultDistro()
    {
        using var key = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Lxss");
        if (key?.GetValue("DefaultDistribution") is not string id) return null;
        using var distro = key.OpenSubKey(id);
        return distro?.GetValue("DistributionName") as string;
    }

    private static Dictionary<string, string> Discover()
    {
        var result = new Dictionary<string, string>();
        var pf = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles);
        var local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        void Add(string name, params string[] candidates)
        {
            if (candidates.FirstOrDefault(File.Exists) is string path) result.Add(name, path);
        }
        Add(Git, pf + @"\Git\usr\bin\bash.exe", local + @"\Programs\Git\usr\bin\bash.exe");
        var paths = (Environment.GetEnvironmentVariable("PATH") ?? "").Split(';')
            .Where(Path.IsPathFullyQualified).Select(p => Path.Combine(p, "pwsh.exe"));
        Add(PS, paths.Prepend(pf + @"\PowerShell\7\pwsh.exe").ToArray());
        Add(WinPS, Environment.SystemDirectory + @"\WindowsPowerShell\v1.0\powershell.exe");
        if (Distro != null) Add(Wsl, Environment.SystemDirectory + @"\wsl.exe");
        return result;
    }

    internal event Action<string>? Output, DirectoryChanged;
    internal event Action<int>? Exited;
    private readonly record struct Input(string? Text, int Columns = 0, int Rows = 0);
    private readonly System.Threading.Channels.Channel<Input> inputQueue =
        System.Threading.Channels.Channel.CreateUnbounded<Input>();
    private volatile bool win32Input;
    private readonly ConPty pty = new();
    private readonly object sync = new();
    private bool started, stopped, idle;
    private string workspace = "";
    internal bool IsIdle { get { lock (sync) return idle && !stopped; } }

    private static string Linux(string path) => "/mnt/" + char.ToLowerInvariant(path[0]) + path[2..].Replace('\\','/');
    private static string BashQuote(string text) => "'" + text.Replace("'", "'\\''") + "'";

    private string Command()
    {
        var report = Path.Combine(workspace, "prompt");
        if (engine is Git or Wsl)
        {
            var rc = Path.Combine(workspace, "init");
            var file = BashQuote(engine == Git ? report.Replace('\\','/') : Linux(report));
            var pwd = engine == Git ? "$(pwd -W)" : "$PWD";
            File.WriteAllText(rc, $$"""
                {{(engine == Git ? "export PATH=/mingw64/bin:/usr/bin:$PATH" : "")}}
                export LANG=C.UTF-8 TERM=xterm-256color
                __atlas_prompt() {
                    printf '%s' "{{pwd}}" > {{file}}.tmp
                    command mv -f {{file}}.tmp {{file}}$((++__atlas_seq))
                }
                PROMPT_COMMAND=__atlas_prompt
                PS1='\w \$ '
                """.Replace("\r","") + "\n");
            return engine == Git ? $"--rcfile \"{rc.Replace('\\','/')}\" -i" :
                $"--distribution {Distro} --exec /bin/bash --rcfile \"{Linux(rc)}\" -i";
        }

        var script = $$"""
            function global:prompt {
                $p = if ($pwd.Provider.Name -eq 'FileSystem') { $pwd.ProviderPath } else { '' }
                $file = {{QuotePath(report)}}
                [IO.File]::WriteAllText($file+'.tmp',$p)
                $global:__atlas_seq++
                [IO.File]::Move($file+'.tmp',$file+$global:__atlas_seq)
                "PS $pwd> "
            }
            """;
        return "-NoLogo -NoProfile -NoExit -EncodedCommand " + Convert.ToBase64String(Encoding.Unicode.GetBytes(script));
    }

    internal void Start(int columns, int rows)
    {
        lock (sync)
        {
            if (started || stopped) return;
            started = true;
            try
            {
                if (!Environment.Is64BitProcess) throw new PlatformNotSupportedException("需要 64 位系统。");
                if (!Supported(directory)) throw new ArgumentException("不支持此启动目录。");
                workspace = Directory.CreateTempSubdirectory("Atlas-").FullName;
                pty.Open(Engines[engine], Command(), directory, columns, rows);
                Task.Run(Read);
                Task.Run(PumpInput);
                Task.Run(Watch);
                Task.Run(() => Finish(pty.Wait()));
            }
            catch (Exception e)
            {
                Output?.Invoke(e.Message + "\r\n");
                Finish(-1);
            }
        }
    }

    private void Read()
    {
        try
        {
            using var reader = new StreamReader(pty.Output, Encoding.UTF8, false, 4096, true);
            var buffer = new char[4096];
            // Only the initial ConPTY greeting opts in. It can span several reads.
            const string greeting = "\u001b[?9001h";
            int matched = 0;
            while (reader.Read(buffer, 0, buffer.Length) is int n && n > 0)
            {
                if (engine == Git && matched >= 0 && !win32Input)
                {
                    int take = Math.Min(n, greeting.Length - matched);
                    matched = buffer.AsSpan(0, take).SequenceEqual(greeting.AsSpan(matched, take))
                        ? matched + take : -1;
                    win32Input = matched == greeting.Length;
                }
                Output?.Invoke(new string(buffer, 0, n));
            }
        }
        catch (IOException) { }
        catch (ObjectDisposedException) { }
    }

    private async Task Watch()
    {
        var prefix = Path.Combine(workspace, "prompt");

        string? previous = null;
        while (true)
        {
            await Task.Delay(50);
            var file = prefix + sequence;
            string? path;
            lock (sync)
            {
                if (stopped) return;
                if (!File.Exists(file)) continue;
                try
                {
                    path = File.ReadAllText(file);
                    File.Delete(file);
                }
                catch (IOException) { continue; }
                // DirectoryLink consumes startup and navigation acknowledgements separately
                // from user cd reports. Keep these prompts even when more input is queued.
                bool acknowledgement = sequence == 1 || navigating;
                sequence++;
                if (--pending > 0)
                {
                    if (!acknowledgement) continue;
                }
                else
                {
                    pending = 0;
                    interrupting = false;
                    atPrompt = true;
                    idle = !editing;
                }
                var mapped = Map(path);
                path = mapped == null ? "" : mapped != previous || navigating ? mapped : null;
                navigating = false;
                previous = mapped;
            }
            if (path != null) DirectoryChanged?.Invoke(path);
        }
    }

    // Each submitted line may produce a prompt. Never navigate on an intermediate one.
    private int pending = 1, sequence = 1;
    private bool interrupting;
    private bool editing, navigating, atPrompt;
    private static readonly string WslRoot = @"\\wsl.localhost\" + Distro;
    private bool Supported(string path) => !path.Any(char.IsControl) && (ShellPath.IsLocal(path) ||
        engine == Wsl && path.StartsWith(WslRoot + "\\", StringComparison.OrdinalIgnoreCase));

    private string? Map(string path)
    {
        if (engine == Wsl)
        {
            if (!path.StartsWith('/') || path.Contains('\\')) return null;
            if (path.StartsWith("/mnt/") && path.Length >= 6 && char.IsAsciiLetter(path[5]) &&
                (path.Length == 6 || path[6] == '/'))
                path = char.ToUpperInvariant(path[5]) + ":/" + path[6..].TrimStart('/');
            else path = WslRoot + path;
        }
        path = path.Replace('/', '\\');
        return Supported(path) && Directory.Exists(path) ? Path.TrimEndingDirectorySeparator(path) : null;
    }

    internal string QuotePath(string path)
    {
        if (!Supported(path)) throw new ArgumentException("需要本机目录或文件。");
        return engine switch
        {
            Git => BashQuote(path.Replace('\\','/')),
            Wsl => BashQuote(ShellPath.IsLocal(path) ? Linux(path) : path[WslRoot.Length..].Replace('\\','/')),
            _ => "'" + System.Text.RegularExpressions.Regex.Replace(path, "['‘’‚‛]", "$0$0") + "'"
        };
    }

    internal bool TryInsertPaths(string[] paths)
    {
        lock (sync)
        {
            if (stopped || !atPrompt || paths.Length == 0 || !paths.All(Supported)) return false;
            Write(string.Join(" ", paths.Select(QuotePath)));
            return true;
        }
    }

    internal bool TryNavigate(string target)
    {
        lock (sync)
        {
            if (!IsIdle || !Supported(target)) return false;
            navigating = true;
            var command = engine is Git or Wsl ? "builtin cd -- " : "Set-Location -LiteralPath ";
            Write(command + QuotePath(target) + "\r");
            return true;
        }
    }

    internal void Resize(int columns, int rows)
    {
        lock (sync)
        {
            if (stopped || !started) return;
            if (engine == Git) inputQueue.Writer.TryWrite(new Input(null, columns, rows));
            else pty.Resize(columns, rows);
        }
    }

    internal void Write(string input)
    {
        lock (sync)
        {
            if (stopped || !started) return;
            if (input.Length == 0) return;
            // xterm sends focus notifications when ConPTY enables mode 1004.
            // They belong to the terminal protocol and never edit the command line.
            if (input is "\u001b[I" or "\u001b[O")
            {
                inputQueue.Writer.TryWrite(new Input(input));
                return;
            }
            int submit = input.LastIndexOfAny(['\r', '\n', '\x03']);
            foreach (char key in input)
            {
                if (key is not ('\r' or '\n' or '\x03')) continue;
                // A foreground interrupt normally shares the running command's prompt.
                // Already published prompts and queued commands cannot acknowledge it.
                // If more input is submitted before recovery, count both possible prompts.
                if (interrupting) pending++;
                interrupting = key == '\x03' && pending == 1 && !editing &&
                    !File.Exists(Path.Combine(workspace, "prompt" + sequence));
                if (!interrupting) pending++;
            }
            if (submit >= 0) atPrompt = false;
            editing = submit != input.Length - 1;
            idle = false;
            inputQueue.Writer.TryWrite(new Input(input));
        }
    }

    private async Task PumpInput()
    {
        try
        {
            await foreach (var input in inputQueue.Reader.ReadAllAsync())
            {
                if (input.Text is { } text)
                {
                    pty.Input.Write(Encoding.UTF8.GetBytes(text));
                    continue;
                }
                // Git Bash can swallow the next input record after a resize. Keep the
                // resize and a character-free key release ahead of any typed text.
                lock (sync)
                {
                    if (stopped) return;
                    if (!pty.Resize(input.Columns, input.Rows) || !win32Input) continue;
                }
                pty.Input.Write("\u001b[0;0;0;0;0;1_"u8);
            }
        }
        catch (IOException) { Dispose(); }
        catch (ObjectDisposedException) { }
    }

    private void Finish(int code)
    {
        lock (sync) stopped = true;
        inputQueue.Writer.TryComplete();
        pty.Dispose();
        try { if (workspace != "") Directory.Delete(workspace, true); }
        catch (IOException) { }
        catch (UnauthorizedAccessException) { }
        Exited?.Invoke(code);
    }

    public void Dispose()
    {
        lock (sync)
        {
            if (stopped) return;
            stopped = true;
            pty.Stop();
        }
    }
}
