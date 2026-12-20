# Rust / GPUI 原生终端

Atlas v1.6.0 的唯一发布桌面采用 GPUI。终端直接使用 Windows ConPTY 和原生绘制，运行时无需 WebView2、xterm.js 或 .NET。旧 WPF 工程仅保留为历史回归测试库。下文区分当前操作与 2026 年 12 月早期原型的实测数据。

## 启动和使用

[下载 Atlas-win-x64.zip](https://github.com/WendellZ524/Atlas/releases/download/v1.6.0/Atlas-win-x64.zip)，解压到新目录，双击 `Atlas.exe`。进入文件夹后点“终端”，或按 Ctrl + 反引号。也可在解压目录的 PowerShell 中执行以下命令，让首个标签启动时直接打开终端。

```powershell
& '.\Atlas.exe' $HOME --terminal-lab
```

`--terminal-lab` 保留给旧快捷方式。省略它也能打开终端和操作文件。传入 `--read-only` 才会关闭终端和交互式写入。便携包不会自动修改 Win + E。源码运行方式见[构建说明](../labs/atlas-gpui/README.md)。

- 首选 Git Bash，未检测到时依次使用 PowerShell 7、Windows PowerShell 5.1。每个文件标签有独立会话，标题栏可切换本机已有的 Shell。确认切换前可取消并继续原任务。
- 执行 `cd ..` 后，文件列表在下一个提示符出现时跟随。单独浏览其他目录不会向 Shell 发送命令。“转到终端目录”可恢复对应的文件夹。
- 文件区按 `Ctrl+C` 复制，终端按 `Ctrl+C` 中断前台命令或取消输入。选中文本后点右键或按 `Ctrl+Shift+C` 复制。收起保留会话，结束活动会话需确认。[完整操作与限制](terminal.md)

## v1.6.0 交互检查

在仓库根目录用 PowerShell 7 运行以下命令。先用 `./build.ps1` 生成当前便携包，也可将下载的 ZIP 放到 `dist/`。脚本使用独立测试窗口、临时文件夹和进程内剪贴板。两项检查都需要 Git for Windows，切换检查还使用系统 Windows PowerShell，并在检测到 PowerShell 7 时覆盖该引擎。

```powershell
$check = Join-Path $env:TEMP ([guid]::NewGuid().ToString('N'))
Expand-Archive -LiteralPath '.\dist\Atlas-win-x64.zip' -DestinationPath $check
$exe = Join-Path $check 'Atlas.exe'
.\checks\ModernUIBench\Terminal.ps1 -Gpui $exe
.\checks\ModernUIBench\Shells.ps1 -Gpui $exe
```

[基础检查](../checks/ModernUIBench/Terminal.ps1)覆盖终端输入、文件区复制、焦点切换和面板调整。[Shell 切换检查](../checks/ModernUIBench/Shells.ps1)覆盖前台命令运行时取消切换、中文路径、忽略注册表位置、调整尺寸、Ctrl+C 后复用会话及切回 Git Bash。脚本仅核对交互，不测内存和启动耗时。

## 实现

[会话模块](../labs/atlas-gpui/src/pty.rs)通过 ConPTY 连接 [本机 Shell](../labs/atlas-gpui/src/pty/shell.rs)。目录由提示符单独报告，输入输出队列相互独立。[终端面板](../labs/atlas-gpui/src/terminal.rs)直接处理 GPUI 焦点与输入。关闭时由 Windows 作业回收子进程。

- [终端状态](../labs/atlas-gpui/src/terminal/screen.rs)用 alacritty_terminal 0.26.0 解析控制序列，保留 5,000 行滚动历史，禁用 OSC 52 剪贴板读写。目录变化来自提示符的独立报告。
- [绘制](../labs/atlas-gpui/src/terminal/paint.rs)仅遍历可见网格，跳过空白行，按样式和格宽合并文本，绘制中文双宽字符、组合标记、颜色、选区和光标。点状及短划下划线暂以实线显示。
- [输入](../labs/atlas-gpui/src/terminal/input.rs)把特殊键转换为终端序列，普通字符交给 Windows 文本输入和 IME。保持 `TERM=xterm-256color` 向应用声明终端能力。当前程序不加载网页、JavaScript 或浏览器控件。不会清理旧版的 WebView2 配置或卸载系统组件。

## 2026-12-16 两版 GPUI 终端的同机对照

[两版终端逐轮记录](../labs/atlas-gpui/measurements/terminal-renderers.json)使用先前提交 `db0bf6b` 的 GPUI 实验版和原生版 `93e51c1`。两者都启动一个 Git Bash 会话。原版每个样本都有 6 个 WebView2 进程，原生版每个样本均为 0 个。10 万文件目录下的进程树专用内存中位数下降约 60%。这些样本均早于 v1.6.0，未测当前发布包。

| 指标中位数 | WebView2 版 | 原生版 | 原生减旧版的配对中位数 |
|---|---:|---:|---:|
| 进程树专用内存 | 318.40 MiB | 126.44 MiB | −191.83 MiB |
| 进程工作集之和 | 478.26 MiB | 121.88 MiB | −356.38 MiB |
| 启动至列表和 Shell 就绪 | 923.5 ms | 499.5 ms | −425.5 ms |

[同一原生程序开关终端的逐轮记录](../labs/atlas-gpui/measurements/terminal-native-memory.json)另测只浏览与打开终端的增量。两组独立采样，原生版的中位数会有小幅差别。

| 指标中位数 | 只浏览 | 打开原生终端 | 打开减关闭的配对中位数 |
|---|---:|---:|---:|
| 进程树专用内存 | 110.19 MiB | 127.03 MiB | +16.91 MiB |
| 进程工作集之和 | 93.80 MiB | 122.16 MiB | +28.35 MiB |
| 启动至探针就绪 | 363 ms | 503.5 ms | +140.5 ms |

本机 Windows x64、100% 缩放、C 盘 NVMe、10 万个空文件。每组先预热一对，随后 4 轮交替顺序，各次使用独立进程，不清系统缓存。每轮先相减再取中位数。就绪判定为列表项数正确，带终端时还要求收到 Shell 提示符的目录报告。该值不代表首帧时间。就绪 750 ms 后取进程树快照，工作集相加会重复统计共享页，未计显存。两组共 20 次关闭，按 PID 和创建时间复核，采样进程均已退出。以上数据仅适用于这两版 GPUI，未与 WPF 横比。

## 2026-12-16 交互验证

[原生窗口记录](../labs/atlas-gpui/measurements/terminal-native.json)来自同一原生可执行程序。独立窗口联测连续三次通过，每次 26 个检查点。测试向指定窗口投递字符、键盘和鼠标消息，组合键通过 GPUI 派发，使用进程内剪贴板替身。脚本从终端网格读取命令输出标记，校验操作结果。

1. 在含空格的中文路径执行 `cd`，文件列表从 2 项变为 3 项，焦点保留在终端。Delete 编辑命令，Ctrl+C 取消输入。拖选、右键复制再粘贴。选中输出时 Ctrl+C 中断 20 秒的前台命令，同一会话可继续使用。
2. 收起并重新打开面板。缩窄、恢复窗口和展开面板后，在同一 Bash 中用 `stty size` 核实 102×12、122×12 和 122×20 三种网格尺寸。
3. 保持面板可见，在文件区复制单个文件，进入子目录，筛选 .txt 后粘贴。筛选结果从 1/3 变为 2/4，原选中项从首行移至第二行。脚本核对来源、目标及原有文件内容，再切回终端、确认结束并启动新会话。

这轮未实测跨屏 DPI、实体键鼠与跨程序剪贴板。PowerShell、终端程序的鼠标协议和多标签会话未纳入本轮。旧版的[交互记录](../labs/atlas-gpui/measurements/terminal.json)和[开关终端记录](../labs/atlas-gpui/measurements/terminal-memory.json)仅供追溯。

## 2026-12-20 中文输入与面板缩放

### 微软拼音

在 `93e51c1` 的筛选框输入 `nihao`，未选词就点击终端并按空格，Git Bash 收到了“你好”。筛选框和终端共享一个 Windows 窗口，切换 GPUI 焦点后，输入法还保留着原来的候选词。现在失焦时会取消该窗口未确认的拼音并重绘，保留已经提交的筛选词与原选区。候选窗定位使用当前绘制位置和输入法请求的 UTF-16 范围。

[微软拼音实测记录](../labs/atlas-gpui/measurements/terminal-pinyin.json)包含 24 个检查点。Windows x64、100% 缩放，脚本向专用前台窗口发送实际按键。确认前筛选结果保持 2 项，空格选词后只剩“你好.txt”。Git Bash 的 `read -r` 收到恰好一次“你好”。双向切换后再按空格，只有空格进入新区域。放大面板后取消拼音，原有的英文输入保持完整。另用三张本机截图目视核对筛选框、普通终端和放大终端的候选位置。没有修改系统输入法设置。

这次前台实测在下述 ConPTY 修正之前完成，摘要以记录中的 SHA-256 为准。最终构建再次运行时 Windows 拒绝前台激活，未重新验证真实选词。[最终构建的窗口记录](../labs/atlas-gpui/measurements/terminal-window.json)包括两组筛选检查（各 12 项）及原生终端联测（26 项），全部通过。独立缩放检查也已通过。

普通窗口联测继续使用进程内剪贴板。另有[跨程序剪贴板检查](../checks/ModernUIBench/Clipboard.ps1)。本轮检测到已有内容，保护条件触发，未执行系统剪贴板写入。右键复制和粘贴的进程内测试无法覆盖整个跨程序路径。

### 调整面板高度后偶发漏掉首字母

真实窗口里出现过 `echo` 变为 `cho`。使用[独立 ConPTY 检查](../labs/atlas-gpui/examples/conpty.rs)也能复现，无需 GPUI 和输入法。在 Git for Windows 2.53.0.windows.2 上用 6 个独立会话并行对照，每版各 3 个。每个会话先保持 122×12 输入 16 次，再交替调整到 122×20 和 122×12，各轮输入相同格式的命令。每条命令都有唯一编号，防止重绘旧输出时重复计数。

| [逐轮记录](../labs/atlas-gpui/measurements/terminal-resize.json) | 固定尺寸漏字 | 调整高度后漏字 |
|---|---:|---:|
| 修正前 | 0/48 | 9/48 |
| 修正后 | 0/48 | 0/48 |

仅在 ConPTY 启动时声明支持 Win32 输入模式的 Git Bash 会话中，调整大小成功后通过该会话的输入管道发送一条无键码、无字符的松键记录。编码依据微软的 [Win32 输入解析实现](https://github.com/microsoft/terminal/blob/main/src/terminal/parser/InputStateMachineEngine.cpp)。没有向桌面发送按键，没有改动用户的 Bash 配置。最终版本另测了中途缩放后续写命令、读取带空格的中文、Ctrl+C 中断及会话回收。上表记录本机复现结果，无法保证其他 Windows 版本和直接读取控制台原始事件的应用行为相同。
