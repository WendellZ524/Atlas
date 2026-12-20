# Rust / Win32 桌面候选

在 `main` 的 `rust/` 目录维护独立运行的桌面候选，正式发行基线是 [Atlas 1.3.1（C# / WPF）](../README.md)。Rust 版支持多标签文件管理、安全复制、Robocopy、空间分析和磁盘识别，运行时无需另装 .NET。[主线决策](adr/0002-single-main.md)

下文仅供开发者验证 Win32 候选。GPUI 实验已归档，可查阅[历史测量](gpui-validation.md)。用户下载见[项目首页](../README.md)。

## 实现与验收

1. 浏览与桌面联动。以真实窗口验证标签、导航、文件操作、列表与分析、后台队列及磁盘信息。
2. 扫描。两个引擎对同一目录生成可检查的层级、逻辑大小、错误及跳过、Top 100；用固定夹具核对结果。管理员 MFT 单独验证。
3. 复制。在临时目录验证内容、同名策略、取消清理和系统 Robocopy 行为。
4. 对照。先核对产物与输出，再用相同设备和数据集交错测两版发布构建，冷扫描与立即复扫分别报告；记录单轮耗时、工作量、缓存条件和环境。固定数据上的浏览、扫描与复制均做对照。在可用 NVMe、SATA SSD 上测，机械盘须有实物。区分引擎与 GUI、两种实现的差异和语言本身。

## 从便携包使用

解压后打开 `atlas-rust.exe`。在“文件浏览”中选中文件或目录并复制，在目标文件夹粘贴即开始后台复制。键盘和工具栏使用同一条路径。普通粘贴使用原生安全复制，保留目标中的同名文件。点“复制进度”或按 `Ctrl+2` 可以查看传输结果、跳过项和错误，也可以取消等待中或运行中的任务。剪切后粘贴沿用 Windows 的移动操作。

需要覆盖同名文件、校验 SHA-256 或使用 Robocopy 时，点“高级复制…”，选择目标和选项后点“开始复制”。这些设置只适用于从该表单提交的任务。安全复制按文件提交。Robocopy 直接写目标，取消后可能留下部分文件。

同目录实验包需运行 `.\build-rust.ps1 -SiblingCopyLab` 单独构建。解压 `dist/Atlas-rust-sibling-lab-win-x64.zip` 后，在“高级复制…”里选择“同目录安全复制（实验）”。任务详情会显示实际使用的路径和原因。打开 SHA-256 时，实验路径逐流校验，原生及回退路径只校验主数据流。[实测与限制](desktop-safe-copy-acceptance.md)

“空间分析”接受目录或卷根。自动模式在本地 NTFS 卷根申请管理员授权，并在授权不可用时回退到普通目录枚举。可以显式选择扫描方式。扫描结束后可以下钻树图、查看整个扫描范围内最大的 100 个文件，并在文件浏览页定位。“磁盘信息”关联盘符、传输总线、物理型号和介质。Storage Spaces 的卷和底层设备分别列出。当前版本回退到基本卷查询后，未能取得的容量可能显示为 `0 B`。

桌面窗口使用 Windows 原生控件。空间树、NTFS 记录解析、复制和校验代码在 Rust 进程中执行。Robocopy 模式调用 Windows 自带的程序，磁盘信息复用 Atlas 的 Windows PowerShell 存储查询并补查 USB 设备。整个桌面平时以普通用户身份运行，MFT 读取单独启动只读助手。

本轮性能数据覆盖 Q 盘的 NVMe SSD 与 D 盘的 SATA SSD。硬件识别将 USB 转接的 I 盘识别为 Intel SSD。本机没有确认可用的机械 HDD，因此尚缺这一类介质的横向数据。

## 构建与复现

从仓库根目录用 PowerShell 7 执行。需要 Windows x64、Rust 的 `x86_64-pc-windows-msvc` 工具链、Visual C++ 构建工具和 Windows SDK。两种实现的对照驱动还需要 .NET 10 SDK。首次构建会按 Cargo.lock 下载依赖，已缓存的环境可向打包脚本传 `-Offline`。普通候选包位于 `dist/Atlas-rust-win-x64.zip`。

打包脚本从本次 Cargo 构建报告读取两个 EXE 的路径。运行 `.\checks\Test-RustPackages.ps1` 可在保留另一版本旧产物的情况下，显式指定 Windows x64 MSVC 目标，双向切换普通版与实验版，解压核对两个程序的 SHA-256，并验证普通版拒绝 `--sibling`、实验版成功复制。检查会重建 dist 中的两个 ZIP。

```powershell
.\build-rust.ps1
cargo test --release --locked --manifest-path rust/Cargo.toml -- --test-threads=1
$check = Join-Path 'dist' ([guid]::NewGuid().ToString('N'))
Expand-Archive -LiteralPath 'dist/Atlas-rust-win-x64.zip' -DestinationPath $check
$package = Join-Path $check 'Atlas-rust-win-x64'
.\checks\RustDesktop\Smoke.ps1 -Exe (Join-Path $package 'atlas-rust.exe')
& (Join-Path $package 'atlas-bench.exe') --disk-info
& (Join-Path $package 'atlas-bench.exe') scan .\rust\src --digest
```

真实窗口测试可加 `-ExerciseRecycle` 验证回收与还原本次创建的临时文件。`-DirectPasteOnly` 在临时目录单独验证多选、Ctrl+C/V、目标列表刷新、焦点、同名跳过和高级复制设置隔离。`-ExerciseClipboard` 还测试跨标签剪切、重复粘贴和其他程序中途更新剪贴板。两个剪贴板开关会写入测试所在窗口站的剪贴板，运行时可使用单独的测试会话。固定树的逐项摘要、复制清单、真实卷读盘计数和启动观测可在仓库内查阅。[桌面测试脚本](../checks/RustDesktop/Smoke.ps1) · [固定夹具与整卷测试命令](../checks/RustBench/README.md) · [GUI 实测](rust-startup.md) · [引擎对照](rust-benchmarks.md) · [管理员 MFT 对照](rust-mft-benchmarks.md)
