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
