# Windows 文件浏览模块选型

考察的是三次用户操作。打开包含许多文件的目录时，能否继续切换位置。用后退和刷新时，列表与地址栏是否一致。选中文件发起复制后，能否继续浏览，同时看到任务进度。

## 取回的版本

| 候选 | 固定提交 | 本地材料 | 许可证核对 |
| --- | --- | --- | --- |
| Explorer++ | `de422a0251e5736f65edac8d8b31e2f35ad60120` | `research/upstream/explorerplusplus` 下的导航控制器、枚举器、导航测试、构建说明 | 已读的 Shell 导航代码标记 GPL-3.0-only。[源码](https://github.com/derceg/explorerplusplus/tree/de422a0251e5736f65edac8d8b31e2f35ad60120) |
| Files | `d06004dac0604c4cfdd8879181ed413fb4aaabb6` | `research/upstream/Files` 下的导航、目录枚举、Shell 文件操作、时间采样器、项目配置 | 仓库包含 MIT 与 MPL-2.0 两份许可证。本次检查的 C# 导航、枚举、采样和操作包装文件标记 MIT。[源码](https://github.com/files-community/Files/tree/d06004dac0604c4cfdd8879181ed413fb4aaabb6) |

这两个目录都是带提交信息的 Git 稀疏检出。可在任一目录执行 `git rev-parse HEAD` 核实提交，以 `git sparse-checkout list` 查看本地样本范围。比较依据是接口和源代码，未对候选整机性能做实测。

## 按模块比较

| 模块 | Explorer++ | Files | 对本项目的意义 |
| --- | --- | --- | --- |
| 导航与历史 | 历史控制器管理位置索引。导航请求在工作线程枚举目录，然后切回原线程，分别报告成功、失败和取消 | 导航工具调用标签页、窗格、驱动器等应用服务，打开路径可以创建标签页 | 把地址栏输入与成功打开的位置分开。若快速从 A 切到 B，A 的延迟响应应被丢弃。测试覆盖后退后转入新目录、无权访问和刷新 |
| 目录读取 | Shell 枚举以 PIDL 标识对象，能覆盖 Windows 虚拟目录。枚举参数可控制隐藏项和文件类型 | Win32 枚举带取消令牌和分批回调，首批及后续回调有不同的时间间隔。通用存储枚举器提供另一条路径 | 面向真实路径的首版可把文件名、大小、修改时间作为一条记录，文件夹大小由用户发起的空间扫描计算。大目录展示与图标、递归统计可独立调度 |
| 文件操作 | 应用层的复制到目录操作把 PIDL 数组、窗口和操作类型转给底层 Helper | `ShellFileOperations2` 通过 COM 的 `IFileOperation` 排队并订阅进度。剪贴板封装与存储操作分开 | 日常操作可用系统的文件关联和回收站。长时间复制使用独立队列，发起时保存源、目标路径，避免换目录后任务指向错误位置 |
| 源码集成成本 | 依赖 Win32 窗口、Shell COM、C++ 协程及 vcpkg，适合完整派生 Windows Shell 客户端 | 枚举器直接调用缓存、图标、设置和本地化服务。该提交指定 .NET 10 SDK，目标含 WinUI 和 Windows SDK | 在本地先交付三项主要操作，整套移植会带入与首版无关的依赖。可单独评估 Files 的 MIT 时间采样器，它只依赖基础库。如取用，随包保留版权和许可证 |

源码依据见 [Explorer++ 导航状态](https://github.com/derceg/explorerplusplus/blob/de422a0251e5736f65edac8d8b31e2f35ad60120/Explorer%2B%2B/Explorer%2B%2B/ShellBrowser/NavigationRequest.cpp)、[Explorer++ 导航测试](https://github.com/derceg/explorerplusplus/blob/de422a0251e5736f65edac8d8b31e2f35ad60120/Explorer%2B%2B/TestExplorer%2B%2B/ShellNavigationControllerTest.cpp)、[Files 的 Win32 枚举器](https://github.com/files-community/Files/blob/d06004dac0604c4cfdd8879181ed413fb4aaabb6/src/Files.App/Utils/Storage/Enumerators/Win32StorageEnumerator.cs) 和 [Files 的 Shell 操作包装](https://github.com/files-community/Files/blob/d06004dac0604c4cfdd8879181ed413fb4aaabb6/src/Files.App/Utils/Shell/ShellFileOperations2.cs)。

## 选型及验证场景

建议用 Windows 已有接口承接打开文件、访问磁盘和可撤销的回收操作。参考上述项目的导航提交和取消语义，让浏览、复制、空间分析共享选中的绝对路径。这样用户在空间视图里找到大目录后，可以直接回到相应位置处理文件。若后续需要控制面板、便携设备等虚拟目录，Explorer++ 的 Shell 命名空间路线更适合单独评估。

1. 连续切换两个目录，最终列表、地址栏和操作目标都属于最后一次成功导航。
2. 在 A→B→C 后返回 B，再进入 D，此时前进操作不可用，刷新 D 后一次后退回到 B。
3. 在 A 发起复制后立即浏览 B，复制的源和目标仍然对应发起时的选择。
4. 以包含大量文件的目录测量首批可见耗时、完整列举耗时和切换响应。记录样本数量、介质及缓存条件后再评价优化收益。
