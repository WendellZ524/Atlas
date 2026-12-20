# 验证记录

## 当前主线的统一检查

从 Windows x64 的 Git 检出根目录运行。使用 PowerShell 7、.NET 10 SDK、Node.js 22 以上、Rust MSVC 工具链，以及 Visual C++ 构建工具和 Windows SDK。

- `./verify.ps1` 检查本地 Markdown 路径、性能报告、GPUI 桌面单测、WPF 历史测试库、浏览、传输、扫描、MFT 夹具和 Rust 两种构建的测试。
- `./verify.ps1 -Package` 构建唯一 GPUI ZIP，核对文件清单、版本、EXE 和 ZIP 哈希。Windows CI 使用这条命令。打包会更新本地 dist 目录下的同名 ZIP。
- `./verify.ps1 -Full` 还会读取本机磁盘清单。真实桌面联测、管理员整卷扫描和性能计时按下方说明单独运行。
- 本地发布前运行 `./verify.ps1 -ReleaseCandidate`。它将 GPUI ZIP 解压到新临时目录，运行 [真实窗口测试](../checks/Verification.ps1)，包括双栏与缩放、文件操作、预览、磁盘、分析、传输、图标、缩略图和终端。它读取本机存储清单，跳过历史 WebView2 控件测试。打包失败、ZIP 变化、桌面检查失败或跳过均导致非零退出。临时目录随后清理。此命令不会发布或运行实盘基准。

每次候选验收覆盖 `artifacts/release-candidate.json`。核对最终 status、commit、dirty（包含未跟踪文件）、UTC 起止时间、工具和 Shell 版本、ZIP 与解压 EXE 的 SHA-256，以及 checks 中各项状态、原因和 durationMs。Shell 版本表示本机探测结果，实际覆盖以检查输出为准。只有 PASS 表示验收通过，工作区有改动时提交号不能完整代表构建输入。保留历史时请将报告随对应 ZIP 归档。

### 开发时按需验证

在 PowerShell 7 里运行 `./verify.ps1 -Module Browser,Transfer` 可合并多个模块并去重。可选 Shell、Browser、Transfer、Storage、Rust、Docs。Storage 包含本机磁盘清单读取，Shell 的交互式控件检查仍需使用 -Full。每次都会运行验证器自检。

`./verify.ps1 -Changed` 汇总本地暂存、未暂存及未跟踪的非忽略文件，不含已经提交的改动。移动文件同时检查新旧路径。无变更时只运行自检，共享或未识别路径回退到默认检查。映射见 [Selection.ps1](../checks/Selection.ps1)。

按需模式仅将选中的检查写入 `artifacts/verification.json`，不能与彼此或 -Package、-Full、-ReleaseCandidate 组合。发布前仍单独运行 -ReleaseCandidate。

### 终端验证

每次统一检查生成 `artifacts/shell-matrix.json`，发布候选报告同时嵌入 `shellMatrix`。按 engine、scenario 查看状态和原因。每个引擎按顺序共享真实会话，失败后该引擎剩余场景标为 SKIP，其他引擎继续。缺少引擎和 Git Bash 不适用的原生位置测试单独标注。所有引擎均不可用或任一场景失败时整项失败。

本地需安装 Git for Windows 和 PowerShell 7。默认检查运行真实 ConPTY 会话、目录联动与 [ShellHost](shell-host.md) 的命令行、MCP 及取消测试。测试使用独立临时目录。WSL 可用时会启动默认发行版。要额外测试 Agent 的可选引擎，请把 ATLAS_TEST_WSL 设为 1，并把 ATLAS_SILL_BASH 指向本机已验证的 Sill bash.exe。缺少可选引擎时记录跳过项。

`-Package` 检查 GPUI 终端和依赖许可文件。`-Full` 还需有可交互 Windows 桌面和 WebView2 Runtime，运行[显示控件测试](../checks/Terminal/README.md)以及真实 WPF 文件标签联动。1.6 的解包验收使用上方 ReleaseCandidate 命令。

检查结果写入 `artifacts/verification.json`。任一必跑项失败会让命令以非零状态退出。SKIP 表示该项未执行，原因见 reason。历史测量的复算见[配对回归](../checks/CopyPerf/README.md#配对回归)。

## 历史版本记录

以下 WPF 包、Desktop 命令及实测只用于回看相应版本。

## 1.3 NTFS 主文件表

普通权限窗口在 C、D 两块本地 NTFS 卷上通过 Windows 管理员辅助进程完成 MFT 扫描，并显示文件数、逻辑大小和前 100 个大文件。单独验证文件记录解码、分片和扩展记录、硬链接构树、双进程流式传输、用户取消、父进程退出，以及拒绝授权后明确退回普通扫描。[实盘耗时及复现命令](ntfs-mft.md)

## 1.2 空间扫描

Windows x64 自包含程序与 ZIP 中的程序均为 1.2.0.0，SHA-256 一致。通过桌面自动化从文件浏览页实际发起扫描、切换最大文件排行并定位回所在目录。打包后的程序同时通过原有复制、磁盘信息及标签页联测。

Release 扫描检查覆盖无权限目录、循环联接、硬链接、长中文文件名、批内取消、深层字节汇总、同尺寸文件排名及并发首次打开子目录。寻道策略覆盖设备报告有惩罚、无惩罚和未知三种情况。真实 NVMe、SATA SSD、整卷测量及测试边界见[扫描性能实测](scan-performance.md)。

## 1.1 发布验证

已在本机使用普通账户运行自包含 x64 发布包。桌面回归通过真实控件选择 Windows Robocopy，分别提交“跳过已有文件”和“差异更新 + /Z”，独立读回文件、核对 SHA-256，验证空目录及仅在目标中的文件得到保留。已把“磁盘信息”页显示的介质、总线与型号逐行和发布程序的 JSON 输出核对，再从界面重新检测。

| 检查 | 通过的项目 |
|---|---|
| 系统复制 | 实际退出码、有限重试、重叠和链接路径保护、取消并等待原生进程结束。60 个同目录选中文件合成一批，300 个分两批，未选文件留在来源 |
| 可续传 | 在 128 MiB 文件已产生部分目标时取消，重新提交相同的差异更新与 `/Z` 选项，最终 SHA-256 与源相同。该检查验证恢复结果，未计量重用的字节数 |
| 队列 | Robocopy 与 Atlas 校验任务可混合排队。各自保留引擎、冲突策略与选项，失败和取消能在窗口中查看 |
| 磁盘清单 | C 为 NVMe SSD、D 为 SATA SSD。I 通过 USB 桥的 ATA 设备标识得到 Intel SSD 型号。Q 为由 NVMe SSD 支撑的 Storage Spaces 卷。未知型号、保留转速值、混合存储池有独立显示检查 |
| 介质基准 | NVMe 使用相同版本和协议的既有读数，新增 SATA SSD 的 24 次正式测量和 6 次热身均通过逐文件内容比对。当前已挂载的真实数据卷均由 SSD 支撑，机械盘等待实物 |

便携 ZIP 内的 Atlas.exe 与通过联测的文件 SHA-256 一致，包中未另附 Robocopy 可执行程序。[原始测量与复现](media-benchmarks.md)

环境为 Windows 11 专业版 x64，系统构建 26200，.NET SDK 10.0.201。本机 C 盘使用 ZHITAI TiPlus7100s 2 TB NVMe，NTFS。性能数值只对应各自记录的介质、样本及缓存条件。

## 功能覆盖

| 入口 | 观察项目 |
|---|---|
| Windows 桌面程序 | 启动时打开传入的中文目录，在 UI 中筛选、切换标签、发起扫描、打开大文件排行榜、定位到所属目录、提交带校验的复制任务。由独立进程核对目标文件哈希，返回目录并通过命名窗口创建文件夹 |
| 浏览控件与 Shell | 自然排序、筛选、历史、失败导航与快速切换、隐藏文件定位、真实创建和重命名、跨目录移动，同名冲突时保留源和目标。系统回收站回归仅回收带唯一名称的测试文件，按原目录与名称恢复并核对内容 |
| 复制任务 | Unicode 名称、空目录、同名跳过与覆盖、部分失败、目录复制入自身的拦截、NTFS 硬链接、目录联接、附加数据流、已开始写入后的取消及暂存清理 |
| 空间分析 | 已知字节总数与文件数、硬链接计数、循环目录联接、真实访问拒绝后继续读取、图形面积、下钻/返回、前 100 名、定位与取消 |

剪贴板的 CF_HDROP 与 Preferred DropEffect 路径已审阅。本次保留了用户的系统剪贴板内容，未执行跨应用剪切粘贴往返。验证集中在本地 NTFS，网络共享、断电恢复及整卷性能均需单独测量。

## 本次交付结果

四组 Release 检查均通过。桌面联测启动的是自带运行时的发布版 `Atlas.exe`，文件创建、标签状态、空间分析定位和带校验复制均从可见控件触发。另已读取便携 ZIP 中的可执行文件，核对它与通过联测的文件 SHA-256 一致。

在同一台 NVMe 的 132 MiB、513 文件混合样本上，Atlas 小文件四并发的三次中位耗时为 431 ms，同版串行为 651 ms，Robocopy 八线程为 211 ms。按这组结果将四并发作为本地固定磁盘上成批小文件的默认值。取消及重名顺序的并发回归均通过。

## 在本机复现

从 Atlas 目录运行。桌面联测需要可用的交互式 Windows 会话；测试会自行创建独立样本目录。

```powershell
dotnet run -c Release --project checks/Browser/BrowserChecks.csproj -- --recycle
dotnet run -c Release --project checks/Scan/ScanChecks.csproj
dotnet run -c Release --project checks/Transfer/TransferChecks.csproj -- --benchmark
dotnet run -c Release --project checks/Robocopy/RobocopyChecks.csproj -- --resume
dotnet run -c Release --project checks/RoboUI/RoboUIChecks.csproj
dotnet run -c Release --project checks/Storage/StorageChecks.csproj
./build.ps1
dotnet run -c Release --project checks/Desktop/DesktopChecks.csproj -- dist/Atlas-win-x64/Atlas.exe
```

空间分析的热缓存小样本含 1,538 个文件、48 个普通子目录和一个跳过的目录联接。一次运行中 Atlas 枚举、排序及选取前 100 项用时 3.2 ms；独立 .NET 枚举与逻辑大小求和用时 29.0 ms。复制比较使用另一组 132 MiB 混合样本。具体计时边界和测量值见[扫描记录](research-scan.md)及[传输记录](research-transfer.md)。
