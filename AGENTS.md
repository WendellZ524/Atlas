# Atlas

在 `main` 维护一条开发主线。正式入口为 WPF，Rust 桌面和同目录实验分别验收。涉及发行或默认行为时先读 [主线决策](docs/adr/0002-single-main.md)。

## Agent skills

- 规划与发布工单时遵循[混合跟踪流程](docs/agents/issue-tracker.md)。
- 分派工作时使用[状态标签](docs/agents/triage-labels.md)。
- 修改产品或评审时按[领域文档索引](docs/agents/domain.md)选择依据。
- 提交前运行 [统一检查](docs/verification.md)，改动打包逻辑时加 `-Package`。交叉评审按[评审流程](docs/agents/review.md)记录结论。
