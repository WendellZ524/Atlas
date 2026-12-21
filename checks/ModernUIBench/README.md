# Atlas 现代 UI 窗口基准

比较历史 WPF 1.5.0 与 [GPUI 桌面](../../labs/atlas-gpui/) 从启动进程到能看见首个文件名的时间。两边功能覆盖不同，只能据此评估两个可执行程序在这台电脑上的体验。

发布包测试时将两个版本解压到独立目录。浏览使用 Run.ps1，加 -SkipPaging。打开 Git Bash 后的进程树比较运行 CompareTerminals.ps1，传入相同的 -Wpf 和 -Gpui 路径。请先用 Run.ps1 创建 10 万文件夹具。

## 比较两个 GPUI 包

在 Windows x64 的 100% 缩放桌面用 PowerShell 7 运行。准备两个独立目录下的解压程序，均使用默认详情视图和 Git Bash。脚本只向本轮启动的进程发送窗口消息，复用下方的夹具和工具链。

```powershell
$old = 'artifacts/baseline/Atlas-win-x64/Atlas.exe'
$new = 'artifacts/candidate/Atlas-win-x64/Atlas.exe'
./checks/ModernUIBench/CompareGpui.ps1 -Baseline $old -Candidate $new -Rounds 4
./checks/ModernUIBench/AssetMemory.ps1 -Gpui $old
./checks/ModernUIBench/AssetMemory.ps1 -Gpui $new
```

[CompareGpui.ps1](CompareGpui.ps1) 先测两个目录的首行和主进程内存，再测 Git Bash 就绪后的进程树。第 0 轮预热，其余轮次交替先后次序。浏览和终端记录分别保存在 `.scratch/modern-ui/bench/<标签>.json` 和 `<标签>-terminal.json`。检查各轮均完成、首行截图正确和哈希一致。每次给 `-Tag` 新名字，或用默认时间戳。

[AssetMemory.ps1](AssetMemory.ps1) 自建三个 128 项的目录，轮换测试 TXT、Shell 图标、图片缩略图。TXT 与图片内容相同。程序和快捷方式只用于取图标，不会运行。默认各跑 3 轮，翻到最后一页并等待 750 ms，结果写入 `.scratch/modern-ui/asset-memory/<本轮目录>/summary.json`。计入进程内的解码和渲染分配，未计显存。若窗口大小、网格或布局变动，应重新校准每页数量与末页位置。

### 缩放、翻页和中文文件名

```powershell
./checks/ModernUIBench/CompareThumbnails.ps1 -Baseline $old -Candidate $new -Rounds 4
./checks/ModernUIBench/GlyphMemory.ps1 -Baseline $old -Candidate $new -Rounds 4
./checks/ModernUIBench/Thumbnails.ps1 -Gpui $new
```

[图片对照](CompareThumbnails.ps1)和[中文目录对照](GlyphMemory.ps1)会按组生成夹具，先预热一轮，再按轮次交替启动两个程序。各轮数据和中位数在命令输出指向的 summary.json 中。使用 100% 缩放、默认窗口大小，保持窗口可见，计时期间不要同时编译或操作窗口。响应时间按窗口标题首次反映新行号计，无法据此推算显示帧率。

图片对照区分翻页响应、可见图片加载完成、短距离回看及全程重复解码。中文目录对照记录浏览到底再返回时的中位数和每轮 P95。[缩略图验收](Thumbnails.ps1)另测失败缓存、容量与淘汰，以及有高清缓存时的首次放大和重复放大。

## 复跑历史 WPF 和 GPUI 对照

在 Windows x64 的交互式桌面上，从仓库根目录用 PowerShell 7 运行。需要 .NET 10 SDK、带 x64 C++ 工具的 Visual Studio、支持 C++/WinRT 的 Windows SDK，以及支持 D3D11 和窗口捕获的显卡环境。

```powershell
./checks/ModernUIBench/Run.ps1 -Rounds 6 -Report trial.json `
    -Wpf artifacts/releases/v1.5.0/installed/Atlas-win-x64/Atlas.exe `
    -Gpui artifacts/releases/v1.6.0/installed/Atlas-win-x64/Atlas.exe -SkipPaging

./checks/ModernUIBench/Summarize.ps1 .scratch/modern-ui/bench/trial.json | Format-Table
```

- 首次运行会在 `.scratch/modern-ui/bench/fixtures/` 的两个独立目录中分别生成 16 个和 100000 个真实空文件。保留夹具以便重复使用，遇到已有文件名或类型异常会中止。每次运行请换一个报告名。
- 基准会依次打开测试窗口，Windows 可能显示窗口捕获边框。只对新启动的窗口采样和发送翻页指令。运行期间请保持桌面解锁，避免调整窗口大小、屏幕缩放或与测试窗口交互。
- 默认坐标适用于这次验证的 100% 缩放和详情视图。更改布局后，可通过 `-WpfX`、`-WpfY`、`-GpuiX`、`-GpuiY` 指定相对捕获窗口左上角的物理像素。首行文件名应完整落入 168 × 24 像素的区域。先跑一轮，检查与 JSON 同名目录中的 `*-template.png`、`*-matched.png` 是否显示 `00000-AtlasFirst-首行.txt`，检查 `*-step0.png` 和 `*-step1.png` 是否分别显示翻页后的文件名和回到首行的文件名。
- 校准、翻页或窗口捕获失败时，脚本返回错误。报告保留已完成的轮次和错误。仅测启动和内存可加 `-SkipPaging`。

## 读数

每个目录对各程序预热一次（第 0 轮），之后交替以 WPF、GPUI 为首轮程序，每次启动新进程。夹具验证、程序哈希和采样端 D3D11 设备创建都在启动计时前。全程保留系统缓存。建议用偶数轮，并同时记录原始读数、中位数和范围。

- `visibleMs` 是第一次发现可见主窗口的耗时。`firstFrameMs` 是收到首个窗口帧的耗时。两者都可能早于文件名。
- `rowMs` 从调用 `Process.Start` 前开始计时，直到 Windows.Graphics.Capture 首次捕获和校准图块的亮度相关系数至少为 0.95 的区域。每次采样后约等 4 ms，记录上次未命中的轮询时刻 `priorPollMs`。该耗时含连接捕获会话、等待合成帧及识别的开销，是外部观察到的上界。如果首帧已命中，采集开销尤其值得关注。它不能单独测出文件枚举时间或证明程序已可以响应输入。
- 首行命中后等 750 ms，读取该进程的 `privateBytes`、`workingSet`、`peakWorkingSet`。摘要以 MiB 给出中位数，未统计独立显存、其他进程或缓存占用。
- 仅 100000 项的目录测试三对向下、向上翻页。WPF 使用 UI Automation 的 `ScrollPattern`，GPUI 使用定向投递的 PageDown 和 PageUp。正式轮需要命中校准过的下一页首行或原始首行。两个工具的输入路径和每页行数不同，`pageMs` 适合各自验证回归，不能据此给两个 UI 框架的滚动性能排名。

早期试验发现，直接截屏容易被其他窗口遮挡，WPF 在没有鼠标焦点时也不能可靠响应定向滚轮消息。最终方案用 Windows.Graphics.Capture 直接采集测试窗口，保留 GPUI 默认的 DirectComposition 路径。

## 原型交互探针

在仓库根目录运行下列命令，默认寻找与窗口基准相同的 GPUI 文件。要指定另一个构建，传入 `-Gpui` 及文件路径。

```powershell
./checks/ModernUIBench/Navigation.ps1
./checks/ModernUIBench/Input.ps1
./checks/ModernUIBench/Input.ps1 -ClickOnly
./checks/ModernUIBench/Thumbnails.ps1
./checks/ModernUIBench/Icons.ps1
./checks/ModernUIBench/Space.ps1
# 先运行 Run.ps1 准备 10 万项夹具
./checks/ModernUIBench/LargeDirectory.ps1
```

探针创建单独的测试进程和临时夹具，仅向所属 PID 的实验窗口发送消息。只有测试子进程设有 `ATLAS_GPUI_PROBE=1` 时，标题才包含项目数、筛选词、顶部行号和缓存计数。原始 JSON 在 `.scratch/modern-ui/` 下的 navigation、inputcheck、thumbnailcheck、iconcheck、largecheck 子目录。

- 导航检查通过键盘进入中文文件夹，在测试夹具中新建两项，按 F5 检查列表计数，最后返回上级。
- 大目录检查复用窗口基准的 10 万项夹具，使用 End 和 Home 定位两端，再按文件名筛选并恢复完整列表。
- 输入检查通过 `ATLAS_GPUI_PROBE_FIND=1` 在应用内部派发 Ctrl+F，或直接点击筛选框，再投递 Unicode 字符和按键。此检查不驱动系统输入法。候选窗、选词和焦点切换时取消组合输入由下方独立脚本检查。
- [空间分析检查](Space.ps1)在自建目录核对逻辑字节数、目录数、文件数、矩形图下钻、返回上层、修改后重扫、退出和最大文件定位。检查侧栏读到至少一个盘的容量。窗口探针在卷根只检查扫描方式，不提权、不扫描整盘。
- [图标检查](Icons.ps1)在网格和详情各验证一次。测试只读取夹具的图标资源，不启动样例程序和快捷方式。首轮 5 个条目应有 3 种不同的图标，另有 1 个未指定图标的 URL 触发回退。筛选再清除应复用缓存。把 URL 改为使用与自定义快捷方式相同的资源后按 F5，缓存应只有 2 种图标。探针使用像素摘要判断差异，不保存桌面内容。
- 缩略图检查使用 100 张 PNG、100 张 JPEG 和一张故意损坏的 PNG。通过轮询标题观察首次成功、短距离重访、缓存淘汰、远距离重访和主进程内存。默认约每 20 ms 读一次，300 ms 内计数保持不变后取样。报告中的最后变化时间不含这段稳定等待时间。耗时反映缓存计数变化，屏幕实际显示及显存需另外测量。测试按默认窗口可见容量设计。

## 终端与进程树

运行[原生终端实验](../../docs/gpui-terminal.md)需要本机 Git for Windows。先按[实验说明](../../labs/atlas-gpui/README.md)构建程序。进程树检查复用 Run.ps1 的 10 万项夹具。

```powershell
./checks/ModernUIBench/Terminal.ps1
./checks/ModernUIBench/TerminalMemory.ps1 -Rounds 4
```

窗口测试仅在探针环境变量和专用参数同时启用时运行。脚本向自己启动的 GPUI 窗口投递字符、鼠标和按键消息，用 F7、F8、F9 分别派发 Ctrl+C、Ctrl+V 和 Ctrl 加反引号。通过终端网格中实际的命令输出、同一会话的 `stty size`、文件筛选、选区和目标内容验证行为。测试使用进程内剪贴板，点击以默认窗口尺寸为起点。报告在 `.scratch/modern-ui/terminalcheck` 下。

进程树检查默认交替启动只读浏览和原生终端，要求两种模式均无 WebView2 子进程，终端模式还须有 Bash。若另有提交 `db0bf6b` 构建的旧版程序，可复测两版都打开终端的差异。将 `$oldExe` 设为可信旧版实验程序的路径。仅该旧版需要 WebView2 Runtime，测试前关闭自己启动的旧实验终端，避免共用浏览器进程。

```powershell
./checks/ModernUIBench/TerminalMemory.ps1 -Gpui $exe -WebViewBaseline $oldExe -Rounds 4
```

两种模式报告分别写入 `.scratch/modern-ui/bench` 下的 terminal-memory 和 terminal-renderers 系列 JSON。每份报告记录可执行程序摘要、逐轮采样和配对中位数。

## 微软拼音和系统剪贴板

两项检查需要独占操作时段，和普通窗口测试分开运行。只在自己的桌面空闲时运行，测试期间不要切换窗口、打字或复制内容。

```powershell
./checks/ModernUIBench/Pinyin.ps1 -Interactive -Capture
./checks/ModernUIBench/Clipboard.ps1
```

[拼音检查](Pinyin.ps1)默认跳过。使用 `-Interactive` 前请把微软拼音切到中文模式，确认 `nihao` 的首选词是“你好”。本夹具要求 Windows x64、100% 缩放，启动后需要至少 3 秒没有键鼠活动。脚本检查输入法模式、窗口和前台进程，系统按键仅限 `nihao`、空格和 Esc。固定命令只发往测试窗口，Git Bash 用 `read -r` 比对选词内容。脚本不切换系统输入法。若 Windows 拒绝前台激活或焦点丢失，本轮检查中止。

结果在 `.scratch/modern-ui/imecheck`。可选的 `-Capture` 保存筛选框、普通终端和放大终端三个区域的屏幕截图。测试只判断输入结果和组合状态，需目视确认候选窗与光标的位置。置顶窗口可能遮挡截图。

[剪贴板检查](Clipboard.ps1)使用真实 Windows 剪贴板。剪贴板已有内容时默认打印 `[SKIP]` 并退出。优先在剪贴板为空的测试会话运行。显式指定 `-ReplaceClipboard` 会覆盖已有内容，无法还原。脚本通过独立进程核对终端右键复制的 Unicode 文本、向 Bash 粘贴中文和表情、文件区复制的 `CF_HDROP` 路径，以及其他程序改写剪贴板后文件区拒绝旧粘贴。测试会检查剪贴板序号和所有者，退出时仅清除仍属于测试进程的固定文本标记。检查过程中不要使用剪贴板，程序写入与外部变动之间仍可能发生竞争。结果在 `.scratch/modern-ui/clipboardcheck`。
