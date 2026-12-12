# 安全复制对照的复现

在 Windows x64 上使用 PowerShell 7、.NET 10 SDK、Rust MSVC 工具链及 Windows SDK。从仓库根目录执行。变体由 `79ee7ff` 创建独立检出，输出目录为脚本最后一行。实验补丁只应用在这些检出中。

```powershell
dotnet build -c Release checks/RustBench/Baseline.csproj
$variants = (.\checks\CopyPerf\BuildVariants.ps1 | Select-Object -Last 1)
$cs = (Resolve-Path checks/RustBench/bin/Release/net10.0-windows/Baseline.exe).Path
$null = New-Item -ItemType Directory -Force .scratch
$measure = '.\checks\CopyPerf\Measure.ps1'
& $measure -Baseline $cs -Profile "$variants/profile.exe" -Rounds 4 -Report .scratch/phase.json
.\checks\CopyPerf\MeasureRename.ps1 -Report .scratch/rename.json
& $measure -Baseline $cs -Original "$variants/original.exe" -Candidate "$variants/sibling.exe" -Alternative "$variants/shared.exe" -Rounds 4 -Report .scratch/layout.json
```

再按[混合宿主说明](../HybridCopy/README.md)构建。以下命令测新进程、已启动的引擎以及小文件、大文件与混合任务。报告路径须未被占用，`-Drives Q,D` 可换成本机目标盘符。脚本在指定卷新建自己的夹具目录，每次使用空目标，核验后清理。文件缓存保留系统自然状态。

```powershell
$hybrid = (Resolve-Path checks/HybridCopy/bin/Release/net10.0-windows/atlas-hybrid.exe).Path
$native = (Resolve-Path checks/HybridCopy/bin/Release/net10.0-windows/atlas-warm-rust.exe).Path
& $measure -Baseline $cs -Original "$variants/original.exe" -Candidate "$variants/handle.exe" -HybridHost $hybrid -Rounds 10 -Report .scratch/engine.json
foreach ($load in 'tiny','bulk') {
    & $measure -Baseline $cs -Original "$variants/original.exe" -Candidate "$variants/sibling.exe" -HybridHost $hybrid -Workload $load -Rounds 5 -Report ".scratch/$load.json"
}
foreach ($load in 'mixed','tiny','bulk') {
    & $measure -Baseline $cs -ResidentRust $native -HybridHost $hybrid -Workload $load -Rounds 6 -Report ".scratch/resident-$load.json"
}
```

`coreMs` 是引擎用时，`wallMs` 是外部观察到的完成时间。新进程计入启动、输出与退出，常驻引擎计从提交请求到收到结果。每种校验设置、每个盘均为常驻引擎丢弃一次预热。原 Rust 的诊断补丁记录各阶段的累计工作线程毫秒。多个线程可以同时工作，该列不能相加作为用户等待时间。

同目录暂存变体模拟 C# 的暂存文件布局，限制为本地测试脚本创建的夹具。本组对照只使用新目标，混合宿主只支持单来源、跳过同名、可选 SHA-256。两者都是比较用入口。[实测与限制](../../docs/safe-copy-hybrid.md)

执行 `.\checks\CopyPerf\Summarize.ps1 .scratch/resident-mixed.json` 可从逐轮数据重算中位数。报告中的 Candidate、Alternative 分别对应该命令所传的候选程序。engine 对照的 Candidate 是按句柄改名；layout 对照的 Candidate 是同目录暂存，Alternative 是共享暂存目录；tiny、bulk 新进程对照的 Candidate 也是同目录暂存。报告保留各程序 SHA-256。

## 完整保护下的 NTFS 单文件及批量复制

从仓库根目录构建同一份常驻 Release 程序。它在每条请求中选择原有子目录暂存或同目录候选路径，两种模式均经过正式的任务规划和四线程复制队列。

```powershell
dotnet build checks/RustBench/Baseline.csproj -c Release
cargo build --manifest-path checks/HybridCopy/ResidentRust/Cargo.toml --release --locked --features protected-bench --target-dir checks/HybridCopy/obj/protected
$baseline = 'checks/RustBench/bin/Release/net10.0-windows/Baseline.exe'
$worker = 'checks/HybridCopy/obj/protected/release/atlas-warm-rust.exe'
foreach ($load in 'tiny','bulk','mixed') {
    $report = "protected-$load.json"
    .\checks\CopyPerf\Measure.ps1 -Baseline $baseline -ProtectedResident $worker -Drives Q,D -Workload $load -Rounds 10 -Report $report
    .\checks\CopyPerf\Summarize.ps1 $report -Paired
}
```

混合负载有 512 个 8 KiB 小文件和一个 128 MiB 文件。每组小文件中选一个，设置隐藏和存档属性、精确到 100 ns 的三种时间，写入二进制中文名流、空流和 Zone.Identifier。每次提交作业前，通过 Windows 句柄读取八个源文件的原始时间和属性。收到作业结果后，先读完八个目标文件的时间和属性，再读取源文件的当前状态，然后独立核对全部主数据及目录清单和这八个文件的全部命名流。

命名流、主流、文件数或实际路由错误都会中止测量。时间和属性的差异记录在各轮的 `metadataDifferences` 中，同时保留源文件的复制前后值，给出作业返回时的差异。脚本跑完每一对样本，报告分别汇总候选路径在正式轮次和预热中的差异数。检查正确性时同时读取 `complete` 和 `candidateMetadataMatched`。

每种磁盘和校验设置下，每种引擎先预热一次。正式轮次成对测量，两种引擎先运行的次数相同。每轮的 `wallMs` 从宿主提交请求计到收到结果，`coreMs` 是任务函数耗时。独立校验、预热和删除夹具不计入耗时。配对改进率取各轮 `100 × (原生耗时 − 候选耗时) / 原生耗时` 的中位数。报告以主数据字节数计作业大小，命名流的字节数另见 `streamFixtures`。

`tiny` 和 `bulk` 分别把一个 8 KiB 和一个 128 MiB 的普通文件作为唯一源路径传给常驻程序。每次收到回复后先采集文件创建、访问、写入、变更时间和属性，再独立计算目标文件的 SHA-256，并检查目标目录只有该文件。两端主流哈希、句柄元数据、实际路由及原因随原始记录保存。每份报告从新启动的常驻程序开始，`warmups` 记录首次请求、首次候选路由及后续各组预热的墙钟和引擎耗时。各组交替以原生、候选为首，判断单文件门槛时取同轮“候选减原生”毫秒差的中位数，正值表示候选更慢，未取整值不超过 5 ms 即达标。

## 统一测量记录

在仓库根目录使用 Node.js 22+ 执行 `node checks/CopyPerf/performance.mjs normalize run.json docs/copy-desktop-bulk.json`。支持 Measure.ps1 报告和 docs/directory-scan-1.3.1.json。source 完整保留原报告（含预热），records 以 index 对应正式观测，缺失字段为 null。pair 仅在本次运行内有效。清空待机缓存与立即复扫分开记录。新保护模式报告含本机名称，对外分享前检查机器和磁盘信息。

## 配对回归

在仓库根目录运行以下命令。输出前缀对应的 .json 和 .md 文件须未被占用。

```powershell
node --test checks/CopyPerf/performance.test.mjs
node checks/CopyPerf/performance.mjs compare acceptance docs/copy-desktop-tiny.json docs/copy-desktop-bulk.json docs/copy-desktop-mixed.json
```

支持原始报告或统一记录（从 source 重算）。仅在同一报告内按轮次配对 Native 和 Sibling，旧报告假设单机。仅有盘符且缺少磁盘信息时判为 INCONCLUSIVE。正式观测须覆盖全部声明轮次且至少十对。wallMs 分别给出双方中位数、候选减原生的配对差中位数、配对降幅中位数及候选严格更快的百分比。至少二十对才给出差值 P95（最近秩）。按[桌面验收](../../docs/desktop-safe-copy-acceptance.md)使用未舍入值，单文件差值最多 5 ms，混合降幅至少 20%。correctness 为整份报告的候选元数据核对结果，含预热，与性能判定分列。
