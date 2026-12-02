# 同目录暂存的 Rust 安全复制离发布还差什么

后续实测已完成同目录所有权、普通 NTFS 文件的流与元数据验收，以及 Q、D 两盘各十对的完整作业对照。开启 SHA-256 时，候选的配对耗时分别降低 39.88% 和 38.59%。[实测结果与原始记录](protected-copy-results.md)

**截至 2026-12-02，建议保留当前 Rust 默认引擎。同目录改名值得继续，但现有补丁只适合跑基准。** 最先要证明的是，从创建临时文件到提交或放弃，程序始终只操作自己创建的那个文件。补丁在开始复制前就放开了预约，并且在成功改名后仍会按旧文件名清理。两块 SSD 上已有充分的性能信号，下一次计时应测解决这两个问题后的候选。[实验补丁](../checks/CopyPerf/variants/sibling-benchmark-only.patch) · [逐轮性能记录](copy-layout-observations.json)

本次按 Matt Pocock 的 `ask-matt` 选择 `research`，核查对象为 `d7f0c64` 的正式传输入口和基于 `79ee7ff` 构建的同目录实验补丁。本文把首次可发布范围定为本地 NTFS、同卷且运行时能识别的已验证 SSD。发布到更广设备范围另列验收条件。[研究方法版本](../research/README.md) · [同目录变体的构建入口](../checks/CopyPerf/BuildVariants.ps1)

## 当前产品已经做到了什么

桌面队列调用 Rust 的 `transfer::run`。默认使用安全复制、跳过同名、四个工作线程，SHA-256 可选。程序检查路径重叠及重解析点，持有来源和目标的父目录链，打开来源普通文件，限制其他写入和改名。默认暂存为目标父目录下每文件一个随机子目录，创建成功后持有目录句柄，用 `CopyFileExW(FAIL_IF_EXISTS)` 向其中的 `data` 复制。可选校验从源和暂存读取主数据流，随后检查取消，再用同卷 `MoveFileExW` 逐文件提交。文件数和完成字节数在提交成功后增加。取消时保留之前提交的文件和已建目录，异常退出允许遗留暂存。[队列入口](../rust/src/desktop/workspace.rs) · [参数与报告](../rust/src/transfer.rs) · [调度与校验](../rust/src/transfer/safe.rs) · [Windows 调用及暂存对象](../rust/src/transfer/native.rs) · [用户可见语义](../README.md#文件和大小的口径)

实验改动只在隔离检出构建，基准脚本固定 `79ee7ff`。正常构建的补丁入口只接受一个来源目录，且须匹配卷根下 `AtlasCopyPerf-<32位十六进制>/mixed`，最终的 `output/mixed` 须尚未存在。本轮用该补丁构建 Release 版 `atlas-bench`，通过正常入口复制普通源文件到空文件夹，返回 `files=0/errors=1`，目标仍为空。产品基线 `d7f0c64` 仍采用上述子目录方案。[构建脚本](../checks/CopyPerf/BuildVariants.ps1) · [实验入口限制](../checks/CopyPerf/variants/sibling-benchmark-only.patch)

## 两个必须修复的对象所有权问题

| 生命周期 | 补丁中的行为 | 发布条件 |
|---|---|---|
| 创建 → 写入 → 校验 → 提交 | 在最终父目录使用 `create_new(true)` 和 `share_mode(0)` 创建随机文件，遇到已存在的名字重选。`Stage` 只保存路径，预约句柄 `_reserved` 在返回时关闭。复制标志从 `FAIL_IF_EXISTS` 改为零，允许覆盖路径上的文件。校验另外打开路径，校验句柄在最终改名前离开作用域。代码持有父目录句柄，不能据此证明叶文件身份。还须验证执行期间父目录身份及重定向行为。 | 写入、校验、提交必须对应同一自有对象。临时名碰撞只能重选或安全失败，不能写入已有项。单靠随机名字、文件类型检查、操作前再查一次 ID，均留有检查后再按路径操作的间隔。[补丁](../checks/CopyPerf/variants/sibling-benchmark-only.patch) · [调用顺序](../rust/src/transfer/safe.rs) · [CreateFileW 共享契约](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilew) |
| 已提交或已被系统清理 → 析构 | `publish` 成功后没有改变 `Stage` 状态。`Drop` 仍查看旧暂存路径，可能清除该名字当前文件的只读属性，再删除它。通常旧名为空。一旦它已被别的文件使用，成功路径也会误清理。复制回调返回 `PROGRESS_CANCEL` 时，Windows 会删除部分输出，留下同样的旧名复用问题。 | 区分未取得对象、持有可清理对象、已提交三个状态。成功改名立即解除清理责任，放弃时仅清理能证明归属的对象。清理失败保留原始错误并记录残留，取消时也应能查看这项诊断。批量按 `.atlas-*.partial` 删除不具备归属依据。[补丁中的 Drop](../checks/CopyPerf/variants/sibling-benchmark-only.patch) · [取消与错误汇总](../rust/src/transfer.rs) · [CopyFileExW 取消契约](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-copyfileexw) |

**本轮独立观测。** 2026-12-02，在本机 NTFS 临时目录用两个自建文件复制 4 字节。目标已存在并由 `FileAccess.Write + FileShare.None` 打开时，`CopyFileExW(flags=0)` 失败，错误码 32（共享冲突）。关闭该句柄再调用同一 API 成功，目标内容为 `01 02 03 04`。因此仅延长原预约句柄的寿命会阻止正常复制。放宽共享后能否维持对象归属，还需独立证明。[CreateFileW](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilew) · [CopyFileExW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-copyfileexw)

## 最小可验证实验

本分支提供 Cargo 示例 `sibling_copy_check`，用于验证单个自建普通文件。在仓库根目录运行下面的命令，参数为已有的本地 NTFS 目录。省略参数时使用系统临时目录。示例在指定位置新建自己的测试目录，只向其中写入合成文件。[示例入口](../rust/examples/sibling_copy_check.rs) · [复制和主数据流校验](../rust/src/transfer/sibling.rs)

```powershell
cargo run --release --locked --manifest-path rust/Cargo.toml --features sibling-copy-lab --example sibling_copy_check -- Q:\
```

2026-12-02，以普通用户身份在 Q 盘（NVMe）和 D 盘（SATA SSD）各验证九个场景。每个场景核对目录项，对成功提交和需要保留的文件逐字节检查，最后核对源文件内容。以下是这次实验的观察结果。[场景和断言](../rust/src/transfer/sibling/check.rs)

| 操作 | 实现使用的权限或行为 | 两块盘上的结果 |
|---|---|---|
| 新建暂存并复制，关闭或开启校验 | `CREATE_NEW`，读、写及删除权限，共享模式为 0。对同一文件句柄写入，需要校验时回到开头读取并计算 SHA-256 | 两种设置各成功提交 1,048,593 字节，内容与独立保存的夹具一致 |
| 取消尚未提交的文件 | 在复制或校验已经处理 0 或 131,072 字节时取消，另测所有字节完成后的提交前取消。通过暂存句柄设置 `FileDispositionInfo` 并关闭 | 五种取消均返回 `Interrupted`，没有成品或暂存残留 |
| 提交前已有人创建目标 | 通过原句柄调用 `FileRenameInfo`，禁止替换 | Windows 返回 183（目标已存在），同名文件保留测试内容 |
| 成功提交后重用旧暂存名 | 成功提交时结束清理责任，在返回调用者前创建另一个占用旧名的文件 | 成品和另一个文件都保持各自内容 |

两盘使用同一个 Release 示例程序，SHA-256 为 `138D51DAEEBEDCE609A131B9EA7C41244479C06EE96386C1B795508628BB2476`。同一工作树的 Release 回归在默认配置通过 23 项，开启实验功能通过 27 项，其中包含空文件在提交成功后收到取消仍然保留的用例。以上为正确性验收，新的性能数据待测。

实验通过同一个排他新建的读写及删除权限句柄写入、回读、改名或标记删除；成功改名即释放清理责任。本机首次用目录句柄和相对叶名调用 `SetFileInformationByHandle(FileRenameInfo)` 时返回错误 87。通过的版本从卷根开始持有目录句柄，逐级拒绝重解析点并禁止删除共享，再以完整目标路径通过暂存文件的原句柄改名，禁止覆盖。逐级打开目录的成本进入后续性能对照。[暂存文件实现](../rust/src/transfer/sibling/stage.rs) · [SetFileInformationByHandle](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-setfileinformationbyhandle) · [FILE_RENAME_INFO](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-file_rename_info)

示例自己生成源文件，复制默认数据流。要把这条路径接到真实文件，下一项实现应核对多个 NTFS 命名数据流、时间、属性及其他受支持的元数据，并验证对暂不支持的输入在写入之前选择现有原生复制引擎。若复制已开始，只有明确知道未提交且成功清理自有暂存，才允许重新执行。取消、权限错误、冲突和校验失败仍应向调用者报告。完成这些检查后，再测带完整保护的常驻 Rust 引擎。[原生复制的元数据行为](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-copyfileexw) · [现有双引擎语义](../README.md#文件和大小的口径)

## 正确性验收

本轮在同一 Windows 主机分别运行下列命令，产品基线 `d7f0c64` 及隔离副本 `79ee7ff + sibling-benchmark-only.patch` 各通过 7/7，均有 16 项被过滤。七项含 Robocopy 和两引擎共用路径检查。补丁的夹具限制由 `cfg(not(test))` 控制，单元测试可以覆盖普通夹具。现有断言已检查主流和可创建时的一个命名流、空目录、三种同名策略、校验阶段取消、同名输入顺序、锁定来源、硬链接身份与联接点。两版同过也说明这些断言尚无法区分其暂存所有权。[测试源码](../rust/src/transfer/tests.rs) · [补丁条件编译](../checks/CopyPerf/variants/sibling-benchmark-only.patch)

```powershell
cargo test --release --offline --locked --manifest-path rust/Cargo.toml --lib transfer::tests:: -- --test-threads=1
```

| 待增加的验收 | 逐项检查的结果 |
|---|---|
| 对象归属及错误处理 | 用可控的阶段边界覆盖暂存名已占用、复制失败、校验不通过、发布失败、成功发布后旧暂存名再被使用。验证旁边已有文件的内容和属性完整，自有残留可解释。正常结束及可正常清理的取消场景均无本任务残留。即使未勾选校验，也应满足归属约束。[Stage](../rust/src/transfer/native.rs) · [补丁](../checks/CopyPerf/variants/sibling-benchmark-only.patch) |
| 最终名冲突 | 预检不存在时，三种策略当前均使用不覆盖提交。若提交时已有目标，Skip 遇 `AlreadyExists` 计跳过，Overwrite、Update 报单项错误并保留后来者。预检已有普通文件时，Skip 跳过。Update 按长度和最后修改时间相同跳过。Overwrite 或确需更新才允许替换。测试目标类型冲突、同源硬链接、重复选区、大小写别名和输入顺序。现有代码对“预检已存在、提交前换了另一文件”只传布尔值，无法指定应替换的对象。建议首版把既有目标交给原路径，并明确这一行为。若要求检测这种更换，应单独证明提交条件，预检或提交前复查都不是有条件替换。[copy_file](../rust/src/transfer/safe.rs) · [根路径去重与重叠检查](../rust/src/transfer.rs) · [MoveFileExW](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-movefileexw) |
| 取消、计数及清理 | 在预留后、复制中、校验中、提交前和刚提交后取消。已确认取消且尚未提交的文件应保留旧目标。已经提交的完整文件和已建目录保留。并发时逐文件核对最终内容与 `files/bytes/skipped/errors/changed/canceled`，区分进度中的已传字节与成功提交字节。覆盖只读暂存、锁定目标、空间不足或模拟写入失败，核对诊断及无关文件。异常退出按已公开的残留口径验收。[调度和提交](../rust/src/transfer/safe.rs) · [结果计数](../rust/src/transfer.rs) · [产品说明](../README.md#文件和大小的口径) |
| 流、属性与路径 | 在明确支持命名流的 NTFS 夹具中强制要求建流成功，核对多个 ADS 的名称和内容、零字节主流、Unicode 与长路径、父目录链和重解析点。对照原生复制核验最后修改时间、只读/隐藏属性、读取失败时的结果及只读目标。文档已约定 SHA-256 只覆盖主流。原生 API 还保留扩展属性和安全资源属性，将普通字节复制用于更多文件前需要给出覆盖或回退依据。测出差异的文件绝不能静默丢失数据或元数据。[当前断言](../rust/src/transfer/tests.rs) · [主流校验约定](../README.md#文件和大小的口径) · [CopyFileExW 的保留范围](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-copyfileexw) |

通过上述用例后，解包候选发布包，给 `Smoke.ps1 -Exe` 传入解包后的 `atlas-rust.exe`（脚本默认指向构建目录），再由实际桌面队列验证并发、取消和结果明细。运行时能按任务选择原实现，确保一次提交只计数一次。出现无关项被改动、取消后旧目标受损或校验失败仍发布，就停用候选。[桌面调用点](../rust/src/desktop/workspace.rs) · [现有桌面检查入口](../checks/RustDesktop/Smoke.ps1)

## 性能与适用范围

已有 513 文件、132 MiB 的同卷 SSD 实验，每格四轮、新进程、只计引擎。关闭校验时，原 Rust → 实验补丁的中位数在 Q（NVMe）为 507 → 181 ms，在 D（SATA SSD）为 525 → 191 ms。开启校验时为 696 → 450 ms 和 715 → 420 ms。另一个仅计 512 次改名的探针，在 Q、D 将逐文件跨目录改名的 375.89、372.62 ms 降到同目录的 49.54、48.97 ms。整任务还改变了预约方式和覆盖标志。这些数值给出了优化空间。完成所有权和元数据保护后的实际收益仍待测。[整任务原始记录](copy-layout-observations.json) · [改名探针原始记录](copy-rename-observations.json) · [夹具与计时边界](../checks/CopyPerf/README.md)

以下沿用上一轮报告提出的建议验收值，Q、D 均为本机样本。在正式候选和原 Rust 中使用同一正常入口、普通用户、相同并发度及策略。Q、D 分别预热常驻进程，每盘、每种负载及校验设置至少做 10 对，交替 A/B、B/A。每轮新目标，停表后独立核验清单、空目录、命名流、时间及属性。主指标为外部提交到回复的墙钟时间，另记引擎时间、文件落到候选或回退的数量、可执行文件哈希和逐轮值。混合任务在两盘、校验开关各组的同轮耗时降幅中位数均须 ≥20%。单个 8 KiB、128 MiB 文件的配对耗时退化中位数不超过 5 ms。若还要取代 C# 默认路径，另与相同进程状态和同语义的 C# 基线比较，各混合组中位耗时最多高 5%。[既有验收建议](rust-rewrite-assessment.md) · [计时与核验脚本](../checks/CopyPerf/Measure.ps1)

现有计时脚本的常驻分支只有一个 Rust 宿主和一个混合宿主。比较两版常驻 Rust 需要让驱动分别启动两个 Rust 可执行文件，或使用能交错配对两者的等价驱动。[常驻分支](../checks/CopyPerf/Measure.ps1#L23)

初次启用仅限通过验收、且运行时能可靠识别的本地 NTFS 同卷 SSD 场景。`GetDriveTypeW == DRIVE_FIXED` 也是当前小文件并发的条件之一，单凭这个值无法分辨 HDD 与 SSD。介质未知、跨卷和远程共享可继续走现有实现。扩大范围前，在已确认的机械盘、跨物理盘及两台主机间真实 SMB 上分别验证语义和收益。SMB 另测断线时的提交结果与清理。已有回环 SMB 记录来自目录扫描。本轮复跑了传输回归、Release 夹具限制检查及共享方式小测，性能数字取自仓库已有记录。[固定磁盘判断](../rust/src/transfer/native.rs) · [GetDriveTypeW 分类](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-getdrivetypew) · [介质识别](../checks/Media/Measure-CopyMedia.ps1) · [回环测试的工作负载](rust-benchmarks.md)
