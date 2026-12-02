# Atlas 全 Rust 重写的可行性与性能评估

**建议在现有 Rust / Win32 桌面版上继续开发。** 在已有的预热测试中，用户打开小目录时能早约 680 ms 读到文件名。下一笔工程投入应优先测量后台结果到达窗口的等待，并减少批量小文件安全复制时的改名开销。后者已有同一语言、同一 Windows API 的对照实验。发布版 C# 1.3.1 应继续充当回归基线，C# 复制工作进程可作性能对照。现有结果不足以支持为追求速度再次从零开发整个应用。[桌面启动](rust-startup.md) · [安全复制实验](safe-copy-hybrid.md)

这次用 Matt Pocock 的 `ask-matt` 选择 `research`，分别从原始计时和产品源码核对性能结论，从官方资料调研桌面交互，再用 `prototype` 把跨工作区的两条操作路径做成可运行的样例。下文把已有测量、待验证的优化和建议验收值分开标出。[技能版本记录](../research/README.md) · [桌面交互方案](desktop-interaction-plan.md) · [离线交互样例](desktop-flow-prototype.html)

## “全 Rust”涉及哪些代码

在本次核对的实验分支基线 `ce75b57` 上，普通用户可以直接运行 `atlas-rust.exe`。窗口和浏览、队列、目录扫描、NTFS 主文件表（MFT）解析和构树、安全复制调度及 SHA-256 校验都已有 Rust 实现。MFT 在本地 NTFS 卷根按次请求只读提升助手，桌面进程继续使用普通权限。这些部分可直接优化。仓库里的 C# 工作进程属于实验工具，运行 Rust 桌面版无需另装 .NET。[Rust 版功能与运行说明](rust-edition.md) · [MFT 助手](../rust/src/mft/broker.rs) · [混合原型](../checks/HybridCopy/README.md)

| 现有边界 | 建议与依据 |
|---|---|
| Windows Shell | 保留移动、回收等操作与 `IFileOperation` 的集成。系统负责相应的确认、撤销与取消行为，应用要关注选区、目标和结果是否正确。自行实现这些交互会增加兼容工作，现有测量也未显示它们是瓶颈。[Atlas Shell 调用](../rust/src/desktop/shell_operation.rs) · [Microsoft 接口说明](https://learn.microsoft.com/en-us/windows/win32/api/shobjidl_core/nn-shobjidl_core-ifileoperation) |
| 系统 Robocopy | 保留独立的差异更新、重试和可续传模式。Atlas 已负责参数、队列与退出状态。`/Z` 允许中断后继续，文件直接写入目标。安全复制则在校验成功后逐文件提交最终名称，两种模式有不同的完成条件。[Atlas 调用](../rust/src/transfer/robo.rs) · [Microsoft Robocopy 文档](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/robocopy) |
| 磁盘识别 | 进入磁盘信息页时才在后台启动系统 PowerShell 读取 Storage 提供程序，Rust 补查 USB 设备。先测“打开该页→型号与介质可读”。若子进程启动占显著时间，可试验从 Rust 直接查询 WMI，逐卷比对盘符、总线、桥接型号、未知介质、Storage Spaces 的物理成员，以及查询失败时的基本卷列表。[调用位置](../rust/src/desktop/workspace.rs) · [存储实现](../rust/src/storage.rs) · [Windows 存储关联模型](https://learn.microsoft.com/en-us/windows-hardware/drivers/storage/storage-management-api-classes) |

## 实测支持哪些判断

以下数字来自仓库已有的 2026-12-02 同机 Release 实验，本次复核原始记录，未重新计时。Q 是 NVMe SSD 上的 Storage Spaces NTFS 卷，D 是 SATA SSD 上的 NTFS 卷。表中箭头按 **C# → Rust** 排列，耗时取中位数。MFT 单列每轮 C# 减 Rust 的差值再取中位数。[构建摘要、工作负载和核对方法](rust-benchmarks.md)

| 用户操作与计时终点 | 观测值 | 对决策的意义 |
|---|---|---|
| 启动新进程，到 16 文件目录的指定文件名可见、可由 UI Automation 读取 | 826.47 → 147.16 ms，Rust 快 6/6，此时进程峰值工作集 237.21 → 15.16 MiB | 保留 Rust 原生窗口的启动优势。两端各预热一次、保留系统缓存，探针含 UI Automation 开销。开机后首次启动及大型目录首屏须另测。[启动逐轮记录](rust-startup.md) |
| 新进程中枚举并默认排序 8,192 项，计至引擎返回 | Q 为 73.44 → 4.96 ms，D 为 77.27 → 5.00 ms | 普通浏览引擎已很快。调用开销、排序实现与 .NET 首次 JIT 都进入结果，用户看到首行或能再次操作的时刻另计。[固定夹具记录](rust-benchmarks.md) |
| 普通权限整卷目录树和 Top 100，清理待机缓存后 / 立即复扫 | Q 为 20.513 → 18.035 s / 15.194 → 16.467 s，Rust 快 3/6、1/6。D 为 3.945 → 3.578 s / 0.818 → 0.612 s，快 4/6、6/6 | Q 有约 166 万个子目录，立即复扫两端卷级读量中位数都仅约 0.2 MiB。Q 复扫按同轮计算，Rust 典型慢 0.49 s，值得检查热态调度。Q 首个 C# 样本耗时 50.53 s，保留后冷扫仍是各胜三对。[整卷逐次记录](rust-volume-raw.json) · [缓存与读量](rust-benchmarks.md) |
| 提升助手读取 MFT，到普通进程构树与 Top 100 就绪，清理后 / 立即复扫 | 同轮节省时间的中位数，Q 为 1.02 / 1.23 s，Rust 各快 5/6。D 为 1.67 / 1.37 s，各快 6/6 | 保留 Rust MFT 路径。D 后两轮有超过 20 s 的慢样本，清理后两列的独立中位数为 15.321 / 6.097 s，直接相减会高估同轮典型收益。UAC 等待包含在时间内，工作集只采了父进程。[配对结果及范围](rust-mft-benchmarks.md) |
| 513 文件、132 MiB，安全复制引擎返回，关闭 / 开启校验 | Q 为 205 → 518 ms / 488 → 667 ms，D 为 197 → 526 ms / 476 → 680 ms | 两端都以 `CopyFileExW` 传输内容，各轮目录和文件内容经独立核对。当前 Rust 实现在这组本地同卷 SSD 任务中耗时较长。[引擎对照](rust-benchmarks.md) · [复制阶段实验](safe-copy-hybrid.md) |

WizTree 的历史成绩可用于选取复测场景。11 月 29 日普通枚举三轮，Q 盘清理后 / 复扫为 26.84 / 26.11 s，D 盘为 4.09 / 1.70 s。11 月 28 日 Q 盘管理员 MFT 单次为 8.52 s。两组使用 WizTree 自报完成时间，与 12 月 2 日 Rust 的构建、日期和终点不同，缺少逐项输出核对。若要据此选默认引擎，应在同一批次复测两款产品，核对可比的统计范围。[WizTree 普通枚举对照](directory-scan-1.3.1.md) · [WizTree MFT 记录](ntfs-mft.md#q-盘-wiztree-基线)

## 接下来做什么，达到什么条件才采用

以下是同一主机上的**建议验收门槛**，用于决定单项改动是否进入默认路径。按可单独验证、可回退的范围推进。

1. **先测浏览等待。** 导航在后台枚举并排序，主线程处理每条窗口消息后接收结果。窗口空闲时由 100 ms 定时器唤醒。筛选和点击列头还会在界面线程重排。分别记录“读取结束→窗口接收→指定行可见”和“最后一个输入→正确选区可用”。若等待集中在消息传递，试验结果就绪时主动唤醒。若集中在筛选，则单独试验后台排序，并丢弃过期结果。建议在 8,192 项的本地热目录上至少测 30 对，目标为筛选到可操作的 P95 ≤100 ms，小目录启动到首行的中位数 ≤180 ms。完整交互与状态恢复另见配套设计。[消息循环及排序入口](../rust/src/desktop.rs) · [结果接收](../rust/src/desktop/workspace.rs) · [桌面交互方案](desktop-interaction-plan.md) · [可操作原型](desktop-flow-prototype.html)
2. **单独优化批量安全复制。** 对 512 个已有文件只计改名，Q 盘从独立暂存子目录移出需 375.89 ms，同目录内改名为 49.54 ms。D 为 372.62 / 48.97 ms。Q 盘 513 文件的 Rust 整任务中，原方案到同目录实验版从 507 降至 181 ms（校验关闭），从 696 降至 450 ms（校验开启）。[改名与整任务观测](safe-copy-hybrid.md)

   同一轮实验的 C# 1.3.1 → 同目录 Rust 候选引擎耗时，Q 盘为 206.18 → 181.42 ms（校验关闭）、498.77 → 449.75 ms（开启）。D 盘为 197.73 → 191.25 ms、483.24 → 420.18 ms。四对中，D 关闭校验时各快两对，其余三项 Rust 各快四对。各轮均为新进程，此处只计引擎，复制后独立核对清单。该实验还改了暂存名的预约和复制标志，恢复完整保护后的成绩仍需实测。[四对引擎原始记录](copy-layout-observations.json)

   这个实验版会关闭预留句柄再按路径写入，只适合固定实验目录。正式候选必须证明暂存属于本任务、并发出现的新目标得到保护、取消或校验失败时原文件完整，并覆盖跳过、更新、覆盖、只读文件、长路径、重解析点和 NTFS 命名流。内容校验应注明 SHA-256 覆盖默认数据流，命名流另行核对。任一项失败即保留现有安全路径。[现有提交逻辑](../rust/src/transfer/safe.rs) · [回归用例](../rust/src/transfer/tests.rs) · [CopyFileExW 契约](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-copyfileexw)

   正确性通过后，建议在 Q、D 的常驻进程中各测至少 10 对。以现有 Rust 为基线，要求混合任务开关校验两项的同轮耗时降幅中位数均 ≥20%。单个 8 KiB、128 MiB 文件的中位数退化不超过 5 ms。C# 常驻混合原型在 Q 的同一批文件上也把不校验耗时从 515.65 降至 178.56 ms，但单个 128 MiB 文件分别为 31.76 与 32.05 ms。只有确有批量收益且安全 Rust 方案未达标时，才值得为混合方案补齐进度、取消、多来源及冲突策略协议，并计入两进程的首任务和常驻内存成本。[常驻原型同条件对照](safe-copy-hybrid.md)
3. **针对 Q 的目录复扫做一个并发实验。** Rust 按设备寻道特性选工作线程、同级目录分批提交。C# 会参考稀疏叶目录比例、队列积压和卷读取量调整并发。先在热态取 CPU 栈、队列等待和物理 I/O，再单独比较固定线程数与按负载减线程。建议 Q 复扫相对现有 Rust 节省 ≥5%，Q 清理后以及 D 两组耗时中位数的退化均 ≤5%，方向至少在两次独立测试中一致。收益若只出现在某种目录形状，策略就限制在相应条件内。[Rust 扫描队列](../rust/src/scan/walk.rs) · [C# 自适应并发的触发条件](directory-scan-1.3.1.md)

4. **为 MFT 的下一次优化定位耗时。** 提升助手沿 MFT 的逻辑顺序按最多 2 MiB 分块读卷并解码，管道读写两端已各有 256 KiB 缓冲，父进程接收记录、构树和排序，最后由窗口显示。对齐分段时间，分别采 CPU 栈、管道阻塞和分配量，再决定是改解码、批量传输还是构树。保留扫描末尾的卷几何与区段映射复核、只读权限边界以及取消路径。同步采父进程和助手的工作集时间序列，可比较同一时刻的私有工作集总量。当前数据没有拆出各段成本，绝对收益待测。[卷读取和校验](../rust/src/mft/volume.rs) · [缓冲与管道](../rust/src/mft/broker.rs) · [构树与排序](../rust/src/mft/tree.rs)

## 何时让 Rust 成为默认版本

建议先并行提供稳定 C# 版和 Rust 候选版，逐项合入已验收的浏览、扫描改进。整版切换需要经过真实窗口上的浏览→复制、分析→定位、磁盘识别，以及冲突、取消和错误恢复验收。以安全复制为例，前述 ≥20% 是相对原 Rust 的改进门槛。若要取代 C# 默认路径，建议正式候选在相同语义、进程状态、介质及校验设置下再与 C# 配对，混合任务中位耗时在各组最多高 5%，并通过全部正确性回归。实际机械盘与远程 SMB 仍缺性能验收，可先对通过验证的本地 SSD 范围做有限发布。出现误覆盖、取消后原件受损或扫描结果不一致，立即回退对应实现。若仅某类设备未达到预算，保留其原路径与 C# 稳定版。[桌面验收入口](../checks/RustDesktop/Smoke.ps1) · [复制对照与限制](safe-copy-hybrid.md) · [可测介质](media-benchmarks.md)

## 怎样避免测出虚假的收益

- **比较同一份工作。** 固定提交与可执行文件哈希、用户权限、夹具和起止点。扫描同时核对含相对路径、逻辑大小、错误与跳过状态的目录树和 Top 100。复制固定同名策略、并发度、校验模式，每轮写入独立目标，停表后核验内容、空目录、命名流及相关属性。活动卷记录每轮工作量，目录内容变动时用静态夹具判断正确性。[现有复测入口](../checks/RustBench/README.md) · [排行核对](rust-ranking-check.json)
- **交错配对，记录缓存。** 在同一设备上交替 A/B 与 B/A，清理并验证待机缓存后测一次，再以相同版本立即复扫。清理后仍可能保有活动页及设备缓存。新进程首调、预热后的常驻任务和实际 GUI 首屏分别报告。保留每轮耗时、配对差、中位数、胜负与离群值，短交互增加样本后再报告 P95。Windows 默认会延迟回写，显示完成的时刻与写入稳定介质的时刻应分别计量。[缓存记录](rust-volume-raw.json) · [Windows 文件缓存](https://learn.microsoft.com/en-us/windows/win32/fileio/file-caching)
- **只把结论推广到测过的设备。** 另选代表性样本用 WPR 采集 CPU、Disk I/O、File I/O，SMB 加网络 I/O，在 WPA 中对齐应用阶段，区分调度、文件系统、设备和网络等待。正式计时独立于详细跟踪。新增一块确认的机械盘、跨物理盘复制和两台机器之间的 SMB，记录寻道特性、网络往返时间、协议与服务端缓存。已有 SMB 回环夹具验证了目录范围与联接点行为，真实链路的性能仍待测。机械盘和远程 SMB 各自通过同输出实测后，再为它们设默认策略。[硬件与回环验证](rust-benchmarks.md) · [WPR 采集配置](https://learn.microsoft.com/en-us/windows-hardware/test/wpt/built-in-recording-profiles) · [Microsoft SMB 性能说明](https://learn.microsoft.com/en-us/troubleshoot/windows-server/networking/slow-smb-file-transfer)
