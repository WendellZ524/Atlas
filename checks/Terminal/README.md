# 终端渲染验收

Windows 交互桌面需安装 WebView2 Runtime。在仓库根运行
`dotnet run -c Release --project checks/Terminal`。测试加载实际嵌入资源，
用 VT 光标查询检查初始化前缓冲和中文字符宽度，再卸载、挂回、调整窗口尺寸。
通过浏览器输入协议注入中文、右键、Ctrl+C、Ctrl+Shift+C、文件拖放和 Ctrl+反引号。
测试捕获复制请求并核对选区文本和中断次数，不写入系统剪贴板。

在便携包中另测以下交互。

1. 断网启动，两个标签各开一个终端，输出多屏内容后滚动并切换标签，确认各自保留历史。
2. 在文件列表按 Ctrl+C 复制文件。终端选中文字后右键复制，Ctrl+V 粘贴。无选区右键不改剪贴板。分别在有选区和无选区时按 Ctrl+C，均应中断命令。Ctrl+Shift+C/V 也可复制粘贴。
3. 从资源管理器拖入含中文、空格和引号的路径，核对按当前 Shell 引用且不执行。按 Ctrl+反引号收起后再展开。
4. 关闭会话、退出应用，确认关联 WebView2 进程释放。

资源来自 npm 的 @xterm/xterm 6.0.0（lib/xterm.js、css/xterm.css、LICENSE）
与 @xterm/addon-fit 0.11.0（lib/addon-fit.js、LICENSE）。脚本和样式直接嵌入，
两份 LICENSE 加上 WebView2 SDK 的 LICENSE 和 NOTICE 随包放在 Terminal 目录。
首次 Resized 表示可启动进程。Failed 为终止性错误，不自动重试。
