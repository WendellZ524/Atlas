# Rust GPUI 原生终端

2026-12-16 · [启动方式](../labs/atlas-gpui/README.md) · [浏览实验](gpui-validation.md) · [复测脚本](../checks/ModernUIBench/README.md)

**GPUI 实验版已移除 WebView2 和 xterm.js。** 在同一台机器、同一个 10 万文件目录中，两版都打开 Git Bash 时，进程树专用内存中位数从 318.40 MiB 降至 126.44 MiB，减少约 60%。正式 WPF 窗口及 Win+E 入口保持原样。

## 试用

```powershell
& '.\artifacts\atlas-gpui-terminal\atlas-gpui.exe' $HOME --terminal-lab
```

仓库新检出时请按[构建说明](../labs/atlas-gpui/README.md)运行编译出的程序。本机需要 Git for Windows。省略实验参数会进入默认只读浏览。启用终端时，Shell 以当前用户权限运行，单文件复制会写入真实文件。

- 在终端执行 `cd ..`，提示符返回后文件列表跟随。独立浏览其他目录时可以点“转到终端目录”。在文件区导航不会向 Shell 发送命令。
- 终端内 Ctrl+C 中断命令或取消输入，拖选后右键复制，Ctrl+Shift+C 也可复制。Ctrl+V 粘贴文本，Delete 编辑输入。鼠标滚轮及 Shift+PageUp、Shift+PageDown 查看历史。一次粘贴上限为 64 KiB，含必要的终端控制序列。
- 文件区 Ctrl+C 复制本窗口选中的本地普通文件。进入目标目录按 Ctrl+V 直接复制并留在原处，保留筛选和仍存在的选中项。同名跳过，目录、剪切、外部粘贴及带重解析点的路径未开放。
- 收起或 Ctrl 加反引号保留会话。展开改变面板高度。结束需确认，再点上方“终端”启动新会话。退出实验窗口会终止 Shell 和该作业中的子进程，**没有未保存输入提示**。复制进行中会阻止关闭窗口。

## 实现

[会话模块](../labs/atlas-gpui/src/pty.rs)通过 ConPTY 连接 Git Bash，保留独立的目录报告、输入输出队列和子进程回收。用户的 Bash 启动文件和历史记录保持不变。[终端面板](../labs/atlas-gpui/src/terminal.rs)直接参与 GPUI 的焦点与输入事件分发。

- [终端状态](../labs/atlas-gpui/src/terminal/screen.rs)用 alacritty_terminal 0.26.0 解析控制序列，保留 5,000 行滚动历史，禁用 OSC 52 剪贴板读写。目录变化来自提示符的独立报告。
- [绘制](../labs/atlas-gpui/src/terminal/paint.rs)仅遍历可见网格，跳过空白行，按样式和格宽合并文本，绘制中文双宽字符、组合标记、颜色、选区和光标。点状及短划下划线暂以实线显示。
- [输入](../labs/atlas-gpui/src/terminal/input.rs)把特殊键转换为终端序列，普通字符交给 Windows 文本输入和 IME。保持 `TERM=xterm-256color` 向应用声明终端能力。当前程序不加载网页、JavaScript 或浏览器控件。不会清理旧版的 WebView2 配置或卸载系统组件。

## 同机对照

[两版终端逐轮记录](../labs/atlas-gpui/measurements/terminal-renderers.json)使用先前提交 `db0bf6b` 的 GPUI 实验版和当前原生版。两者都启动一个 Git Bash 会话。原版每个样本都有 6 个 WebView2 进程，原生版每个样本均为 0 个。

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

## 交互验证

[原生窗口记录](../labs/atlas-gpui/measurements/terminal-native.json)来自同一原生可执行程序。独立窗口联测连续三次通过，每次 26 个检查点。测试向指定窗口投递字符、键盘和鼠标消息，组合键通过 GPUI 派发，使用进程内剪贴板替身。脚本从终端网格读取命令输出标记，校验操作结果。

1. 在含空格的中文路径执行 `cd`，文件列表从 2 项变为 3 项，焦点保留在终端。Delete 编辑命令，Ctrl+C 取消输入。拖选、右键复制再粘贴。选中输出时 Ctrl+C 中断 20 秒的前台命令，同一会话可继续使用。
2. 收起并重新打开面板。缩窄、恢复窗口和展开面板后，在同一 Bash 中用 `stty size` 核实 102×12、122×12 和 122×20 三种网格尺寸。
3. 保持面板可见，在文件区复制单个文件，进入子目录，筛选 .txt 后粘贴。筛选结果从 1/3 变为 2/4，原选中项从首行移至第二行。脚本核对来源、目标及原有文件内容，再切回终端、确认结束并启动新会话。

尚未实测真实中文输入法候选窗、跨屏 DPI、实体键鼠与跨程序剪贴板。PowerShell、终端程序的鼠标协议和多标签会话未纳入本轮。旧版的[交互记录](../labs/atlas-gpui/measurements/terminal.json)和[开关终端记录](../labs/atlas-gpui/measurements/terminal-memory.json)仅供追溯。
