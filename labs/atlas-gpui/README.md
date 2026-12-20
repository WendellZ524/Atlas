# Atlas 的 GPUI 浏览实验

这是独立的 Windows x64 实验程序，默认开启只读浏览。[实测结果与下一步](../../docs/gpui-validation.md)记录了本机的首行可见时间、内存、缩略图和输入测试。正式入口仍见[主线决策](../../docs/adr/0002-single-main.md)。

## 启动

在仓库根目录使用 PowerShell 7、Rust MSVC、Visual Studio C++ 构建工具和 Windows SDK。窗口使用 [GPUI 0.3.0](https://docs.rs/gpui/0.3.0/gpui/) 的 Windows D3D11 后端。首次编译需要下载独立的依赖。

```powershell
$lab = 'labs/atlas-gpui/Cargo.toml'
$target = '.scratch/modern-ui/target'
cargo build --manifest-path $lab --target-dir $target --locked --release
$exe = "$target/release/atlas-gpui.exe"
& $exe $HOME
& $exe ([Environment]::GetFolderPath('MyPictures')) --grid
```

要试用[原生终端和单文件复制](../../docs/gpui-terminal.md)，请安装 Git for Windows，运行下列命令。GPUI 实验程序不依赖 WebView2。此模式可以写入真实文件，退出会终止当前会话。

```powershell
& $exe $HOME --terminal-lab
```

可执行程序接受一个目录参数，省略时从用户主目录打开。第二个参数 `--grid` 让它以缩略图视图打开。程序不会安装到系统、注册热键或替换现有 Atlas。

- 双击文件夹或按 Enter 进入，Backspace 或 Alt+↑ 返回上级，Alt+← 和 Alt+→ 遍历历史，F5 刷新。侧边栏使用系统已知文件夹和当前逻辑驱动器。
- 使用方向键、Home、End、PageUp 和 PageDown 移动，或拖动滚动条。Ctrl+F 筛选当前目录，Esc 清空并把焦点交还列表。
- 右上角切换详情和网格。选中文件时底栏显示信息。当前路径只供查看。默认只读模式未提供文件打开、编辑、复制、删除或内嵌终端。

## 磁盘用量与空间分析

“此电脑”显示本地盘卷标、已用比例、可用容量和总容量。把指针放在容量条上可查看已用量，按 F5 刷新。无介质的盘显示状态，网络盘和光驱不自动查询容量。

- 点击盘符浏览文件，点击盘符右侧的图表按钮分析整盘。标题栏的“分析空间”扫描当前目录，包括筛选后不可见的项目。
- [扫描任务](src/space.rs)对符合条件的本地 NTFS 卷根优先使用 [MFT](../../docs/ntfs-mft.md)。需要提权时仅启动独立读取进程。授权未完成或 MFT 读取失败会显示原因并改用普通目录扫描。按 Esc 或点击“取消扫描”结束本次分析。
- [分析页](src/view/analysis.rs)显示按路径汇总的逻辑大小。硬链接、压缩、稀疏文件、跳过和读取错误可能使它与卷的已用容量不同。点击矩形进入目录或选中文件，按退格键返回上一级。每层最多画 64 块，超出的条目合并显示，完整列表仍可滚动。
- “最大文件”展示整个扫描范围内最大的 100 个文件。双击文件回到所在目录并选中它。按 F5 重扫，按 Esc 返回原文件列表。分析时已打开的终端会话继续运行。

## 实现与边界

- [浏览模型](src/model.rs)直接使用[既有 Rust 目录枚举和自然排序](../../rust/src/desktop/browser.rs)。列出非隐藏、非系统项。路径保留原生名称，展示和筛选时才转换文本。后台读取可取消，正在排序的任务会结束本轮工作，过期结果不会覆盖新目录。
- [窗口](src/main.rs)与[视图](src/view.rs)只为当前可见行创建控件，快照与排序索引仍随目录项数增长。中文筛选使用[独立输入控件](src/filter.rs)，组合输入在提交后参与筛选。
- [图标](src/icons.rs)在详情和网格中显示本地 EXE 和 ICO 的图标。LNK 优先使用指定的图标路径与资源索引，资源无效时尝试从目标程序提取。URL 快捷方式只读取本地 IconFile 和 IconIndex，不访问网页。跳过网络路径、重解析点、离线占位符以及超过 1 MiB 的快捷方式。无可用资源时显示类型图标。
- [预览缓存](src/thumbs.rs)由程序图标和图片共用，最多同时处理 2 项，缓存 128 项（包括失败记录）。只在实际绘制可见行时请求，F5 和切换目录会清空缓存。图标上限 128×128 像素，程序大小不受图片限制。网格额外解码 PNG、JPEG 和 WebP，预览长边上限 192 像素，超过 12 MiB、1600 万像素或任一边 8192 像素的图片退回类型图标。

- [终端](src/terminal.rs)连接 Git Bash 与 ConPTY，由 alacritty_terminal 解析控制序列，[GPUI 绘制层](src/terminal/paint.rs)绘制可见字符、选区和光标。详见[两版进程树对照](../../docs/gpui-terminal.md)。

## 验证

以下命令沿用启动示例中的变量。基准另需 .NET 10 SDK 和可交互桌面。详见[窗口基准与输入探针](../../checks/ModernUIBench/README.md)。常规 Atlas 构建和验证不会自动拉取 GPUI。

```powershell
cargo test --manifest-path $lab --target-dir $target --locked --release
./checks/ModernUIBench/Navigation.ps1 -Gpui $exe
./checks/ModernUIBench/Input.ps1 -Gpui $exe
./checks/ModernUIBench/Input.ps1 -Gpui $exe -ClickOnly
./checks/ModernUIBench/Thumbnails.ps1 -Gpui $exe
./checks/ModernUIBench/Icons.ps1 -Gpui $exe
./checks/ModernUIBench/Space.ps1 -Gpui $exe
./checks/ModernUIBench/Run.ps1 -Rounds 6 -Gpui $exe
./checks/ModernUIBench/LargeDirectory.ps1 -Gpui $exe
./checks/ModernUIBench/Terminal.ps1 -Gpui $exe
./checks/ModernUIBench/TerminalMemory.ps1 -Gpui $exe -Rounds 4
```

[独立 ConPTY 例子](examples/conpty.rs)与窗口共用 Rust 会话模块，需系统或用户默认目录中的 Git for Windows。它在临时目录启动隔离的会话，使用自建配置，检查 UTF-8 路径、窗口尺寸、命令中断、会话复用和子进程回收。第二条命令在前台命令执行期间主动结束测试作业。第三条命令验证输出积压时关闭。这些独立检查不包含 GPUI 窗口。

```powershell
cargo run --manifest-path $lab --target-dir $target --locked --release --example conpty
cargo run --manifest-path $lab --target-dir $target --locked --release --example conpty -- --early-close
cargo run --manifest-path $lab --target-dir $target --locked --release --example conpty -- --drop
```

追加 `--resize-input` 可独立检查调整高度后是否漏掉第一个字符。先固定尺寸，再交替调整高度，每组 16 次。每轮比对带编号的实际输出，随后检查缩放前后续写同一条命令和读取中文。任一轮丢字会以非零状态结束。窗口中的真实微软拼音和跨程序剪贴板另见[交互检查说明](../../checks/ModernUIBench/README.md)。

```powershell
cargo run --manifest-path $lab --target-dir $target --locked --release --example conpty -- --resize-input
```
