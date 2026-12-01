# Rust 版本与实测

基线是 Windows x64 Atlas v1.3.1。Rust 版本独立运行。用户可以在多个标签浏览和管理文件，将选区放入安全复制或 Robocopy 队列，从空间分析下钻或定位回文件，并识别驱动器。NTFS 整卷支持按次授权读取 MFT。实验分支同时保留 C# 版本和现有检查。

## 实现与验收

1. 浏览与桌面联动。以真实窗口验证标签、导航、文件操作、列表与分析、后台队列及磁盘信息。
2. 扫描。两个引擎对同一目录生成可检查的层级、逻辑大小、错误及跳过、Top 100；用固定夹具核对结果。管理员 MFT 单独验证。
3. 复制。在临时目录验证内容、同名策略、取消清理和系统 Robocopy 行为。
4. 对照。先核对产物与输出，再用相同设备和数据集交错测两版发布构建，冷扫描与立即复扫分别报告；记录单轮耗时、工作量、缓存条件和环境。固定数据上的浏览、扫描与复制均做对照。在可用 NVMe、SATA SSD 上测，机械盘须有实物。区分引擎与 GUI、两种实现的差异和语言本身。

## 从便携包使用

解压后打开 `atlas-rust.exe`。在“文件浏览”输入路径，多选后加入复制队列，或使用 Windows 剪贴板、重命名和回收站。在“传输队列”选择安全复制与 SHA-256 校验，或选择系统 Robocopy 的差异更新与可续传模式。安全复制按文件提交，Robocopy 在目标路径上直接写入。任务表的取消操作适用于等待中和运行中的任务。

“空间分析”接受目录或卷根。自动模式在本地 NTFS 卷根申请管理员授权，并在授权不可用时回退到普通目录枚举。可以显式选择扫描方式。扫描结束后可以下钻树图、查看整个扫描范围内最大的 100 个文件，并在文件浏览页定位。“磁盘信息”关联盘符、传输总线、物理型号和介质。设备返回的信息不足时显示未知。Storage Spaces 的卷和底层设备分别列出。

桌面窗口使用 Windows 原生控件。空间树、NTFS 记录解析、复制和校验代码在 Rust 进程中执行。Robocopy 模式调用 Windows 自带的程序，磁盘信息复用 Atlas 的 Windows PowerShell 存储查询并补查 USB 设备。整个桌面平时以普通用户身份运行，MFT 读取单独启动只读助手。

本轮性能数据覆盖 Q 盘的 NVMe SSD 与 D 盘的 SATA SSD。硬件识别将 USB 转接的 I 盘识别为 Intel SSD。本机没有确认可用的机械 HDD，因此尚缺这一类介质的横向数据。

## 构建与复现

在 PowerShell 7 中执行以下命令。需要 Windows x64、Rust 的 `x86_64-pc-windows-msvc` 工具链、Visual C++ 构建工具和 Windows SDK。两种实现的对照驱动还需要 .NET 10 SDK。首次构建会按 Cargo.lock 下载依赖，已缓存的环境可向打包脚本传 `-Offline`。

```powershell
.\build-rust.ps1
cargo test --release --locked --manifest-path rust/Cargo.toml -- --test-threads=1
.\checks\RustDesktop\Smoke.ps1
.\rust\target\release\atlas-bench.exe --disk-info
.\rust\target\release\atlas-bench.exe scan .\rust\src --digest
```

真实窗口测试可加 `-ExerciseRecycle` 验证回收与还原本次创建的临时文件。另有 `-ExerciseClipboard` 用于验证跨标签剪切、重复粘贴和其他程序中途更新剪贴板。此开关会覆盖交互会话的剪贴板，适合在测试账户中运行。固定树的逐项摘要、复制清单、真实卷读盘计数和启动观测随分支提交。[桌面测试脚本](../checks/RustDesktop/Smoke.ps1) · [固定夹具与整卷测试命令](../checks/RustBench/README.md) · [GUI 实测](rust-startup.md) · [引擎对照](rust-benchmarks.md) · [管理员 MFT 对照](rust-mft-benchmarks.md)
