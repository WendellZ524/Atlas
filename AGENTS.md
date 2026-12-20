# Atlas

在 `main` 维护一条开发主线。唯一正式桌面为 WPF。GitHub Release 只发布 Atlas-win-x64.zip 和 SHA256SUMS.txt。Rust 引擎和同目录实验分别验收。涉及发行或默认行为时先读 [主线决策](docs/adr/0002-single-main.md)。

## 代码与验证入口

按任务定位代码，开发时用 `./verify.ps1 -Module Shell` 这样的命令运行对应模块。

- `Browser` 文件浏览见 `src/Atlas/Browser/`。主窗口布局见 [MainWindow.xaml](src/Atlas/MainWindow.xaml)，改动共享窗口时跑默认检查。
- `Transfer` 复制、校验和 Robocopy 见 `src/Atlas/Transfer/`。
- `Storage` 空间分析与 MFT 见 `src/Atlas/Scan/`，设备信息见 `src/Atlas/Storage/`。
- `Shell` [桌面终端](docs/terminal.md)的会话、渲染、目录联动分别见 `src/Atlas/` 下的 `Shell/`、`Terminal/`、`Workspace/`。[Agent CLI 与 MCP](docs/shell-host.md) 见 `src/Atlas.ShellHost/`。
- `Rust` 实验入口见 [Cargo.toml](rust/Cargo.toml)。`Docs` 检查 Markdown 链接。

按未提交变更选检查用 `./verify.ps1 -Changed`，映射见 [Selection.ps1](checks/Selection.ps1)。本机发布前用 `./verify.ps1 -ReleaseCandidate` 验收解压后的桌面程序。

## Agent skills

- 规划与发布工单时遵循[混合跟踪流程](docs/agents/issue-tracker.md)。
- 分派工作时使用[状态标签](docs/agents/triage-labels.md)。
- 修改产品或评审时按[领域文档索引](docs/agents/domain.md)选择依据。
- 提交前运行 [统一检查](docs/verification.md)，改动打包逻辑时加 `-Package`。交叉评审按[评审流程](docs/agents/review.md)记录结论。
