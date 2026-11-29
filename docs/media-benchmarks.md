# 按物理磁盘比较 Robocopy 与 FastCopy

测量 Windows 11 专业版 x64（10.0.26200）上一次命令行复制所用的时间。每次复制的来源和目标位于同一分区。测试日期为 2026-11-28。

## 结果

六项已测组合中，Robocopy 的中位完成时间均更短。数值单位为毫秒，每格对应四次计时任务的中位数。C → C 使用先前已完成的相同程序版本、样本布局、参数、热身、交错顺序和校验方法。D → D 使用随附脚本在真实 SATA SSD 上完成。

| 来源 → 目标 | 样本 | Robocopy /MT:8 | FastCopy | FastCopy / Robocopy 耗时比 |
|---|---|---:|---:|---:|
| C → C，NVMe SSD | 132 MiB 混合 | 190.46 | 856.31 | 4.50 |
| C → C，NVMe SSD | 3,072 个小文件 | 966.85 | 1,265.41 | 1.31 |
| C → C，NVMe SSD | 单个 512 MiB | 202.15 | 734.52 | 3.63 |
| D → D，SATA SSD | 132 MiB 混合 | 374.14 | 1,225.99 | 3.28 |
| D → D，SATA SSD | 3,072 个小文件 | 548.70 | 1,609.48 | 2.93 |
| D → D，SATA SSD | 单个 512 MiB | 1,230.02 | 3,467.18 | 2.82 |
| HDD（总线按实物记录） | 三种样本 | 待测 | 待测 | — |

D 上的 24 次正式测试与 6 次热身均通过独立核对，Robocopy 全部退出 1（已复制文件），FastCopy 全部退出 0。数据及临时程序目录清理通过。同组的单次结果也有明显差异，例如 D 上的 512 MiB 任务，Robocopy 四轮为 1,348.87、188.53、1,111.16、1,351.86 ms。FastCopy 四轮为 2,606.21、3,537.37、3,396.99、11,261.34 ms。进程退出就停止计时，包含启动成本，Windows 回写和设备缓存会影响这一指标。用它表示用户等待时间。比较长期介质吞吐量需要额外的持续写入和刷盘测量。[D 盘全部原始读数及校验](media-sata-raw.json) · [C 盘全部原始读数及空目录对照](robocopy-vs-fastcopy.md)

## 物理设备核对

从盘符经 `Get-Partition` 定位磁盘编号，通过 `Get-Disk` 读取总线和型号，再与 `Get-PhysicalDisk` 的介质类型核对。表中余量为测前的可用 GiB。

| 盘符 | 磁盘 / 分区 | 设备与总线 | 介质、文件系统、余量 | 本次范围 |
|---|---|---|---|---|
| C | 1 / 3 | 致态 TiPlus7100s 2 TB，NVMe | SSD，NTFS，1073.8 | 使用相同方法和版本的[已验证四轮数据](robocopy-vs-fastcopy.md) |
| D | 0 / 1 | HP SSD S700 1 TB，直连 SATA | SSD，NTFS，643.0 | 新测 D → D |
| X、Y | 4 / 2、5 / 2 | 两个 USB 设备实例，均报告 Fanxiang S100Pro 2 TB | SSD，分别为 NTFS、exFAT，635.9、1366.9 | 总线均为 USB |
| I | 6 / 2 | ASMT 2115 USB 桥，内接 Intel D3-S4510 1.92 TB SATA SSD | ATA 确认 SSD，exFAT，1740.3 | 外部总线 USB |
| Q | 3 / 2 | Storage Spaces Simple，物理成员为 Samsung SSD 980 500 GB | NVMe SSD 上的虚拟 NTFS 卷，180.6 | 虚拟卷 |
| E | 无可用数据分区 | 可移动设备 | 容量 0 | 无介质 |

表中已挂载的数据分区均报告在线且可写，C 和 D 已通过创建、写入、读取及清理测试目录验证。Windows 对 I 的常规介质字段为 Unspecified，寻道惩罚查询返回错误 1（不支持该功能）。随后通过普通权限的只读 SCSI/ATA 透传向盘芯发出 IDENTIFY，读到型号 `INTEL SSDSC2KB019T8` 及 ATA 第 217 字值 1（非旋转介质）。Intel 的型号表确认它是 D3-S4510 系列 1.92 TB SATA SSD。主机以 USB 总线访问这块盘。当前挂载的数据卷中没有机械硬盘，因此其成绩留空。[Intel 产品型号表](https://cdrdv2-public.intel.com/798568/PCN118770-00.pdf)

## 比较方法

比较系统自带 Robocopy 10.0.26100.9949 和本机 FastCopy 5.11.3 的 `fcp.exe`。FastCopy 的临时程序与安装文件的 SHA-256 相同，使用独立 ini。两个程序均从系统盘启动。以下命令中目标路径指向新建的空目录，目标末尾无反斜线。

```text
robocopy.exe SOURCE DEST /E /MT:8 /R:0 /W:0 /NJH /NJS /NFL /NDL /NP
fcp.exe /ini=atlas-bench.ini /cmd=diff /verify=FALSE /no_ui /balloon=FALSE /log=FALSE /filelog=FALSE /postproc=FALSE SOURCE /to=DEST
```

每个样本使用固定随机种子 1729 及中文名称。混合组含一个 128 MiB 文件和八个目录中的 512 个 8 KiB 文件，共 132 MiB。小文件组含 48 个目录中的 3,072 个 4 KiB 文件及一个空目录，共 12 MiB。大文件组为一个 512 MiB 文件。

在热身前读取源数据计算 SHA-256。每组每工具各热身一次，正式测量各四次。混合和大文件组顺序为 F R R F R F F R，小文件组交换两者的位置。F 为 FastCopy，R 为 Robocopy。使用各工具的默认 I/O 策略，系统缓存保留。计时从启动进程开始，到进程退出为止。每轮在计时外独立验证全部相对目录、文件名、长度和文件 SHA-256。各次目标保持独立直到本次测试清理。报告以四次耗时的中位数计。

## 复现及补测机械硬盘

使用 Windows PowerShell 5.1 或 PowerShell 7，在 Atlas 根目录执行。默认在指定驱动器创建唯一临时目录。如盘符根目录无写权限，可用 `-FixtureParent` 指定该卷内现有的可写目录。`-ReportPath` 须是一个新文件，输出包含介质与总线、每次预热和计时的毫秒数、退出码、校验和清理结果。

```powershell
.\checks\Media\Measure-CopyMedia.ps1 -Volume D -ReportPath .\sata-run.json
.\checks\Media\Measure-CopyMedia.ps1 -DetectMedium HDD -ReportPath .\hdd-run.json
```

`-DetectMedium HDD` 会自动查找已挂载且可写的机械盘卷。恰好匹配一个时开始测试。没有匹配时显示已识别的介质，匹配多个时列出盘符、型号、总线、证据来源和物理磁盘号，供选择。后两种情况仅查询设备，均不生成测试文件或报告。加 `-ListOnly` 可只查看选盘结果。脚本匹配分区的磁盘号与物理设备号，并交叉核对型号、大小和总线。即使两个 USB 设备返回相同的 UniqueId，也可按各自设备号区分。

默认读取 Windows Storage 的介质信息。遇到待识别卷且存在项目发布的 Atlas 1.1 或更新版本时，脚本调用 `Atlas.exe --disk-info` 获取与“磁盘信息”页面一致的只读识别结果。盘符、磁盘号、分区、总线、设备及卷容量一致时才采纳 ATA IDENTIFY 的正面证据。单独携带脚本和 C# 测试辅助文件也可使用 Windows Storage 自动选盘，或用 `-AtlasPath` 指向另一份 Atlas 1.1+ 可执行文件。

用发布的 Atlas 1.1.0 实测，自动寻找 HDD 返回零个匹配，寻找 SSD 列出 C、D、I、X、Y 五个可测卷。I 的型号与证据列分别显示 `INTEL SSDSC2KB019T8` 和 `ATA IDENTIFY`。两种自动查询均在开始复制前返回，指定的报告路径没有生成文件。显式选择 I 并将介质声明为 HDD 时，脚本检测到与硬件证据冲突并结束。

脚本在运行前核对分区、可用空间、分配单元、文件系统路径与可写标志。NTFS 采用 4 KiB 分配单元时，完整夹具约占 7.1 GiB，另预留 2 GiB。测试后按 GUID、所有权标记和实际路径核对临时目录，并在清理前检查其下条目均无重解析点。指定另一个已安装的命令行程序可加 `-FcpPath`。

若在另一台机器上已根据实物或厂商型号确认是机械盘，但 USB 桥未上报介质类型，可在命令中加入 `-DeclaredMedium HDD` 并换成实际盘符。JSON 分别记录 Windows 上报的介质、总线和用户声明。经 USB 桥连接的 HDD 应标为 USB 接入的机械盘。对直连 SATA HDD 的结论应来自总线为 SATA 或有独立控制器映射证据的测量。
