# Atlas 1.3.1 为什么沿用 C#，Rust 实测改变了哪些判断

Atlas 首版选择 C# 和 WPF，是为了让用户在一个窗口里浏览文件、把选区送进传输队列，再从空间分析结果跳回原目录。WPF 能在同一进程共享选区和进度，扫描器、复制引擎又可独立替换。1.3.1 的项目文件仍启用 WPF，目标是 `net10.0-windows`。架构决策记录的是这组集成需求，没有记载三种语言的速度竞赛。[首版需求](spec.md) · [架构决策](adr/0001-windows-app.md) · [1.3.1 项目文件](../src/Atlas/Atlas.csproj)

## 初次选型有哪些依据

DriveVisualizer 的 C# 扫描和树图布局模块可以单独编译，Atlas 实际引入了其中的 Win32 枚举和矩形布局代码，随程序分发 MIT 许可。另一条路线是复用 Explorer++ 的 C++ 浏览器，它的导航涉及 Shell 对象、原生窗口和 C++ 协程。即使用同一种语言也有取舍，Files 的 C# 枚举器就依赖其图标、缓存和设置服务。由此可以推断，沿用 WPF 并挑选依赖较少的模块，可以减少首版移植工作。原始选型资料没有同范围 Rust 或 C++ 实现的工期估算，也没有 Atlas C++ 版的对照计时。[浏览候选源码对照](research-browser.md) · [扫描候选与实际接入](research-scan.md) · [第三方许可](../THIRD-PARTY-NOTICES.txt)

C# 版已经直接调用 Windows 接口。1.3.1 用 `NtQueryDirectoryFile` 批量枚举目录，用 `CopyFileExW` 复制文件。在一次预热后的 Q 盘对照中，两版 C# 扫描器都生成了目录树和前 100 名大文件，调整批处理与内存使用后，累计托管分配从 1,121.40 MiB 降至 378.72 MiB。这给当时保留宿主、单独改进扫描器提供了一个具体例子。[目录读取源码](../src/Atlas/Scan/DirectoryReader.cs) · [复制源码](../src/Atlas/Transfer/NativeTransfer.cs) · [1.3.1 引擎实测](directory-scan-1.3.1.md)

## 两版桌面实测提供了哪些新证据

2026 年 12 月 2 日的测试分别启动 WPF 正式版和 Rust / Win32 候选版，并用两版产品代码比较浏览、扫描和安全复制。下表均为同一台 Windows x64 主机交错测试六对后的中位数。Q 为 Samsung 980 SSD 上的 Storage Spaces 卷，D 为直连 SATA 的 HP S700 SSD。[候选范围](rust-edition.md) · [基准方法与设备](rust-benchmarks.md)

| 用户操作与计时终点 | C# 1.3.1 | Rust 候选版 |
| --- | ---: | ---: |
| 启动至可读到首行文件名，16 文件目录，预热后开新进程 | 826.47 ms | 147.16 ms |
| Q 盘浏览 8,192 项，枚举及默认名称排序完成 | 73.44 ms | 4.96 ms |
| Q 盘扫描固定树，44,544 个文件，含排序和排行 | 36.28 ms | 10.05 ms |
| Q 盘安全复制 513 个文件、132 MiB，关闭内置校验 | 205.00 ms | 518.10 ms |
| 同一批文件，开启内置 SHA-256 校验 | 487.74 ms | 666.79 ms |
| 管理员 MFT 扫描 Q 盘，清理待机缓存后 | 6.554 s | 5.490 s |
| 普通权限整卷扫描，Q 盘立即复扫 | 15.194 s | 16.467 s |
| 普通权限整卷扫描，D 盘立即复扫 | 0.818 s | 0.612 s |

首行来自外部 UI Automation 观察，其余各行计产品引擎耗时。浏览、固定树扫描和复制均从当时的候选 ZIP 中提取基准程序执行，压缩包 SHA-256 为 `6883FE7C65DEC4A7ACFD6DF708684BE26FA104C48720E22B8410B7284AC64B38`。固定树的完整摘要、前 100 名排行以及复制后的内容和目录结构均有独立核对。Q 盘清理待机缓存后的六对整卷扫描，两版各快三次。两版都调用 Windows 目录和复制接口，但窗口控件、首次调用开销、并发调度和暂存文件处理有差异，这些测量无法单独估算语言本身的贡献。[桌面启动观测](rust-startup.md) · [管理员 MFT](rust-mft-benchmarks.md) · [夹具原始结果](rust-fixture-raw.json) · [排行核对](rust-ranking-check.json) · [整卷原始结果](rust-volume-raw.json) · [Rust 目录读取](../rust/src/scan/native.rs) · [Rust 复制实现](../rust/src/transfer/native.rs)

如果目标是让预热后启动的小目录更早出现可读文件，现有证据支持 Rust / Win32 版本。如果主要负载是这批混合文件的安全复制，两块 SSD 上都是 C# 版用时更短。整卷扫描还要看目录分布、设备和缓存状态。初版采用 C# 的集成理由依然成立，后续是否替换某个模块，已经可以按具体操作和实测结果决定。[桌面启动结果](rust-startup.md) · [两盘逐项对照](rust-benchmarks.md)
