# Atlas 文件工作台 · Rust 实验分支

本分支包含安全复制的分段计时、目录改名实验及 Rust 调用 C# 复制引擎的可运行原型。实测覆盖 NVMe 和 SATA SSD，并单独比较已启动的两个引擎。[安全复制耗时与混合架构实测](docs/safe-copy-hybrid.md)

这个分支在 Windows x64 上提供 Rust / Win32 桌面程序 `atlas-rust.exe`。可以在标签页中管理文件，运行安全复制或系统 Robocopy，用目录枚举或 NTFS 主文件表分析空间，并查看每个卷的物理设备。C# / WPF 发行版 1.3.1 是本分支的对照基线。[Rust 实现与验证](docs/rust-edition.md) · [首版语言选型依据](docs/research-language.md)

在装有 Rust MSVC 工具链、Visual C++ Build Tools 和 Windows SDK 的 Windows x64 电脑上，从仓库根目录用 PowerShell 7 构建。便携包位于 `dist/Atlas-rust-win-x64.zip`。解压后双击 `atlas-rust.exe`，也可以传入目录或文件路径。运行 Rust 版无需另装 .NET。

```powershell
.\build-rust.ps1
.\rust\target\release\atlas-rust.exe "D:\项目"
```

在 Rust 桌面版中，选中文件按 `Ctrl+C`，打开目标文件夹按 `Ctrl+V` 就会开始安全复制。也可以使用工具栏的“复制”和“粘贴”。粘贴后可以继续浏览，点“复制进度”或按 `Ctrl+2` 查看结果。普通粘贴会跳过同名文件。要覆盖、做 SHA-256 校验或使用 Robocopy，请点“高级复制…”。

比较结果按用户操作给出。首屏实测从进程启动计到指定文件名可读。复制测试逐轮核验目标内容。整卷扫描把清理待机缓存后的首次扫描和立即复扫分别报告。[GUI 启动](docs/rust-startup.md) · [浏览、普通扫描与复制](docs/rust-benchmarks.md) · [管理员 MFT](docs/rust-mft-benchmarks.md)

## C# 1.3.1 发行版

Atlas 是独立运行的中文 Windows 文件管理器。可以在多个标签间整理文件，在后台复制目录，或从空间分布图定位到需要处理的文件。

### 启动 C# 发行版

下载便携包，解压后双击 `Atlas.exe`。包内自带 .NET 桌面运行时，适用于 Windows x64。常用时可将程序固定到任务栏。[下载 Atlas 1.3.1 · Windows x64 ZIP](https://github.com/WendellZ524/Atlas/releases/download/v1.3.1/Atlas-win-x64.zip)

在终端执行 `Atlas.exe "D:\项目"` 会直接打开目录，传入文件路径会在所属目录中选中它。

## 常用操作

| 目的 | 在 Atlas 中操作 |
|---|---|
| 在两个目录间整理 | 进入来源目录，按 `Ctrl+T` 新开一个标签，输入目标路径。每个标签单独保留历史、筛选和选区 |
| 创建或移动文件夹 | 工具栏可新建文件夹；在列表中用 `F2` 重命名，`Ctrl+X` 后到目标目录 `Ctrl+V` 移动，`Delete` 弹出回收确认 |
| 复制并核对内容 | Rust 版点“高级复制…”，C# 1.3.1 点“复制到…”。选择目标、同名策略和“复制后校验 SHA-256”，再开始复制 |
| 使用 Windows Robocopy | 在高级复制选项中选择“Windows Robocopy”。默认跳过同名文件。选择差异更新后可勾选“可续传 /Z”，再加入队列 |
| 试用同目录安全复制 | 用 `./build-rust.ps1 -SiblingCopyLab` 构建实验包，解压 `dist/Atlas-rust-sibling-lab-win-x64.zip`。点“高级复制…”并选择“同目录安全复制（实验）”，完成后在任务详情查看实际路径、原因和文件数。[适用磁盘与实测结果](docs/desktop-safe-copy-acceptance.md) |
| 复制期间继续浏览 | 用侧栏或 `Ctrl+1/2/3/4` 切换页面。在传输页查看进度、取消所选任务或读取跳过与错误明细 |
| 确认一个盘符是什么硬盘 | 点“磁盘信息”或按 `Ctrl+4`。列表显示盘符、介质、总线、型号、文件系统与容量。选中一行可查看物理磁盘号、分区与存储空间成员。设备变动后点“重新检测” |
| 查看磁盘空间 | 在浏览页点“分析空间”，或在分析页选择驱动器。点图中目录下钻，切到“最大文件 · 前 100”查看整个扫描范围的大文件。选中一项，点“在文件浏览中定位” |

![Atlas 对测试目录进行空间分析](docs/images/space.png)

图中为生成的影像工作室测试目录，20 个文件共 249.5 MiB。

## 文件和大小的口径

**Atlas 安全复制**为默认引擎，按文件提交。默认跳过同名文件。覆盖模式先写目标目录中的临时文件，按需校验后替换。取消保留已提交的文件和已创建的目录，清理正在传输的暂存文件。程序或电脑异常断电时，暂存文件可能留在目标目录。SHA-256 涵盖主数据流。

**Windows Robocopy** 以普通用户权限调用系统目录中的程序。目录与同目录的多选文件使用 `/MT:8`，目录包含空目录。复制失败最多重试两次，每次等待一秒。差异更新按大小或修改时间判断，直接写目标。取消时可能留下部分文件，包括被更新的同名文件。若任务从开始就启用 `/Z`，可用相同来源、目标和选项重新入队恢复。任务明细显示原生退出码。两种引擎的队列记录都保存在当次会话。[系统调用与验证](docs/windows-integration.md)

空间分析默认对本地 NTFS 整盘直接读取主文件表（MFT）。普通权限窗口按次向 Windows 申请管理员授权。选择“普通目录扫描”可用当前账户枚举整盘，扫描文件夹、共享和 exFAT 时也会采用目录枚举。两种方式都按逻辑大小汇总，硬链接按路径计数，并提供全树前 100 个大文件。[MFT 使用与统计口径](docs/ntfs-mft.md) · [普通目录扫描与 WizTree 的实测](docs/directory-scan-1.3.1.md)

## 需求、选型与实现

- [需求与验收](docs/spec.md) · [领域词汇](GLOSSARY.md) · [分解后的工单](docs/issues) · [架构决策](docs/adr/0001-windows-app.md)
- [取回的六个候选项目](research/README.md) · [浏览模块比较](docs/research-browser.md) · [复制模块比较与基准](docs/research-transfer.md) · [空间分析模块比较与基准](docs/research-scan.md)
- [实现与模块接口](docs/architecture.md) · [验证结果与复现](docs/verification.md)
- [NVMe、SATA SSD 与机械硬盘测试矩阵](docs/media-benchmarks.md) · [磁盘识别与 Robocopy 接入](docs/windows-integration.md)

浏览、传输和分析各自维护状态，通过“选中的路径”“目标目录已更新”“在浏览页定位”等事件连接。扫描使用已引入项目的上游源码，构建时只需产品目录。

1.3.1 在 Windows 11 x64 上验证了浏览、复制与空间分析。普通权限整卷扫描和 Robocopy 与 FastCopy 的对照测试覆盖 NVMe SSD 和 SATA SSD，机械硬盘的性能待实盘验证。[普通扫描逐轮结果](docs/directory-scan-1.3.1.md) · [复制实测范围](docs/media-benchmarks.md)

## 从源码构建

Windows x64，.NET 10 SDK，PowerShell。在 Atlas 目录运行以下命令。

```powershell
dotnet run -c Release --project src/Atlas/Atlas.csproj
```

运行 `./build.ps1` 生成便携包和可执行文件。首次打包从 NuGet 获取 Windows x64 运行时包；详细验证命令见验证记录。

## 许可证

Atlas 原创代码使用 MIT 许可证。扫描与树图模块包含改编的 DriveVisualizer 代码，其版权与许可声明随包保留。便携包中的 `licenses/` 目录收录 .NET 运行时许可及第三方声明。[MIT 许可证](LICENSE) · [第三方代码声明](THIRD-PARTY-NOTICES.txt)
