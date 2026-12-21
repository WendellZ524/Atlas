# Atlas MFT 解析实验

**建议给解析核心保留 O3。** 在模拟发布结构的 Windows 独立库实验中，解析器使用 O3、主程序使用 z 和 fat LTO，相比全局 z，16 段扩展记录的吞吐量中位数提升约 20%。普通文件场景比默认 O3 低约 5%。实际发布程序另有跨模块内联、磁盘读取和构树开销，仍要测最终产物。

本实验仅生成内存中的 NTFS 3.1 FILE 测试记录。在 2026-12-21 的 Ryzen 9 9950X 上测量，不开卷、不提权、不接入正式程序。各表以 MiB/s 计，列出同一组测试的中位数和最小至最大值。处理量按 1,024 字节的记录数统计，不代表磁盘带宽。不同表使用不同的编译或运行条件，请只在表内比较。

## Windows 发布参数

以下三组均用 Rust 1.100.1 Windows MSVC x64 将[正式解析模块](../../rust/src/mft/record.rs)与[驱动](driver.rs)编译成独立程序。使用 Windows 原生 `OsString`，保留默认 panic 策略。每组先预热一次，然后轮流执行三种编译结果，六轮遍历全部六种先后排列。测试同时段后台可能有另一个 Rust 构建，数值包含系统波动。

### 按模块选择优化级别

为接近正式构建结构，先把 `record.rs` 编译成单独的 Rust 库（rlib），再由驱动链接该库。只把解析接口的 `pub(super)` 改为 `pub` 以便外部使用，保留解析逻辑、Windows 字符串及原始输入。每种配置都重新编译库，嵌入 LLVM bitcode，使用以下优化选项。原始 JSON 中的 `options` 是主程序参数，库的参数见 [Windows.ps1](Windows.ps1) 中的 `$coreOpts`。

| [独立库组](windows-mixed.json) | 普通 FILE | 16 段扩展 FILE |
| --- | ---: | ---: |
| 库及主程序均默认 O3 | 3,397（3,323–3,545） | 7,287（7,145–7,564） |
| 库 O3，主程序 z，fat LTO，各 1 CGU | 3,239（3,038–3,486） | 7,326（6,146–7,502） |
| 库及主程序均 z，fat LTO，各 1 CGU | 3,129（2,956–3,219） | 6,091（5,647–6,466） |

混合版处理扩展记录的中位数比全 z 高 20.3%，六轮均领先。与默认 O3 相比，扩展记录中位数高 0.54%，普通文件中位数低 4.65%，两个场景各自的波动区间均有重叠。保留第五轮的低值，没有证据保证混合方案不会降低性能。

### 单个可执行文件的参数对照

另两组直接把模块与驱动一起编译。两者都包含驱动的滚动校验成本，结果对优化器处理校验代码的方式也敏感。

| [体积优化组](windows-profiles.json) | 普通 FILE | 16 段扩展 FILE |
| --- | ---: | ---: |
| O3 默认 | 3,285（2,919–3,543） | 7,410（7,157–7,663） |
| s，fat LTO，1 CGU | 3,506（3,053–3,582） | 6,709（6,270–7,274） |
| z，fat LTO，1 CGU | 3,126（2,986–3,233） | 5,812（5,439–6,231） |

普通文件场景的范围重叠。在扩展记录场景，两种压缩配置每轮都低于同轮默认 O3。此组同时调整了优化级别、链接时优化与代码生成单元数量，无法单独归因给某个选项。

| [保持 O3 组](windows-core.json) | 普通 FILE | 16 段扩展 FILE |
| --- | ---: | ---: |
| O3 默认 | 3,276（3,117–3,647） | 7,071（6,910–7,569） |
| O3，fat LTO，1 CGU | 3,815（3,553–4,053） | 7,972（7,770–8,307） |
| O3，thin LTO，1 CGU | 3,828（3,664–4,224） | 8,095（7,511–8,405） |

保持 O3 后，两种 LTO 配置在两个负载的六轮中均高于同轮默认 O3。fat 和 thin 的差距落在各自波动范围内。正式程序采用跨 crate 的 LTO 时，单个包的参数与最终机器码性能仍需分别核对。

## Rust 与 Rattle

WSL2 Ubuntu 24.04 x86-64，共用同一份生成的 Rust 源文件，直接包含 `record.rs` 的解析函数、变长整数和 runlist 处理。Linux 缺少 Windows 的 `OsString::from_wide`，两边均将该处替换为复制原始 UTF-16 码元到 `Vec<u16>`，保留一份有所有权的文件名。其余生产解析代码按原样引入。Rust 使用 1.100.1 musl、O3、panic=abort。Rattle 使用 3237c1496 的 Rust 方言、O3、`--no-fallback` 和 `--unproved`，**没有对 MFT 解析器作形式证明**。

| [Linux 同源组](measurements.json) | Rust | Rattle | Rattle / Rust |
| --- | ---: | ---: | ---: |
| 普通 FILE | 3,199（2,999–3,332） | 14,309（13,395–14,723） | 4.47 |
| 16 段扩展 FILE | 6,932（6,413–7,570） | 7,598（7,187–7,955） | 1.10 |
| 普通 FILE 采样 RSS | 8.51 MiB | 8.43 MiB | |
| 16 段扩展 FILE 采样 RSS | 8.55 MiB | 8.44 MiB | |
| 去符号实验程序 | 456,256 字节 | 215,976 字节 | |

两种实现都持有 8.125 MiB 的夹具。另跑三次，每 5 ms 读取一次进程的 `/proc/<pid>/smaps_rollup`，表中为三个采样最大值的中位数。采样可能漏掉瞬时峰值。原始记录还保留 GNU time 报告的最大 RSS，粒度较粗。这些结果不含编译器、图形界面和文件树。

普通 FILE 上的差距值得追踪。不同标准库、分配器和文件名表示都可能影响性能。两种实现的分段负载区间重叠，不能用前一负载的倍率预测整卷扫描。

## Windows 文件名转换对照

[Windows 适配组](windows.json)采用 O3、panic=abort，热身后交替测 8 轮，分离 Windows 文件名处理对可比性的影响。

| Windows Rust | 普通 FILE | 16 段扩展 FILE |
| --- | ---: | ---: |
| 原生 OsString（native） | 3,660（3,498–3,857） | 7,797（7,355–8,140） |
| 使用 Linux 对照的 UTF-16 向量（main） | 5,553（5,134–5,963） | 7,662（7,162–8,052） |

同一 MSVC 编译器只改变文件名表示和读取方式，普通文件吞吐量就相差 52%。原生路径在校验时还会把 `OsString` 转回 UTF-16，因此这个差值不等于改写生产存储结构的收益。可进一步测量延后构造文件名、减少临时分配对完整 Windows 扫描的作用。

## 校验与计时

[夹具生成器](fixtures.py)独立构造每一行预期结果，并写入合成 FILE 记录及单独的槽号与卷簇数。各组可执行程序都先通过全部 **16,484** 行逐字段比对。校验完整记录引用、基记录、目录和重解析点标记、逻辑大小、DOS 短名标志、父引用、文件名的每个 UTF-16 码元、每个区段的 VCN、LCN 和长度，以及解析失败时的错误文本和已生成的区段。

- 8,192 条普通 FILE 涵盖驻留和非驻留长度、目录、重解析点、中文、代理对、DOS 短名及多文件名。
- 8,192 条扩展 FILE 各有 16 个区段，交替使用正负偏移，共 131,072 个区段。
- 100 条边界样本中 66 条接受、2 条跳过、32 条拒绝。覆盖 64 种长度与偏移字段宽度组合、接近整数上限、扇区尾不一致、非法名称、重复数据、截断、缺失终止符及越界。边界样本不计入吞吐量。生成器只构造被解析字段，不能用作真实文件系统镜像。

每轮每种程序启动一个新进程。测试驱动先将输入全部读入内存，再以 `Instant` 计时，单线程重复 256 遍，共 2,097,152 条、2 GiB 逻辑输入。每次解析前复制 1 KiB 原记录，避免上一遍扇区尾修复污染下一遍输入。计时包括复制、解析、释放及逐项校验，不含启动、预读和输出。驱动用 `black_box` 保留结果，并滚动累加每个文件名码元和区段字段。所有计时轮都核对记录数、名称数、区段数与预期滚动值。输入已在内存，保留自然缓存。各 JSON 数组首轮为预热，Linux 组再测 8 轮。

## 复现

Windows 使用 PowerShell 7.2 以上版本、Rust MSVC 工具链与 WSL Ubuntu-24.04 内的 Python 3。进入 Atlas 仓库根目录。每次执行 [Windows.ps1](Windows.ps1) 都会在 `.scratch/mft-match` 生成独立夹具和二进制。

```powershell
./labs/rattle-mft/Windows.ps1 -Check
./labs/rattle-mft/Windows.ps1 -Mixed -Output .scratch/mft-match/mixed.json
./labs/rattle-mft/Windows.ps1 -Profiles -Output .scratch/mft-match/profiles.json
./labs/rattle-mft/Windows.ps1 -Core -Output .scratch/mft-match/core.json
./labs/rattle-mft/Windows.ps1 -Output .scratch/mft-match/adapter.json
```

Linux 在仓库根目录运行 [bench.py](bench.py)。准备带有 x86_64-unknown-linux-musl 标准库和 rust-lld 的 Rust 工具链、GNU time、strip 和可用的 [Rattle 源码及编译器](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/README.md)。脚本只向编译器提供自生成的受控数据。未证明的实验程序不可用于外部磁盘数据。

```bash
lab="$HOME/atlas-lab-3237c"
export RATTLE_ROOT="$lab/rattle-3237c1496bb7566637d2bacf51c67d8c984d4e56/proof"
export RUSTC="$lab/measure/tc/bin/rustc"
python3 labs/rattle-mft/bench.py --check
python3 labs/rattle-mft/bench.py --output /tmp/atlas-mft.json
```

`RATTLE_ROOT` 目录中需有 `library/` 和 `build/rattle`。检查和计时均不依赖管理员权限。此实验与[实际整卷读取](../../docs/ntfs-mft.md)分离。
