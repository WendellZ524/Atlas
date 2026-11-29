# 复制引擎源码比较

考察场景是把浏览器中选中的文件或目录复制到另一个位置。用户需要在复制时继续浏览，并能分辨哪些文件已完成、被跳过或出错。

## 取回的源码

| 本地检出目录 | 固定提交 | 源码与许可 |
| --- | --- | --- |
| `research/upstream/FastCopy` | `72655443c775af09a69cc2fd2aa6a602b4d987c9` | `doc/readme_eng.txt` 标明 3.63、GPLv3 及第三方组件。该快照发布于 2019 年。[作者仓库快照](https://github.com/shirouzu/FastCopy/tree/72655443c775af09a69cc2fd2aa6a602b4d987c9) |
| `research/upstream/Ultracopier` | `0767c794ea57598cf6eb5cb4e8452914eaa242c9` | 稀疏检出包含根文件、插件接口、Ultracopier-Spec 引擎。`COPYING` 附 GPLv3。[项目快照](https://github.com/alphaonex86/Ultracopier/tree/0767c794ea57598cf6eb5cb4e8452914eaa242c9) |

在对应目录执行 `git rev-parse HEAD` 可核对提交。源码考察与产品实现分别存放。以下比较记录源代码结构及 API 特性，吞吐量须在相同介质和样本上测量。

## 模块比较

| 候选 | 数据传输 | 任务控制、校验与集成成本 |
| --- | --- | --- |
| FastCopy 3.63 | `src/fastcopy.h` 持有读、写、源摘要、目标摘要线程，`src/fastcopy.cpp` 管理引擎生命周期。读写缓冲和校验管线可分别优化。 | `Start`、`Suspend`、`Resume`、`Aborting` 提供控制点。嵌入 .NET 桌面应用需要维护原生构建、ABI 边界和 GPLv3 分发安排。[核心头文件](https://github.com/shirouzu/FastCopy/blob/72655443c775af09a69cc2fd2aa6a602b4d987c9/src/fastcopy.h) |
| Ultracopier | `plugins/CopyEngine/Ultracopier-Spec` 将传输线程、异步读写及进度定时器放在引擎内。 | `interface/PluginInterface_CopyEngine.h` 分别定义暂停、恢复、按条目跳过和整体取消。UI 由累计字节数算速度。插件管理冲突。整合需 Qt 信号及插件宿主，适合参考任务模型。[插件接口](https://github.com/alphaonex86/Ultracopier/blob/0767c794ea57598cf6eb5cb4e8452914eaa242c9/interface/PluginInterface_CopyEngine.h) |
| Windows CopyFileExW | 从路径复制单个文件，通过回调通知字节进度，支持取消。Windows 负责复制文件属性和多个数据流。 | 可在后台任务里调用，主窗口通过受节流的快照显示进度。应用负责目录遍历、命名冲突、校验及提交。使用 `COPY_FILE_FAIL_IF_EXISTS` 可保护暂存路径。[系统接口](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-copyfileexw) |
| Windows Robocopy | `/MT` 支持多线程，`/Z` 提供可重启的传输，`/E` 包含空目录。 | 作为比较基线容易运行。集成交互式冲突与逐条进度需要适配控制台输出和专用退出码。[命令参考](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/robocopy) |

## 建议与验收方法

优先复用 CopyFileExW。Atlas 可以集中优化用户可感知的环节，例如在后台复制、降低 UI 刷新频率、提供默认跳过冲突以及在覆盖前完成校验。覆盖时先写入目标目录的唯一暂存文件，成功后再改名提交。失败和取消均应保留旧目标并标明已完成项目。SHA-256 校验应写明涵盖的数据流和额外读盘成本。

在独立测试目录中准备一个大文件、一批小文件、空目录、重名文件、不能读取的文件和目录连接。验证已复制文件的字节及目的地布局，检查取消后源和原有目标均完整，并验证再次运行的结果。性能报告应保留硬件环境、冷热缓存、文件数量和总字节数，区分复制时间与校验时间。同一批样本可交替用 Robocopy 和 Atlas 执行，以减少顺序效应。

## 本机验证与性能记录

在 Windows 11 专业版 x64（10.0.26200）运行 Release 引擎，来源和各个空目标都位于致态 TiPlus7100s 2 TB NVMe 的 C 盘 NTFS 分区。测试生成 1 个 128 MiB 文件及分布在 8 个目录中的 512 个 8 KiB 文件，共 132 MiB。两种引擎均关闭内容校验，使用系统缓存。新建数据后连续测试，缓存未清空。Atlas 计时包含枚举、路径保护、原生复制和逐文件提交，Robocopy 包含进程启动，参数为 `/E /MT:8 /R:0 /W:0 /NJH /NJS /NFL /NDL /NP`。每轮核对输出数量和总字节数。

| 顺序 | 引擎 | 整批耗时 |
| --- | --- | ---: |
| 1 | Atlas | 512 ms |
| 2 | Robocopy | 182 ms |
| 3 | Robocopy | 175 ms |
| 4 | Atlas | 460 ms |

上表是优化前的串行引擎。针对小文件的暂存与提交开销，Atlas 现在对本地固定磁盘上同一来源和目标目录中的小文件启用有界并发。成组条件是连续至少 8 个普通文件，单个不超过 1 MiB，目标名在组内唯一。大文件、目录、短名称疑似别名和跨目录切换形成顺序边界。每个文件各自暂存、校验和提交。整组复用固定的祖先目录句柄，所有工作线程共享约 100 ms 的进度刷新间隔。

优化后让同一个 Release 程序按交错顺序复跑四种设置，每次写入全新目录。下列是最终一组的完整采样。Atlas 的串行、四并发、八并发共用一份实现，只调整同级小文件的并发上限。

| 设置 | 耗时样本（ms） | 中位数 |
| --- | --- | ---: |
| Atlas 串行 | 542、661、651 | 651 ms |
| Atlas 四并发 | 431、477、429 | 431 ms |
| Atlas 八并发 | 436、533、589 | 533 ms |
| Robocopy /MT:8 | 196、224、211 | 211 ms |

本组四并发的中位耗时比同版串行减少约 34%。上一组交错复测分别为 397 ms 与 493 ms，减少约 19%。因此默认启用四并发。两组样本中 Robocopy 的整批耗时均更短。机械盘、网络和跨卷性能仍需各自实测。

在 Atlas 根目录可运行 `dotnet run -c Release --project checks/Transfer/TransferChecks.csproj -- --benchmark`。前置回归检查覆盖 Unicode 名称、空目录、NTFS 附加数据流、同名冲突、部分失败、路径重叠、目录连接与传输中取消。并发检查验证跨批同名时的提交顺序、单个文件被占用时其余文件继续，以及观察到多个活动暂存文件后取消可保留原有或完整提交的内容。SHA-256 读取源和目标的主数据流。任务页按原生复制实际经过的时间和字节计算传输速率，多个工作线程重叠的用时只计一次。校验期间单独显示校验状态。
