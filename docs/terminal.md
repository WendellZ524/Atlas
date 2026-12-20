# Atlas 内置终端

Atlas v1.6.0 的唯一桌面版使用 Rust / GPUI，在 Windows x64 上通过 ConPTY 运行本机 Shell。[下载 Atlas-win-x64.zip](https://github.com/WendellZ524/Atlas/releases/download/v1.6.0/Atlas-win-x64.zip)，解压到新目录，打开 `Atlas.exe`。桌面程序需要 Direct3D 11 和 Microsoft Visual C++ x64 运行库，无需安装 .NET 或 WebView2。旧版 [WPF 工程](../src/Atlas/Atlas.csproj)仅作为历史回归测试库保留。

## 从文件夹打开终端

1. 进入本地文件夹，点“终端”或按 Ctrl + 反引号。终端从当前标签正在浏览的目录启动。
2. 试着输入 `cd ..`。Shell 返回提示符后，文件列表会跟随进入父目录，输入焦点留在终端。
3. 在文件列表打开另一个目录时，终端继续留在原处。点“转到终端目录”可让文件列表回到 Shell 所在位置。
4. 点“收起”或再按一次 Ctrl + 反引号，命令会继续运行。“展开”和“还原”可以调整面板高度。

每个文件标签保留一个独立会话。想让两个命令同时运行，可以先点文件列表，再按 `Ctrl+T` 新建文件标签，再打开另一个终端。切换 Shell、结束会话或关闭含活动终端的标签和窗口时，Atlas 会请你确认。确认后将终止相应进程及其作业中的子进程。请先保存编辑内容，已写入文件的改动会保留。

## 复制与中断

| 焦点 | 操作 | 结果 |
|---|---|---|
| 文件列表 | `Ctrl+C`，进入目标目录后按 `Ctrl+V` | 开始后台复制，留在当前目录 |
| 终端 | `Ctrl+C` | 取消当前输入或中断前台命令，选中文字时也一样。前台程序可以自行处理中断 |
| 终端 | 拖选文字后点右键，或按 `Ctrl+Shift+C` | 复制选中的文字。没有选区时保留原剪贴板 |
| 终端 | `Ctrl+V` 或 `Ctrl+Shift+V` | 粘贴文本，每次上限 64 KiB，含终端控制序列 |
| 终端 | `Delete` | 编辑输入，不触发文件删除 |
| 终端 | 鼠标滚轮或 `Shift+PageUp`、`Shift+PageDown` | 查看输出历史 |

## 选择 Shell

终端标题栏只显示检测到的 Shell。新会话按下表顺序选择首个可用项。切换前可以点“取消”，保留原会话和运行中的命令。切换确认后，新 Shell 从文件列表当前目录启动。

| 优先级 | 检测位置 | 目录示例 |
|---|---|---|
| Git Bash | Git for Windows 的系统或当前用户默认安装目录 | `cd /d/Projects` |
| PowerShell 7 | 默认安装目录或 PATH 中的本地绝对路径 | `Set-Location -LiteralPath 'D:\Projects'` |
| Windows PowerShell 5.1 | Windows 系统目录 | `cd D:\Projects` |

Atlas 按所选 Shell 的语法执行命令。启动时跳过个人 Bash 或 PowerShell 配置，手动替换提示符钩子可能中断目录跟随。终端以当前用户权限运行，请检查粘贴的命令。

文件列表只跟随提示符独立报告的本地文件系统目录。进入 `HKCU:\` 等 PowerShell 提供程序时，文件列表保持原位。网络共享、映射网络驱动器和远程会话不支持目录跟随。目录联动只从终端指向文件列表，浏览文件夹不会向 Shell 注入命令。

旧 WPF 版的 WSL 入口、同一标签内多个会话、跨重启记忆 Shell、拖入文件路径和双向目录联动尚未迁入 v1.6.0。旧版 `terminal.txt` 设置不会更改 GPUI 的默认选择。

## 实现与独立工具

[原生终端实现与历次测试](gpui-terminal.md)包含当前的窗口检查和历史内存对照。开发者也可以从源码运行独立的 [Atlas.ShellHost](shell-host.md) 命令行和 stdio MCP 工具。它单独构建，不在桌面 ZIP 中，也不会接管已有终端。
