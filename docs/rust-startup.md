# Windows 桌面启动实测

2026-12-02，在同一台 Windows x64 主机上，用普通用户权限实际启动 WPF 发行包和 Rust 候选包里的 GUI。对于 C 盘这个 16 文件目录，从启动进程到能读到第一行文件名，中位数为 C# 826.47 ms、Rust 147.16 ms。六对观测中，Rust 每次都更早达到这个终点。[逐次数据及两个压缩包、可执行文件的 SHA-256](rust-startup-raw.json)

| 启动观测（六次中位数） | Atlas 1.3.1 C# / WPF | Atlas Rust / Win32 |
|---|---:|---:|
| 从启动到主窗口可见 | 555.41 ms | 107.26 ms |
| 从启动到能读到可见文件行 | 826.47 ms | 147.16 ms |
| 文件行就绪时已达到的进程峰值工作集 | 237.21 MiB | 15.16 MiB |
| 文件行就绪用时范围 | 803.73–1,103.71 ms | 143.11–154.36 ms |

观察器向两个程序传入同一个目录。每个程序先预热一次，然后交替按 C# → Rust 和 Rust → C# 的顺序测六对，每次都启动新进程。操作系统版本为 10.0.26200，保留 Windows 缓存。计时从调用 Process.Start 前开始。观察器发现属于该进程的可见主窗口后，通过 Windows UI Automation 查找文件名完全匹配、位于屏幕内且有显示区域的元素。标记文件名只存在于目录列表中，启动参数只含目录路径。两个时间均包含外部观察开销，尤其是 UI Automation 查询 WPF 和 Win32 控件所需的时间。进程峰值工作集取自行就绪时的 Windows 计数器，包含 UI 自动化提供程序的开销。此组数据衡量预热后打开小目录的启动体验。[探针源码](../checks/RustStartup/Program.cs)

在仓库根目录用 PowerShell 7 复测。准备 [.NET 10 SDK 和 Rust 构建工具](rust-edition.md)，在交互式 Windows 会话下使用 C 盘的临时目录。观察器会核对官方 WPF 1.3.1 压缩包的 SHA-256，并记录本次构建的 Rust 包指纹。复测结果对应本次产物。

```powershell
.\build-rust.ps1
$baseline = 'dist/Atlas-win-x64-v1.3.1.zip'
Invoke-WebRequest -Uri 'https://github.com/WendellZ524/Atlas/releases/download/v1.3.1/Atlas-win-x64.zip' -OutFile $baseline
dotnet run -c Release --project checks/RustStartup -- $baseline dist/Atlas-rust-win-x64.zip 6 dist/startup-recheck.json
```
