# Windows 桌面启动实测

2026-12-02，在同一台 Windows x64 主机上，用普通用户权限实际启动两个发行包里的 GUI。对于 C 盘这个 16 文件目录，从启动进程到能读到第一行文件名，中位数为 C# 826.47 ms、Rust 147.16 ms。六对观测中，Rust 每次都更早达到这个终点。[逐次数据及两个发行包、可执行文件的 SHA-256](rust-startup-raw.json)

| 启动观测（六次中位数） | Atlas 1.3.1 C# / WPF | Atlas Rust / Win32 |
|---|---:|---:|
| 从启动到主窗口可见 | 555.41 ms | 107.26 ms |
| 从启动到能读到可见文件行 | 826.47 ms | 147.16 ms |
| 文件行就绪时已达到的进程峰值工作集 | 237.21 MiB | 15.16 MiB |
| 文件行就绪用时范围 | 803.73–1,103.71 ms | 143.11–154.36 ms |

观察器向两个程序传入同一个目录。每个程序先预热一次，然后交替按 C# → Rust 和 Rust → C# 的顺序测六对，每次都启动新进程。操作系统版本为 10.0.26200，保留 Windows 缓存。计时从调用 Process.Start 前开始。观察器发现属于该进程的可见主窗口后，通过 Windows UI Automation 查找文件名完全匹配、位于屏幕内且有显示区域的元素。标记文件名只存在于目录列表中，启动参数只含目录路径。两个时间均包含外部观察开销，尤其是 UI Automation 查询 WPF 和 Win32 控件所需的时间。进程峰值工作集取自行就绪时的 Windows 计数器，包含 UI 自动化提供程序的开销。此组数据衡量预热后打开小目录的启动体验。[探针源码](../checks/RustStartup/Program.cs)

在仓库根目录运行以下命令可以复测。第一个参数为已发布的 C# 1.3.1 压缩包，观察器会校验发布摘要。第二个参数为本次要测的 Rust 压缩包。观察器仅解出两个可执行文件，并在结束时清理本次创建的临时文件。

```powershell
dotnet run -c Release --project checks/RustStartup -- ../Atlas/artifacts/release-v1.3.1/Atlas-win-x64.zip dist/Atlas-rust-win-x64.zip 6 startup-recheck.json
```
