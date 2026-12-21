# Atlas 桌面

这里是 Atlas 1.6 起唯一发布的桌面程序。保留原目录名，以便复现历史窗口基准。使用 Rust、GPUI 和 D3D11，文件操作、传输、MFT 及磁盘识别复用 [Rust 核心](../../rust/src/)。

在仓库根目录的 Windows x64 PowerShell 7 中运行。需要 Rust stable MSVC、Visual Studio C++ 工具和 Windows SDK。打包还需要 rust-docs。

```powershell
cargo test --release --locked --manifest-path labs/atlas-gpui/Cargo.toml
cargo run --release --locked --manifest-path labs/atlas-gpui/Cargo.toml -- $HOME
./build.ps1
```

不带参数会打开用户目录。传入文件夹可指定起点，传入文件可定位到所在目录。默认可执行文件操作，`--grid` 以大图标启动，`--terminal-lab` 兼容旧快捷方式并在启动时打开终端。`--read-only` 关闭交互式写入和终端，适合浏览演示，不提供系统权限隔离。

- [工作区和双栏](src/workspace.rs) · [界面](src/view.rs) · [文件操作](src/file_ops.rs) · [预览](src/preview.rs) · [传输](src/file_keys.rs)
- [磁盘信息](src/storage.rs) · [空间分析](src/space.rs) · [终端使用说明](../../docs/gpui-terminal.md)
- [迁移与实测](../../docs/gpui-migration.md) · [窗口测试](../../checks/ModernUIBench/) · [统一验收](../../docs/verification.md)

打包时 [build.ps1](../../build.ps1) 单独加载 [package.toml](package.toml)。日常 `cargo run` 和 `cargo test` 仍沿用普通 release 配置。对比包体和内存请使用解压后的程序，见[完整包实验](../../docs/atlas-size-memory.md)。`measurements/` 保留各组原始样本。
