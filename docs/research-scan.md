# 磁盘分析模块选型

用户从正在浏览的目录或卷开始扫描，需要知道哪个子目录或文件占得最多，能逐层定位，并回到同一文件管理器操作。WizTree 提供大小树、矩形树图和大文件列表；其 NTFS 整卷速度来自直接读取 MFT。目录枚举和 MFT 的速度应分别测量。[WizTree 官方说明](https://diskanalyzer.com/about)

## 已取回的上游

两个浅克隆位于 `research/upstream/`。在各目录运行 `git rev-parse HEAD` 可核对版本。

| 模块 | DriveVisualizer | DiskUsage |
| --- | --- | --- |
| 本地目录及固定提交 | `drivevisualizer` · `41ae1417320d912acf467d3f6febce152638ee45` | `diskusage` · `48f2901a6282bbed77b7964ace21a498c82e1f51` |
| 许可 | MIT，guscatalano | MIT，Bill Menees |
| 枚举 | `DriveVisualizer.Core/Scanning/ParallelScanner.cs` 用 channel 分发目录。一次 Win32 枚举取回名称、大小和属性。目录重解析点单独计数。 | `src/DiskUsage/DirectoryData.cs` 用 DirectoryInfo 读取子项，由 BackgroundWorker 驱动，错误也建成节点。 |
| 汇总模型 | `FsNode.cs` 保存名称、父引用、子数组，目录完成时沿父链汇总。仅在需要定位时拼路径。 | DirectoryData 同时保存路径、统计值和树图控件的 Node，刷新支持局部重新计算。 |
| 树图 | `Treemap/TreemapLayout.cs` 输入降序大小树和可用宽高，输出矩形与节点的对应关系。亚像素项目聚合，依赖 .NET 自带的 RectangleF。 | `DiskUsage.csproj` 引用 TreemapControl 1.0.2。模型直接持有可视对象，整体迁移需要连同 WinForms 和相关包适配。 |
| 集成成本 | Core 目标为 net10.0，无额外 NuGet 包，可选取扫描、节点、统计、布局及互操作源码，附 MIT 文本。 | 已有桌面工具，适合参考局部刷新和错误提示。提取图形计算需先拆开控件依赖。 |

固定版本的源文件可在线对照。[DriveVisualizer.Core](https://github.com/guscatalano/DriveVisualizer/tree/41ae1417320d912acf467d3f6febce152638ee45/DriveVisualizer.Core) · [DiskUsage](https://github.com/menees/DiskUsage/tree/48f2901a6282bbed77b7964ace21a498c82e1f51/src/DiskUsage)

已在本机 Windows 用 .NET SDK 10.0.201 编译并运行 DriveVisualizer.Harness，扫描上述 DiskUsage 版本的 `src`。得到 34 个文件、4 个目录、逻辑大小 186.1 KiB；PowerShell 独立枚举得到 34 个文件、4 个目录、190,534 字节。样本只用于核对计数与汇总。

## 建议与优化位置

优先选 DriveVisualizer 的布局和目录枚举。树图只绘制当前层，回到上层时复用已完成的统计；大目录可将较小项聚成一块，完整排序仍由可滚动的表格承载。限制枚举并行度，将读盘和树图绘制分开，避免扫描与复制并行时占满工作线程。

扫描按路径累计逻辑长度。一个文件的多个硬链接会分别出现。上游 AllocatedSize 将普通文件按簇取整，特殊文件再读压缩大小，这个值应标成估算。按卷统计的硬链接去重、NTFS 驻留文件以及文件系统元数据都会影响它与卷实际已用空间的差异。

上游在进入每个目录前检查取消，扫描单个超宽目录时需要把检查移进枚举循环。`FindFirstFileExW` 和 `FindNextFileW` 的错误应区分空目录、正常结束和无法读取，结果应标注跳过数量；入口自身是目录链接时也应执行链接策略。限制消息刷新频率，取消后显示部分结果或明确的取消状态。以受控目录的精确字节数、面积比例、循环链接和取消响应验证，再记录真实工作负载的用时。

## 初版接入结果

Atlas 随程序分发上游 MIT 许可，选入 Win32 枚举和矩形布局代码，并改为最多 4 个目录工作线程、逐条取消检查、按逻辑字节汇总、只绘制当前层。每层最多 48 个图块，剩余项的面积归入“其他项目”，完整目录表可滚动查看。最大文件排行在后台维护前 100 项。扫描同时跳过根目录和子项中的重解析点，读取失败会保留可读结果并显示计数。

在本机 Windows NTFS 的临时目录中运行 `dotnet run -c Release --project checks/Scan/ScanChecks.csproj`。一次已生成数据的样本含 1,538 个文件目录项、48 个普通子目录、123,762 字节逻辑大小。`.NET Directory.EnumerateFiles` 加逐项 `FileInfo.Length` 求和用时 29.0 毫秒；随后加入一个回指根的目录联接，Atlas 枚举、汇总、排序、生成前 100 排行共用时 3.2 毫秒。计时排除造数、Junction 创建和 UI 渲染。缓存、枚举顺序和磁盘类型会影响结果。测试另行验证硬链接、拒绝读取、空目录、取消、图块面积、WPF 下钻和定位。

1.2 的对照改用同一台机器上的旧版 Atlas、两个物理 SSD，以及普通账户下的真实整卷扫描。各样本的结果、权限和计时范围见[扫描性能实测](scan-performance.md)。

评估整卷 MFT 路径时，也核对了 MIT 许可的 Disk Atlas。其 C# 扫描器按块读取本地 NTFS 主文件表，记录解析器为一条文件记录选择一个名称和一个父目录。Atlas 当前会计入同一文件的多个硬链接路径。直接替换会漏掉其他入口，并改变目录统计。1.2 继续优化按目录枚举的路径。[上游整卷读取器](https://github.com/szabolevi98/disk-atlas/blob/5816537e2baf5a360a79e7ade31941b09de27880/src/DiskAtlas/Ntfs/MftScanner.cs) · [上游文件记录解析](https://github.com/szabolevi98/disk-atlas/blob/5816537e2baf5a360a79e7ade31941b09de27880/src/DiskAtlas/Ntfs/FileRecord.cs)
