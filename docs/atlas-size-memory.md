# Atlas 完整包体与内存实验

以下保留 12 月 21 日的第一轮数据。新一轮以本页的 Final 为基线，详见[字形与缩略图内存复测](atlas-rendering-memory.md)。

2026-12-21 · Windows 11 x64 · Ryzen 9 9950X · Rust 1.100.1 MSVC · GPUI 0.3.0 · 100% 缩放

**保留 Rust 和 GPUI，打包单独启用体积优化，计算核心用 O3。** 本地候选 ZIP 为 3.69 MiB，比 1.6.0 小 44.1%。10 万项目录的主进程专用内存从 110.84 降到 97.04 MiB。常见小目录仍占约 83 MiB，图片网格约 118 MiB。这次没有改变桌面功能、图标精度和缓存容量。

## 完整包体

对照包是[正式版本](gpui-migration.md)的 Windows x64 ZIP。候选基于 `fa3df16` 加本轮本地修改，内部版本同为 1.6.0，用 SHA-256 区分。各包均含桌面 EXE、使用说明、MIT 许可、GPUI 依赖声明和 Rust 许可文件。[原始字节数及哈希](../labs/atlas-gpui/measurements/memory-compact.json)在 `builds` 字段下。1 MiB 等于 1,048,576 字节。

| 记录名 | 配置 | EXE MiB | ZIP MiB |
|---|---|---:|---:|
| Baseline | 原版默认 release | 16.55 | 6.60 |
| size-s | 原版代码，s，fat LTO，1 个代码生成单元 | 10.00 | 4.29 |
| Compact | 原版代码，z，fat LTO，1 个代码生成单元 | 9.01 | 3.86 |
| reduced-z | 新目录索引，同上，ZIP 用 SmallestSize | 9.01 | 3.63 |
| lld | 同上，改用 rust-lld 链接桌面 EXE | 9.00 | 3.63 |
| **Final** | **新目录索引，界面与依赖 z，atlas-rust 用 O3，默认链接器** | **9.13** | **3.69** |

解压后五个文件总计从 18.51 降到 11.08 MiB。把同一份 Compact 内容只换 ZIP 压缩级别，4,046,090 字节降到 3,808,813 字节。换链接器仅再省约 1.5 KiB，沿用 MSVC。给核心保留 O3 比全 z 的默认链接器配置多 58,773 字节。具体设置见 [build.ps1](../build.ps1) 和 [package.toml](../labs/atlas-gpui/package.toml)。

这项配置增加了发布构建时间。历史 1.6.0 打包日志中 Cargo 编译用时 69 秒，本次首次在验证目录构建新配置用时 181 秒。另一次复用依赖、重新编译核心与桌面时，本轮 Cargo 耗时 110 秒，含打包共 113 秒。日常运行和单测仍使用原配置。这些是不同时间的单次记录，缓存和后台任务不同，只用于估计等待时间。

## 完整程序实测

三个程序使用同一个 NVMe 上的 16 项和 100,000 项空文件夹具。每个程序、每种场景先预热 1 次，再计 4 轮，每次新进程，每偶数轮倒序，保留系统自然缓存。表中为中位数。浏览时从进程启动到捕获首个文件名，750 ms 后取主进程内存。终端在 Git Bash 就绪后等 750 ms，累加 Atlas、conhost、bash 三个进程。专用内存是进程私有提交，工作集含共享驻留页，二者不能相加。未测显存。

| 场景 | 原版专用 MiB | 仅改编译的 Compact | 候选专用 MiB | 原版 → 候选工作集 MiB |
|---|---:|---:|---:|---:|
| 16 项 | 83.13 | 82.75 | 83.12 | 64.78 → 63.79 |
| 10 万项 | 110.84 | 110.34 | 97.04 | 89.25 → 76.12 |
| 16 项与 Git Bash | 99.90 | 99.87 | 99.68 | 91.18 → 89.82 |
| 10 万项与 Git Bash | 127.71 | 127.59 | 113.20 | 115.94 → 101.63 |

10 万项时原版 110.53–111.10 MiB，候选 96.61–97.19 MiB。小目录中两者的区间重叠。大目录的峰值工作集中位数从 92.14 降到 82.54 MiB。首行出现时间在小目录从 374.3 到 357.0 ms，在大目录从 441.4 到 409.5 ms，大目录范围分别为 412.2–464.4 和 405.2–425.1 ms。样本少且范围重叠，不承诺启动加速。历史测试在不同时间运行，不能用旧表中的毫秒数直接减去本轮读数。

主要变化在[文件条目](../rust/src/desktop/browser.rs)。以原生文件名作为文件操作依据，排序时临时创建连续 UTF-16 缓冲区，保留 Windows 自然排序。类型标签只在显示或按类型排序时生成。[筛选](../labs/atlas-gpui/src/model.rs)首次使用才创建一份连续的小写名称索引，按文件名边界匹配。表中采样时未筛选，因此不能用它估计筛选索引另省了多少。

### 图形、字体与缩略图

独立[图形探针](../labs/atlas-gpui/examples/gpui_memory.rs)在 1240×810 窗口中依次测量，两个渲染模式各预热一次，测量四次。[原始记录](../labs/atlas-gpui/measurements/gpui-memory.csv)按字节保存。默认模式初始化 Application 后为 6.38 MiB，进入启动回调且尚未开窗时为 61.79 MiB。约 55.41 MiB 的增量包含 D3D11 图形设备、事件循环和相关线程，不能全部归为 GPU 分配。空窗稳定后为 72.78 MiB，绘制三组字体后为 79.24 MiB，加 16 行模拟文件后为 79.89 MiB。禁用 DirectComposition 后为 80.06 MiB，保留系统默认路径。

完整应用的网格另测三轮，各组同为 128 项，轮换次序，翻至末页后再等 750 ms。TXT 组与图片组内容相同，仅改扩展名。图标组用 1 个 EXE、63 个 LNK、64 个 URL，本机两版都取得 126 个图标，2 个回退，108 种不同像素摘要。64 张 PNG 和 64 张 JPEG 全部解码成功。这里记录整个进程的读数，包含绘制、解码和分配器开销。

| 网格 | 原版专用 MiB | 候选专用 MiB |
|---|---:|---:|
| TXT | 84.46 | 84.11 |
| Shell 图标 | 106.47 | 106.89 |
| 图片缩略图 | 117.23 | 118.00 |

网格没有出现内存收益。若继续优化，优先测量按实际显示尺寸和 DPI 解码，并比较翻页、回看时的重复解码数与耗时。直接削减缓存可能增加回看延迟。

## MFT 吞吐量与选型

在 [Windows 独立解析库及 Linux 同源实验](../labs/rattle-mft/README.md)中，所有程序都通过 16,484 条合成记录的逐字段检查。Windows 原生解析库与驱动分开编译，六轮覆盖三种配置的全部先后顺序。

| Windows，MiB/s | 默认 O3 | 全 z 加 fat LTO | 核心 O3，驱动 z 加 fat LTO |
|---|---:|---:|---:|
| 普通 FILE | 3,397 | 3,129 | 3,239 |
| 16 段扩展 FILE | 7,287 | 6,091 | 7,326 |

混合配置相对全 z 的分段记录快 20.3%。相对默认 O3，普通记录低 4.65%，分段高 0.54%，两组区间均有重叠。此处测试独立解析库，未在完整程序内做管理员整卷读盘、构树或文件复制吞吐量测试。

在 WSL2 内，两边均使用相同的 UTF-16 文件名适配。Rattle 对普通记录的吞吐量是 Rust musl 的 4.47 倍，分段记录为 1.10 倍，采样 RSS 相差不到 0.12 MiB。Rattle 使用未证明模式，实验未接入桌面。这组结果不足以预测 Windows 整卷耗时或完整 GUI 的内存。

## 验证与复测

从独立目录解压的候选 ZIP 通过 13 组[真实窗口验收](../checks/Verification.ps1)和[十万项回归](../checks/ModernUIBench/LargeDirectory.ps1)，包括筛选、翻页、空间分析与返回。文件操作使用测试夹具和隔离剪贴板。候选没有更新 GitHub、已安装程序或 Win+E 绑定。

按[同机复测说明](../checks/ModernUIBench/README.md)准备两个解压程序，用 CompareGpui.ps1 和 AssetMemory.ps1 复跑。图形探针输出单进程的八个阶段。默认不设 `GPUI_DISABLE_DIRECT_COMPOSITION`，对照组只在探针子进程设置为 1。

```powershell
./build.ps1 -OutputDirectory artifacts/candidate
cargo run --release --locked --manifest-path labs/atlas-gpui/Cargo.toml --example gpui_memory
./checks/ModernUIBench/Summarize.ps1 labs/atlas-gpui/measurements/desktop-compact.json
```

[浏览逐轮数据](../labs/atlas-gpui/measurements/desktop-compact.json) · [终端进程树、网格与包体](../labs/atlas-gpui/measurements/memory-compact.json) · [MFT 逐轮数据与命令](../labs/rattle-mft/README.md)
