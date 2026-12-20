# 以 main 维护 Atlas，分别验收正式桌面和实验引擎

## 2026-12-21 · 只发布一个桌面

Atlas 的桌面入口为 WPF 的 `Atlas.exe`。发布时用 `build.ps1` 生成 `Atlas-win-x64.zip`，以 `verify.ps1 -ReleaseCandidate` 验收解压后的程序。GitHub Release 提供该 ZIP 和对应的 `SHA256SUMS.txt`。Rust 引擎和 Win32 测试程序可以继续单独验证。

在这台机器的[早期目录对照](../gpui-validation.md)中，10 万项目录的首行中位耗时为 GPUI 376.0 ms、WPF 1267.4 ms。两边功能范围不同。到 v1.5.0，GPUI 的双击操作只能打开目录，粘贴限单个本地普通文件。WPF 已通过文件浏览、批量传输、Robocopy、空间分析和磁盘信息的发行验收，并支持双栏与多种 Shell。保留这套入口的代价是内置终端继续依赖 WebView2。

[GPUI 源码](https://github.com/WendellZ524/Atlas/tree/v1.5.0/labs/atlas-gpui)和[窗口探针](https://github.com/WendellZ524/Atlas/tree/v1.5.0/checks/ModernUIBench)归档在 v1.5.0 标签。历史测量保留在 [GPUI 测量目录](../measurements/gpui/)，包括[原生终端对照](../gpui-terminal.md)。后续可据此优化 WPF。

## 2026-12-09 · 主线与实验引擎

Atlas 在 `main` 维护一个产品。当前正式发行入口是 C# / WPF 的 `Atlas.exe` 和 `build.ps1`，`v1.3.1` 保留为已发行基线。Rust / Win32 可以在同一条主线上作为候选开发；把源码纳入主线、发放 Rust 试用包、切换正式桌面、启用同目录复制，各自需要不同的证据。

我们考虑过给两个宿主各留一条长期发行分支，也考虑过直接把 Rust 提为默认。前者使操作说明、缺陷修复和验收记录持续分叉。后者目前只有部分操作的速度优势，且在复制交互和打包上仍有已知缺口。一个主线可以保留两个可比较的实现，用户仍有明确的下载入口。[首版宿主决策](0001-windows-app.md) · [分项决定、异议和验收条件](../main-review-2026-12-09.md)
