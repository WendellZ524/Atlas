# 使用原生桌面宿主整合浏览、复制和分析

对照 Explorer++、Files、FastCopy、Ultracopier、DiskUsage 与 DriveVisualizer 的取回源码后，选择 WPF 宿主、Windows 文件传输接口和可单独编译的 MIT 扫描与布局代码。这样可在同一进程共享文件选区和进度，且可独立替换扫描或复制实现。上游完整界面分别依赖其 Shell、WinUI 或 Qt 组件，移入宿主的成本高于独立实现视图。各模块取舍和固定版本见三份研究记录。
