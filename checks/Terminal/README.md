# 终端渲染验收

Windows 交互桌面需安装 WebView2 Runtime。在仓库根运行
`dotnet run -c Release --project checks/Terminal`。测试加载实际嵌入资源，
用 VT 光标查询检查初始化前缓冲和中文字符宽度，再卸载、挂回、调整窗口尺寸。
通过浏览器输入协议注入中文、文件拖放和 Ctrl+反引号，检查事件及有无意外提交。
不会更改系统剪贴板。

在便携包中另测以下交互。

1. 断网启动，两个标签各开一个终端，输出多屏内容后滚动并切换标签，确认各自保留历史。
2. 选择文本后 Ctrl+C，Ctrl+V 粘贴。无选区时 Ctrl+C 应交给前台进程。Ctrl+Shift+C/V 也可复制粘贴。
3. 从资源管理器拖入含中文、空格和引号的路径，核对按当前 Shell 引用且不执行。按 Ctrl+反引号收起后再展开。
4. 关闭会话、退出应用，确认关联 WebView2 进程释放。

资源来自 npm 的 @xterm/xterm 6.0.0（lib/xterm.js、css/xterm.css、LICENSE）
与 @xterm/addon-fit 0.11.0（lib/addon-fit.js、LICENSE）。脚本和样式直接嵌入，
两份 LICENSE 加上 WebView2 SDK 的 LICENSE 和 NOTICE 随包放在 Terminal 目录。
首次 Resized 表示可启动进程。Failed 为终止性错误，不自动重试。
