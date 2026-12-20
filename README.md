# Atlas 文件工作台

Atlas 是独立运行的中文 Windows 文件管理器。可以在多个标签间整理文件，在后台复制目录，或从空间分布图定位到需要处理的文件。

## Atlas 1.5.0 · Windows x64

| 下载 | 适用场景 | 解压后启动 |
|---|---|---|
| [Atlas 正式版](https://github.com/WendellZ524/Atlas/releases/download/v1.5.0/Atlas-win-x64.zip) | 双栏和多标签、批量复制、Robocopy、空间分析与多种 Shell。自带 .NET 运行时，内置终端需要 WebView2 Runtime。 | `Atlas.exe` |
| [GPUI 实验版](https://github.com/WendellZ524/Atlas/releases/download/v1.5.0/Atlas-gpui-lab-win-x64.zip) | Rust 原生界面、程序图标、磁盘用量、空间分布图和最大文件定位。需要 Microsoft Visual C++ x64 运行库。终端使用本机 Git for Windows，无需 WebView2。 | `atlas-gpui.exe` 只读浏览，`Atlas-Terminal.cmd` 启用 Git Bash 和单文件复制 |

两个便携包可分别解压到新目录，都不会自动接管 Win + E。可以用 PowerShell 的 `Get-FileHash` 核对 [SHA-256 校验值](https://github.com/WendellZ524/Atlas/releases/download/v1.5.0/SHA256SUMS.txt)。[发行说明](https://github.com/WendellZ524/Atlas/releases/tag/v1.5.0) · [发布前验证](docs/verification.md)

### 正式版的新功能

- 在列表或空格预览里按 Ctrl 并滚动鼠标，或按 Ctrl 加号、减号缩放。Ctrl + 0 还原。文件浏览按详情 → 列表 → 小图标 → 大图标 → 超大图标切换。列表由上向下排列，图标视图横向铺开。右下角显示当前模式，点模式名回到详情。每个标签独立。图片预览默认适应窗口，放大后可滚动查看；文本预览调整字号。
- 文件夹在各档缩放下复用矢量图标。本地文件按需读取 Windows 缩略图，缺少提供程序时显示文件图标。大图标下，常见文本和代码文件会显示开头最多 384 个字符。网络路径、脱机文件和重解析点等不主动加载缩略图。
- 点“双栏”或按 F6 打开并排文件夹，Shift + F6 切换左右栏。拖动分隔线可调宽度。收起时保留当前栏，另一栏的标签和终端仍在运行。双栏时点“复制到…”会尝试填入另一栏目录，确认后才开始。窄栏的复制、分析入口在“更多”里。
- 在文件列表按 Ctrl+C 复制选中的文件。在终端按 Ctrl+C 中断命令或取消当前输入，选中文字时也一样。要复制终端文字，选中后点右键或按 Ctrl+Shift+C。
- 在文件列表选中一项后按空格快速预览，Esc 关闭。常用文本最多显示 32,768 个字符。PNG 和 JPEG 限 12 MiB、1,600 万像素。其他项目显示基本信息。
- Ctrl + L 或 Alt + D 编辑地址，Ctrl + F 筛选当前目录，筛选框内按 Esc 清除。鼠标侧键可后退、前进，地址栏左侧的文件夹图标可跳转到任意上级目录。
- 修复 Git Bash 调整终端尺寸后偶尔丢失命令首字符的问题。
- 右上角切换浅色和深色，偏好保存在当前用户的 `%LOCALAPPDATA%\Atlas\theme.txt`。后台复制时点顶部进度可查看详情。终端工具栏可最大化或还原当前会话。

### GPUI 实验版的空间分析

在左侧“此电脑”查看卷标、已用比例和剩余空间。点盘符旁的图表按钮分析整盘，点文件区的“分析空间”扫描当前目录。支持的本地 NTFS 卷根优先读取 MFT，需要时单独请求管理员授权。点击矩形进入目录，在“最大文件”中双击文件即可回到文件列表定位。

[GPUI 实验版](labs/atlas-gpui/README.md)启用终端后可以粘贴 Atlas 窗口内复制的单个本地普通文件。同名跳过。退出窗口将结束 Shell 及其子进程，请先保存工作。[终端操作与限制](docs/gpui-terminal.md)

## 历史版本

### 1.4.0

[下载 Atlas 1.4.0 · Windows x64 ZIP](https://github.com/WendellZ524/Atlas/releases/download/v1.4.0/Atlas-win-x64.zip)。此版本尚未包含上方 1.5.0 的界面改动。

### 1.3.1

下载便携包，解压后双击 `Atlas.exe`。包内自带 .NET 桌面运行时，适用于 Windows x64。常用时可将程序固定到任务栏。[下载 Atlas 1.3.1 · Windows x64 ZIP](https://github.com/WendellZ524/Atlas/releases/download/v1.3.1/Atlas-win-x64.zip)

在终端执行 `Atlas.exe "D:\项目"` 会直接打开目录，传入文件路径会在所属目录中选中它。

## 常用操作

| 目的 | 在 Atlas 中操作 |
|---|---|
| 在两个目录间整理 | 进入来源目录，按 `Ctrl+T` 新开一个标签，输入目标路径。每个标签单独保留历史、筛选和选区 |
| 创建或移动文件夹 | 工具栏可新建文件夹；在列表中用 `F2` 重命名，`Ctrl+X` 后到目标目录 `Ctrl+V` 移动，`Delete` 弹出回收确认 |
| 复制并核对内容 | 选中文件按 `Ctrl+C`，到目标目录按 `Ctrl+V`，传输页会填入来源和目标。也可以点“复制到…”。选好同名策略，按需勾选“校验 SHA-256”，点“加入复制队列”开始复制 |
| 使用 Windows Robocopy | 在传输队列把“传输引擎”选为“Windows Robocopy”。默认跳过同名文件。选择差异更新后可勾选“可续传 /Z”，再点“加入复制队列” |
| 复制期间继续浏览 | 用侧栏或 `Ctrl+1/2/3/4` 切换页面。在传输页查看进度、取消所选任务或读取跳过与错误明细 |
| 确认一个盘符是什么硬盘 | 点“磁盘信息”或按 `Ctrl+4`。列表显示盘符、介质、总线、型号、文件系统与容量。选中一行可查看物理磁盘号、分区与存储空间成员。设备变动后点“重新检测” |
| 查看磁盘空间 | 在浏览页点“分析空间”，或在分析页选择驱动器。点图中目录下钻，切到“最大文件 · 前 100”查看整个扫描范围的大文件。选中一项，点“在文件浏览中定位” |

![Atlas 对测试目录进行空间分析](docs/images/space.png)

图为 WPF 版的空间分析页，影像工作室测试目录含 20 个文件，共 249.5 MiB。

## 文件和大小的口径

**Atlas 安全复制**为默认引擎，按文件提交。默认跳过同名文件。覆盖模式先写目标目录中的临时文件，按需校验后替换。取消保留已提交的文件和已创建的目录，清理正在传输的暂存文件。程序或电脑异常断电时，暂存文件可能留在目标目录。SHA-256 涵盖主数据流。

**Windows Robocopy** 以普通用户权限调用系统目录中的程序。目录与同目录的多选文件使用 `/MT:8`，目录包含空目录。复制失败最多重试两次，每次等待一秒。差异更新按大小或修改时间判断，直接写目标。取消时可能留下部分文件，包括被更新的同名文件。若任务从开始就启用 `/Z`，可用相同来源、目标和选项重新入队恢复。任务明细显示原生退出码。两种引擎的队列记录都保存在当次会话。[系统调用与验证](docs/windows-integration.md)

空间分析默认对本地 NTFS 整盘直接读取主文件表（MFT）。普通权限窗口按次向 Windows 申请管理员授权。选择“普通目录扫描”可用当前账户枚举整盘，扫描文件夹、共享和 exFAT 时也会采用目录枚举。两种方式都按逻辑大小汇总，硬链接按路径计数，并提供全树前 100 个大文件。[MFT 使用与统计口径](docs/ntfs-mft.md) · [普通目录扫描与 WizTree 的实测](docs/directory-scan-1.3.1.md)

## 正式版内置终端

在文件浏览右上角点“终端”或按 Ctrl + 反引号。终端输入 `cd` 后文件列表会跟随，双击文件夹时空闲终端也会切换目录。支持每个文件标签多会话、路径拖入及联动开关。启动或反向同步时紧接着输入的 `cd` 也会更新文件列表。已发布的 1.3.1 下载包不包含此功能。

[终端使用说明](docs/terminal.md) · [Agent 命令行与 MCP](docs/shell-host.md)

## 同一主线上的 Rust 候选与交互原型

正式下载使用上面的 WPF 版。GPUI 实验版单独打包。`main` 同时收录独立构建的 Rust / Win32 桌面程序和使用模拟文件的界面原型。

| 入口 | 如何使用 |
|---|---|
| [Rust 桌面候选](docs/rust-edition.md) | 在 Windows x64 上用 PowerShell 7 运行 `.\build-rust.ps1`，解压 `dist/Atlas-rust-win-x64.zip`，打开 `atlas-rust.exe`。`Ctrl+V` 直接在当前文件夹开始安全复制，跳过同名文件。点顶部“复制进度”或按 `Ctrl+2` 查看结果。覆盖、校验和 Robocopy 在“高级复制…”中设置，点“开始复制”提交。 |
| [同目录安全复制实验](docs/desktop-safe-copy-acceptance.md) | 使用 `.\build-rust.ps1 -SiblingCopyLab` 单独构建，再在“高级复制…”中选择实验引擎。启用 SHA-256 时，实际走实验路径的文件逐流校验，原生和回退路径只校验主数据流。 |
| [交互原型](docs/desktop-flow-prototype.html) | 下载源码后在浏览器打开 HTML，用模拟文件比较侧栏、顶栏和只读对照栏。具体交互与待验证的设计见[交互方案](docs/desktop-interaction-plan.md)。 |

## 需求、选型与实现

- [主线、正式版与 Rust 候选的评审决定](docs/main-review-2026-12-09.md) · [语言选型与两版实测](docs/rust-comparison.md) · [Rust 重写评估](docs/rust-rewrite-assessment.md)
- [需求与验收](docs/spec.md) · [领域词汇](GLOSSARY.md) · [分解后的工单](docs/issues) · [架构决策](docs/adr/0001-windows-app.md)
- [取回的六个候选项目](research/README.md) · [浏览模块比较](docs/research-browser.md) · [复制模块比较与基准](docs/research-transfer.md) · [空间分析模块比较与基准](docs/research-scan.md)
- [实现与模块接口](docs/architecture.md) · [验证结果与复现](docs/verification.md)
- [NVMe、SATA SSD 与机械硬盘测试矩阵](docs/media-benchmarks.md) · [磁盘识别与 Robocopy 接入](docs/windows-integration.md)

浏览、传输和分析各自维护状态，通过“选中的路径”“目标目录已更新”“在浏览页定位”等事件连接。扫描使用已引入项目的上游源码，构建时只需产品目录。

1.3.1 在 Windows 11 x64 上验证了浏览、复制与空间分析。普通权限整卷扫描和 Robocopy 与 FastCopy 的对照测试覆盖 NVMe SSD 和 SATA SSD，机械硬盘的性能待实盘验证。[普通扫描逐轮结果](docs/directory-scan-1.3.1.md) · [复制实测范围](docs/media-benchmarks.md)

## 从源码构建 WPF 版

Windows x64，.NET 10 SDK，PowerShell。在 Atlas 目录运行以下命令。

```powershell
dotnet run -c Release --project src/Atlas/Atlas.csproj
```

运行 `./build.ps1` 生成便携包和可执行文件。首次打包从 NuGet 获取 Windows x64 运行时包；详细验证命令见验证记录。

## 许可证

Atlas 原创代码使用 MIT 许可证。扫描与树图模块包含改编的 DriveVisualizer 代码，其版权与许可声明随包保留。WPF 包的 `licenses/` 收录 .NET 运行时许可及第三方声明，Rust 桌面包的同名目录收录 Cargo 依赖的许可文件。GPUI 实验包在 `licenses/` 中附有依赖许可汇总和 Rust 标准库声明。[MIT 许可证](LICENSE) · [第三方代码声明](THIRD-PARTY-NOTICES.txt)
