# GPUI 浏览原型与历史 WPF 桌面对照

Atlas v1.6.0 只发布 Rust / GPUI 桌面。[下载 Windows x64 便携包](https://github.com/WendellZ524/Atlas/releases/download/v1.6.0/Atlas-win-x64.zip)，解压后打开 `Atlas.exe`。当前 [WPF 工程](../src/Atlas/Atlas.csproj) 仅作为回归测试库保留。[构建当前桌面](../labs/atlas-gpui/README.md) · [终端使用说明](terminal.md)

## 2026-12-16 的测量范围

本轮对比 WPF 1.5.0-preview.6 和只覆盖浏览的 GPUI 0.1.0 原型。在同一个含 10 万个文件的目录里，GPUI 从启动到首行可见的中位耗时少了 891 ms，主进程专用内存少了约 110 MiB。当时 WPF 还承担标签、传输、扫描、终端等功能。两组结果无法分离语言、框架和功能量各自的影响，也不能用来推断 v1.6.0 的性能。

[窗口基准](../checks/ModernUIBench/README.md)的双程序对照需要另行备好当时的可执行文件。当前 `build.ps1` 只生成 GPUI 包。要复核下表，直接运行文中的摘要命令读取存档即可。

## 可以复核的结果

| 目录项数 | 程序 | 首行中位数 | 首行范围 | 专用内存中位数 | 工作集中位数 |
|---:|---|---:|---:|---:|---:|
| 16 | WPF | 1034.8 ms | 996.9–1135.9 ms | 180.0 MiB | 260.2 MiB |
| 16 | GPUI | 290.6 ms | 282.6–305.2 ms | 82.8 MiB | 67.2 MiB |
| 100000 | WPF | 1267.4 ms | 1252.4–1282.9 ms | 220.0 MiB | 303.8 MiB |
| 100000 | GPUI | 376.0 ms | 351.9–388.9 ms | 110.4 MiB | 93.7 MiB |

- 本机为 Ryzen 9 9950X，配备 RTX 4090 和 AMD 集显，系统版本 10.0.26200，桌面缩放 100%。夹具位于 C 盘 NTFS，设备为 ZHITAI TiPlus7100s 2TB NVMe。未强制选择显卡。没有在 SATA SSD、HDD 或其他电脑上复测这套 UI。
- WPF 为 1.5.0-preview.6，基于 `cba90ac7d06507ba5211f5c4f45b84e2d1dded85`。GPUI 实验为 0.1.0，使用 Rust 1.100.1 Release、GPUI 0.3.0 和 D3D11。二进制 SHA-256 及逐轮数据见[本次记录](../labs/atlas-gpui/measurements/window.json)。存档省略绝对路径与测试进程号，保留测量值和产品哈希。
- 两边分别读取同一批真实空文件。每组先校准一次，之后每轮启动新进程，交替先后顺序，各计 6 轮。共 24 个计分进程，保留系统文件缓存。该实验只反映预热后的新进程体验，无法估计冷盘启动。
- 从调用 Process.Start 前开始，到 Windows.Graphics.Capture 识别出首行 `00000-AtlasFirst-首行.txt`。首行图块按程序核对，包含捕获与轮询开销。16 项目录的 GPUI 计分轮都在首个采集帧命中，因此该时间是观察上界。首行命中后等 750 ms 读取主进程内存，未计显存和其他进程。
- [前一轮记录](../labs/atlas-gpui/measurements/window-prior.json)使用相同 WPF 文件和调整像素遍历写法前的 GPUI。10 万项中位数分别为 1383.1 和 390.8 ms。WPF 未更换二进制也相差 115.7 ms，说明分时段的变化足以影响判断。两轮分别保留，不能把差异归因于像素代码。下一次判断版本改进应让同等功能的新旧构建在同一时段配对交错，冷启动另测。

```powershell
./checks/ModernUIBench/Summarize.ps1 labs/atlas-gpui/measurements/window.json | Format-List
./checks/ModernUIBench/Summarize.ps1 labs/atlas-gpui/measurements/window-prior.json | Format-List
```

## 交互与风险

**大目录。** 两版共 72 次计分翻页均命中对应文件名。WPF 的 UI Automation 翻页在第 0 和第 13 项间往返，中位 30.9 ms，范围 19.4–78.0 ms。GPUI 定向 PageDown、PageUp 在第 0 和第 15 项间往返，中位 19.9 ms，范围 10.4–35.0 ms。行数和输入路径不同，只适合各自做回归检查。连续滚轮帧率、丢帧与拖动手感仍待测。[大目录探针](../labs/atlas-gpui/measurements/large.json)还验证了 End 到顶部索引 99984、Home 回到 0、筛选“末行”命中 1 项以及 Esc 恢复 10 万项。[导航探针](../labs/atlas-gpui/measurements/navigation.json)验证了进入中文目录、刷新和返回。

**缩略图。** [单次 12 步记录](../labs/atlas-gpui/measurements/thumbnails.json)使用 200 张 512×320 PNG/JPEG 和 1 张损坏图片。启动后 352 ms 观察到首个成功计数，911 ms 时首屏 34 张解码成功，另有 1 张失败。每页新增 28 张时，最后一次计数变化耗时 487–537 ms，已缓存首尾间切换没有新增解码。抽样专用内存最高约 118.1 MiB。计数来自应用，未计最终像素呈现，也未与 WPF 做缩略图对比。

初版虚拟列表在测量第一行高度时触发了图片访问，滚到末页后损坏图仍占据缓存。修复后只有实际绘制的行请求解码。首次到末页时缓存中有 128 张成功图片，返回首屏后重新解码 34 张并记录 1 项失败，再次往返没有新增解码。下一步可以把解码任务调度与重绘频率分开测试，保留可见范围、并发和容量限制。

**中文与编辑。** [Ctrl+F](../labs/atlas-gpui/measurements/keyboard.json) 和[点击](../labs/atlas-gpui/measurements/click.json)各通过 12 个检查点。内部派发快捷键，向独立测试窗口投递字符，验证中文、表情、Delete、退格和 Esc。组合文本提交、取消和 UTF-16 边界另有单元测试。第一轮未覆盖系统输入法和跨屏 DPI。后续[已用微软拼音验证选词、取消及终端切换](gpui-terminal.md)。

**终端。** [独立 Rust ConPTY 程序](../labs/atlas-gpui/examples/conpty.rs)在 Git Bash 中验证含空格的中文路径、独立工作目录报告、96×25 到 120×32 调整、Ctrl+C 中断前台命令后复用会话、正常和强制关闭后无活动子进程。本轮尚未将终端嵌入 GPUI，也未覆盖 PowerShell。当时的 WPF 终端使用 WebView2 和 xterm.js。当前 GPUI 原生终端已覆盖 Git Bash、PowerShell 7 和 Windows PowerShell 5.1。

## 首轮验证后续

后续已完成[同窗终端实验、移除 WebView2 及两版进程树对照](gpui-terminal.md)。以下保留第一轮提出的检查范围。

当时首先要确认**同一窗口里的文件列表和真实终端能否互不干扰**。早期方案在 GPUI 测试窗口里挂载 xterm.js 并接入 ConPTY，观察焦点、缩放与剪贴板，再将子进程计入内存。之后 GPUI 改为原生绘制。

1. 终端执行 `cd` 后，文件列表跟随当前会话的真实目录。改变窗口尺寸、切换焦点和关闭窗口后，会话均可正常调整或回收。
2. 文件区 Ctrl+C 复制，终端 Ctrl+C 中断，右键复制选中的终端文字。终端 Delete 只编辑文本。文件区 Ctrl+V 直接开始复制并保留当前目录。用临时文件做联测。
3. 用真实中文输入法验证候选窗、选词和取消。在常用缩放比例下确认文件筛选、终端输入、网格图片和焦点切换可用。
4. 再比较匹配功能范围下的首行、输入响应、连续滚动、缩略图完整显示与整个进程树内存。当时的迁移评估依据见[早期主线决策](adr/0002-single-main.md)。
