# Rust 与 Atlas 1.3.1 引擎实测

在 Windows x64 普通用户 PowerShell 7 中构建两个 Release 入口和独立枚举校验器。从仓库根目录执行以下命令。

```powershell
cargo build --manifest-path rust/Cargo.toml --release --locked
dotnet build -c Release checks/RustBench/Baseline.csproj
dotnet build -c Release checks/ScanPerf/ScanPerf.csproj
dotnet build -c Release checks/RustMftBench/MftBaseline.csproj
$null = New-Item -ItemType Directory -Path .scratch -Force
$bench = (Get-Item rust/target/release/atlas-bench.exe).FullName
.\checks\RustBench\Measure.ps1 -Suite Fixture -RustExe $bench -Report .scratch/fixtures.json
.\checks\RustBench\Measure.ps1 -Suite Volume -CacheMode Purge -RAMMap .scratch/RAMMap/RAMMap64.exe -RustExe $bench -Report .scratch/volumes.json
.\checks\RustBench\Measure.ps1 -Suite Volume -VolumeEngine MFT -CacheMode Purge -RAMMap .scratch/RAMMap/RAMMap64.exe -RustExe $bench -Report .scratch/mft.json
.\checks\RustBench\Summarize.ps1 .scratch/mft.json | Format-Table -AutoSize
```

汇总脚本给出两个引擎各自的中位数、同轮 Rust 减 C# 耗时差的中位数与极值，以及 Rust 更快的对数。正差表示该轮 Rust 较慢。普通目录枚举和 MFT 使用不同的 C# 基线入口。MFT 对照计入启动提升助手、读取、进程间传输和构树，内存计数仅覆盖普通权限的父进程。[管理员整卷结果](../../docs/rust-mft-benchmarks.md)

默认测试 Q、D 两个卷，每种配置交错执行六对。向脚本传入 `-ReleaseArchive dist/Atlas-rust-win-x64.zip` 会核对运行程序与压缩包内程序的 SHA-256，并将整包摘要一并写入报告。可用 `-FixtureCases browse` 限制计时项目。可用 `-Drives Q` 或 `-Rounds 1` 选择设备和轮数。需保留普通令牌运行测试进程。使用 `-CacheMode Observed` 可以在系统自然缓存状态下测整卷首次扫描及其立即复扫。两种缓存条件会分别标记。

C# 适配器直接编译同一工作树中的 Atlas 1.3.1 扫描器、浏览器和安全复制引擎。浏览器使用窗口的默认名称比较器。Rust 命令调用产品代码。每个样本在独立进程执行。每一对的先后顺序按 C#/Rust、Rust/C# 交替。core 时间从进入操作到得到结果。扫描计至首层排序和前 100 名就绪。wall 时间从启动进程前到进程退出，包含加载、输出与清理。peak 是结果就绪附近读取的进程峰值工作集。窗口绘制、交互延迟和启动到首屏属于另外的 GUI 测试。

每个卷的静态树由现有 ScanPerf 夹具生成。每层小计、目录状态和文件逻辑大小的 SHA-256 同时对照独立 DirectoryInfo 枚举与两种引擎。前 100 个文件按大小、名称与祖先顺序核对相对路径和逻辑字节数的 SHA-256。排序浏览使用夹具的 wide 目录，共 8,192 个文件。复制使用固定种子生成 128 MiB 大文件、512 个 8 KiB 文件和一个空目录。每轮写入新目标，分别测开启和关闭 SHA-256 校验的情况。两种模式都在计时结束后核对全部目录、文件长度与内容哈希。每轮核对完成后仅清理本次创建的临时目录。

清理待机缓存的助手每次测试计划仅申请一次 UAC。安装目录在本次助手结束时删除。助手只接受有次数上限的 purge 请求，从签名有效的 [Microsoft RAMMap 1.63](https://learn.microsoft.com/en-us/sysinternals/downloads/rammap) 运行固定参数 `-Et`。请先在本机阅读并接受其许可。当前固定的 RAMMap64.exe SHA-256 为 `E970913798481432CD590991577089E68510B861DC669DCAB24FEB06AAE0DF52`。每次清理记录系统待机缓存的三个分量之和。若清理后大于 512 MiB 且超过清理前的一半，测量中止。这个条件允许 OS 继续使用活动元数据页和设备缓存。整卷可能随其他应用活动变动，原始报告记录卷级读请求数和字节数的原始累计计数差，含同卷其他进程的读取。每轮还保留工作量、读取错误、跳过数及前 100 名数量。

输出中的 complete 为 true 表示指定计划全部通过。报告保留设备、时间、内存、可执行文件摘要及夹具校验摘要。运行中的检查点可用于诊断中断。
