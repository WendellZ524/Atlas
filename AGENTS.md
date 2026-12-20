# Atlas

在 main 维护单一 Rust + GPUI 桌面，发布前核对[主线决策](docs/adr/0002-single-main.md)和[迁移清单](docs/gpui-migration.md)。

## 代码与验证入口

- [桌面模块](labs/atlas-gpui/)包括浏览和标签、文件操作、复制面板、磁盘信息、空间分析和终端。
- Rust 核心在 rust/src，处理传输、Robocopy、MFT、磁盘识别及 Windows Shell 操作。
- src/Atlas 仅是历史 WPF 回归测试库。独立 [Agent CLI 与 MCP](docs/shell-host.md) 在 src/Atlas.ShellHost。
- 开发运行 ./verify.ps1 -Module Rust 或 ./verify.ps1 -Changed。发布运行 ./verify.ps1 -ReleaseCandidate。发布 ZIP 从空目录生成，只含 GPUI 桌面及说明和许可。
- 维护可观察的回归测试。真实窗口脚本位于 checks/ModernUIBench，常规窗口验收不调用系统剪贴板，不操作用户文件或扫描整盘。

## Agent skills

- 规划与发布工单时遵循[混合跟踪流程](docs/agents/issue-tracker.md)。
- 分派工作时使用[状态标签](docs/agents/triage-labels.md)。
- 修改产品或评审时按[领域文档索引](docs/agents/domain.md)选择依据。
- 提交前运行 [统一检查](docs/verification.md)，改动打包逻辑时加 `-Package`。交叉评审按[评审流程](docs/agents/review.md)记录结论。
