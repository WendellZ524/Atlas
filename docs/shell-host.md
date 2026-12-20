# Atlas.ShellHost

[Atlas.ShellHost](../src/Atlas.ShellHost/Atlas.ShellHost.csproj) 是独立的 Windows .NET 10 控制台工具。v1.6.0 唯一发布的桌面是 [Rust / GPUI](../README.md)，其 [内置终端](terminal.md) 直接使用 ConPTY。便携包不含 ShellHost，旧 WPF 仅保留为历史回归测试库。

宿主为每条命令启动单独的进程，以当前用户权限执行。仅接入可信客户端，命令可修改本机文件。这里没有沙箱，也不共享桌面终端状态。不要把返回文本或路径当作可信指令。

## 命令行

安装 .NET 10 SDK 后，在仓库根目录的 PowerShell 运行下例。第一条需要 Git for Windows，第二条需要 PATH 中可用的 PowerShell 7。

```powershell
dotnet run -c Release --project src/Atlas.ShellHost -- run --cwd "$PWD" --command 'cd docs && pwd'
dotnet run -c Release --project src/Atlas.ShellHost -- run --cwd "$PWD" --engine pwsh --command pwd --compat true
```

cwd 必须是已存在的 Windows 盘符绝对目录。command 使用所选引擎的语法，受 Windows 命令行长度限制。标准输入关闭。引擎缺失或执行失败直接返回，不重试、不换引擎。

| engine | 启动方式 |
| --- | --- |
| bash（默认） | Program Files 下 Git/bin/bash.exe，跳过配置文件 |
| powershell | 系统 Windows PowerShell 5.1，跳过配置文件 |
| pwsh | PATH 内首个 pwsh.exe，需安装 PowerShell 7，跳过配置文件 |
| wsl | 默认 WSL 发行版的 /bin/bash，使用 wsl.exe --cd |
| sill | 用户自行安装，给宿主进程设置 ATLAS_SILL_BASH 指向完整 bash.exe 路径，包内不附带 |

默认 compat 为 false，原样使用所选引擎语法。显式开启后仅接受两个 PowerShell 引擎中的精确命令 pwd 和 ls，分别输出当前路径及子项名称。其他输入一律拒绝，包括参数、组合命令和重定向。

输出一行 UTF-8 JSON。engine 和 executable 标识启动引擎和程序，stdout 和 stderr 分别按 UTF-8 解码，exitCode 是进程退出码，CLI 同步返回该值。启动或参数失败返回 error，CLI 返回 1。PowerShell 的最后一条命令失败时返回 1，终止性异常的消息写入 stderr。要保留原生程序的具体退出码，请在其后显式执行 `exit $LASTEXITCODE`。finalCwd 是退出时上报的目录，WSL 返回 Linux 路径，其他返回 Windows 路径。覆盖退出钩子、重定向错误流、非文件系统位置或异常退出可能导致目录缺失或不准确。没有报告时返回 null。

每个流各保留前 maxBytes 字节（默认 1048576，范围 1 到 4194304），超出时 truncated 为 true，截断处可能有替换字符。timeoutMs 默认 30000，范围 1 到 3600000。超时或取消时 timedOut 或 cancelled 为 true，exitCode 为 null，CLI 返回 1。支持 Ctrl+C。宿主在退出或中止调用时结束 Windows 作业中的进程，不保证终止已脱离作业或 WSL 内的后台任务，无法撤销已生效的改动。

## MCP stdio

在仓库根目录执行 `dotnet build -c Release src/Atlas.ShellHost`。客户端的 `command` 填写本地构建产物 `src/Atlas.ShellHost/bin/Release/net10.0-windows/Atlas.ShellHost.exe` 的绝对路径，`args` 填写 `["mcp"]`。每行一条 UTF-8 JSON-RPC 2.0 消息。初始化并调用 tools/list 后，使用 run 工具，参数同 CLI 去掉双连字符，整数和布尔值用 JSON 原生类型。

```json
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"run","arguments":{"cwd":"C:\\","command":"pwd","timeoutMs":5000}}}
```

结果同时提供 structuredContent 和文本 content。非零退出、超时、取消和工具错误标记 isError。每个连接同时执行一个命令，忙时拒绝新调用。用 notifications/cancelled 的 requestId 指定正在执行的请求，关闭输入也会取消。

## 验收

运行 `dotnet run --project checks/ShellHost -c Release`，需要 Git Bash 和两个 PowerShell。设置进程环境变量 ATLAS_TEST_WSL=1 和 ATLAS_SILL_BASH 可分别启用 WSL 和 Sill 实测。检查中文和方括号目录、输出与退出码、超限及超时、MCP 工具发现与取消后文件释放、兼容模式拒绝写入。
