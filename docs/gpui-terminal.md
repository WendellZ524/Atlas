# GPUI 原生终端（历史记录）

2026-12-16 · [归档源码](https://github.com/WendellZ524/Atlas/blob/v1.5.0/labs/atlas-gpui/README.md) · [浏览实验](gpui-validation.md) · [复测脚本](https://github.com/WendellZ524/Atlas/blob/v1.5.0/checks/ModernUIBench/README.md)

**GPUI 实验版已移除 WebView2 和 xterm.js。** 在同一台机器、同一个 10 万文件目录中，两版都打开 Git Bash 时，进程树专用内存中位数从 318.40 MiB 降至 126.44 MiB，减少约 60%。便携包不自动更改 Win + E 快捷键。

## 实验范围

以下记录描述 v1.5.0 标签里的 GPUI 终端。该实验已归档，当前下载提供 [WPF 桌面](../README.md)。使用归档源码复现时需要 Git for Windows 和 `--terminal-lab` 参数。

- 在终端执行 `cd ..`，提示符返回后文件列表跟随。独立浏览其他目录时可以点“转到终端目录”。在文件区导航不会向 Shell 发送命令。
- 终端内 Ctrl+C 中断命令或取消输入，拖选后右键复制，Ctrl+Shift+C 也可复制。Ctrl+V 粘贴文本，Delete 编辑输入。鼠标滚轮及 Shift+PageUp、Shift+PageDown 查看历史。一次粘贴上限为 64 KiB，含必要的终端控制序列。
- 文件区 Ctrl+C 复制本窗口选中的本地普通文件。进入目标目录按 Ctrl+V 直接复制并留在原处，保留筛选和仍存在的选中项。同名跳过，目录、剪切、外部粘贴及带重解析点的路径未开放。
- 收起或 Ctrl 加反引号保留会话。展开改变面板高度。结束需确认，再点上方“终端”启动新会话。退出实验窗口会终止 Shell 和该作业中的子进程，**没有未保存输入提示**。复制进行中会阻止关闭窗口。

## 实现

[会话模块](https://github.com/WendellZ524/Atlas/blob/v1.5.0/labs/atlas-gpui/src/pty.rs)通过 ConPTY 连接 Git Bash，保留独立的目录报告、输入输出队列和子进程回收。用户的 Bash 启动文件和历史记录保持不变。[终端面板](https://github.com/WendellZ524/Atlas/blob/v1.5.0/labs/atlas-gpui/src/terminal.rs)直接参与 GPUI 的焦点与输入事件分发。

- [终端状态](https://github.com/WendellZ524/Atlas/blob/v1.5.0/labs/atlas-gpui/src/terminal/screen.rs)用 alacritty_terminal 0.26.0 解析控制序列，保留 5,000 行滚动历史，禁用 OSC 52 剪贴板读写。目录变化来自提示符的独立报告。
- [绘制](https://github.com/WendellZ524/Atlas/blob/v1.5.0/labs/atlas-gpui/src/terminal/paint.rs)仅遍历可见网格，跳过空白行，按样式和格宽合并文本，绘制中文双宽字符、组合标记、颜色、选区和光标。点状及短划下划线暂以实线显示。
- [输入](https://github.com/WendellZ524/Atlas/blob/v1.5.0/labs/atlas-gpui/src/terminal/input.rs)把特殊键转换为终端序列，普通字符交给 Windows 文本输入和 IME。保持 `TERM=xterm-256color` 向应用声明终端能力。当前程序不加载网页、JavaScript 或浏览器控件。不会清理旧版的 WebView2 配置或卸载系统组件。

## 同机对照

[两版终端逐轮记录](measurements/gpui/terminal-renderers.json)使用先前提交 `db0bf6b` 的 GPUI 实验版和原生版 `93e51c1`。两者都启动一个 Git Bash 会话。原版每个样本都有 6 个 WebView2 进程，原生版每个样本均为 0 个。

| 指标中位数 | WebView2 版 | 原生版 | 原生减旧版的配对中位数 |
|---|---:|---:|---:|
| 进程树专用内存 | 318.40 MiB | 126.44 MiB | −191.83 MiB |
| 进程工作集之和 | 478.26 MiB | 121.88 MiB | −356.38 MiB |
| 启动至列表和 Shell 就绪 | 923.5 ms | 499.5 ms | −425.5 ms |

[同一原生程序开关终端的逐轮记录](measurements/gpui/terminal-native-memory.json)另测只浏览与打开终端的增量。两组独立采样，原生版的中位数会有小幅差别。

| 指标中位数 | 只浏览 | 打开原生终端 | 打开减关闭的配对中位数 |
|---|---:|---:|---:|
| 进程树专用内存 | 110.19 MiB | 127.03 MiB | +16.91 MiB |
| 进程工作集之和 | 93.80 MiB | 122.16 MiB | +28.35 MiB |
| 启动至探针就绪 | 363 ms | 503.5 ms | +140.5 ms |

本机 Windows x64、100% 缩放、C 盘 NVMe、10 万个空文件。每组先预热一对，随后 4 轮交替顺序，各次使用独立进程，不清系统缓存。每轮先相减再取中位数。就绪判定为列表项数正确，带终端时还要求收到 Shell 提示符的目录报告。该值不代表首帧时间。就绪 750 ms 后取进程树快照，工作集相加会重复统计共享页，未计显存。两组共 20 次关闭，按 PID 和创建时间复核，采样进程均已退出。以上数据仅适用于这两版 GPUI，未与 WPF 横比。

## 2026-12-16 交互验证

[原生窗口记录](measurements/gpui/terminal-native.json)来自同一原生可执行程序。独立窗口联测连续三次通过，每次 26 个检查点。测试向指定窗口投递字符、键盘和鼠标消息，组合键通过 GPUI 派发，使用进程内剪贴板替身。脚本从终端网格读取命令输出标记，校验操作结果。

1. 在含空格的中文路径执行 `cd`，文件列表从 2 项变为 3 项，焦点保留在终端。Delete 编辑命令，Ctrl+C 取消输入。拖选、右键复制再粘贴。选中输出时 Ctrl+C 中断 20 秒的前台命令，同一会话可继续使用。
2. 收起并重新打开面板。缩窄、恢复窗口和展开面板后，在同一 Bash 中用 `stty size` 核实 102×12、122×12 和 122×20 三种网格尺寸。
3. 保持面板可见，在文件区复制单个文件，进入子目录，筛选 .txt 后粘贴。筛选结果从 1/3 变为 2/4，原选中项从首行移至第二行。脚本核对来源、目标及原有文件内容，再切回终端、确认结束并启动新会话。

尚未实测跨屏 DPI、实体键鼠与跨程序剪贴板。PowerShell、终端程序的鼠标协议和多标签会话未纳入本轮。旧版的[交互记录](measurements/gpui/terminal.json)和[开关终端记录](measurements/gpui/terminal-memory.json)仅供追溯。

## 2026-12-20 中文输入与面板缩放

### 微软拼音

在 `93e51c1` 的筛选框输入 `nihao`，未选词就点击终端并按空格，Git Bash 收到了“你好”。筛选框和终端共享一个 Windows 窗口，切换 GPUI 焦点后，输入法还保留着原来的候选词。现在失焦时会取消该窗口未确认的拼音并重绘，保留已经提交的筛选词与原选区。候选窗定位使用当前绘制位置和输入法请求的 UTF-16 范围。

[微软拼音实测记录](measurements/gpui/terminal-pinyin.json)包含 24 个检查点。Windows x64、100% 缩放，脚本向专用前台窗口发送实际按键。确认前筛选结果保持 2 项，空格选词后只剩“你好.txt”。Git Bash 的 `read -r` 收到恰好一次“你好”。双向切换后再按空格，只有空格进入新区域。放大面板后取消拼音，原有的英文输入保持完整。另用三张本机截图目视核对筛选框、普通终端和放大终端的候选位置。没有修改系统输入法设置。

这次前台实测在下述 ConPTY 修正之前完成，摘要以记录中的 SHA-256 为准。最终构建再次运行时 Windows 拒绝前台激活，未重新验证真实选词。[最终构建的窗口记录](measurements/gpui/terminal-window.json)包括两组筛选检查（各 12 项）及原生终端联测（26 项），全部通过。独立缩放检查也已通过。

普通窗口联测继续使用进程内剪贴板。另有[跨程序剪贴板检查](https://github.com/WendellZ524/Atlas/blob/v1.5.0/checks/ModernUIBench/Clipboard.ps1)。本轮检测到已有内容，保护条件触发，未执行系统剪贴板写入。右键复制和粘贴的进程内测试无法覆盖整个跨程序路径。

### 调整面板高度后偶发漏掉首字母

真实窗口里出现过 `echo` 变为 `cho`。使用[独立 ConPTY 检查](https://github.com/WendellZ524/Atlas/blob/v1.5.0/labs/atlas-gpui/examples/conpty.rs)也能复现，无需 GPUI 和输入法。在 Git for Windows 2.53.0.windows.2 上用 6 个独立会话并行对照，每版各 3 个。每个会话先保持 122×12 输入 16 次，再交替调整到 122×20 和 122×12，各轮输入相同格式的命令。每条命令都有唯一编号，防止重绘旧输出时重复计数。

| [逐轮记录](measurements/gpui/terminal-resize.json) | 固定尺寸漏字 | 调整高度后漏字 |
|---|---:|---:|
| 修正前 | 0/48 | 9/48 |
| 修正后 | 0/48 | 0/48 |

仅在 ConPTY 启动时声明支持 Win32 输入模式的会话中，调整大小成功后通过该会话的输入管道发送一条无键码、无字符的松键记录。编码依据微软的 [Win32 输入解析实现](https://github.com/microsoft/terminal/blob/main/src/terminal/parser/InputStateMachineEngine.cpp)。没有向桌面发送按键，没有改动用户的 Bash 配置。最终版本另测了中途缩放后续写命令、读取带空格的中文、Ctrl+C 中断及会话回收。上表记录本机复现结果，无法保证其他 Windows 版本和直接读取控制台原始事件的应用行为相同。
