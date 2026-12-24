# Atlas 文件工作台

Atlas 是一个中文 Windows 文件管理器。用两个文件夹并排整理文件，在同一窗口复制、校验、切换终端，或者从磁盘空间分布图回到占用空间最大的文件。

**[下载 Atlas 1.7.0 · Windows x64](https://github.com/WendellZ524/Atlas/releases/download/v1.7.0/Atlas-win-x64.zip)**　[SHA-256](https://github.com/WendellZ524/Atlas/releases/download/v1.7.0/SHA256SUMS.txt)　[发行说明](https://github.com/WendellZ524/Atlas/releases/tag/v1.7.0)

解压到新目录，双击 `Atlas.exe`。需要支持 Direct3D 11 的 Windows x64 和 Microsoft Visual C++ x64 运行库。无需 .NET 或 WebView2。便携包不会自动改动 Win + E。你也可以从 PowerShell 执行 `& '.\Atlas.exe' 'D:\项目'`，传入文件路径时会在所属目录中定位。

## 常用操作

| 想做什么 | 操作 |
|---|---|
| 跳转和筛选 | Ctrl+L 编辑地址，Ctrl+F 筛选当前目录，Alt+左右键后退或前进，Alt+↑ 回上级，F5 刷新，Ctrl+H 显示或收起隐藏项。点详情表头可按名称、类型、大小和修改日期排序 |
| 双栏整理 | Ctrl+T 新建标签，Ctrl+Tab 切换，Ctrl+W 关闭额外标签。F6 展开或收起双栏，Shift+F6 切换焦点。收起时另一栏的标签和终端会保留 |
| 看清图片和程序图标 | Ctrl+滚轮或 Ctrl+加减号切换详情、列表、小图标、大图标和超大图标。Ctrl+0 回到详情。空格预览文本或 PNG、JPEG、WebP，Esc 退出 |
| 操作文件 | 双击或 Enter 打开，用工具栏新建目录，F2 重命名。Ctrl、Shift 选择多项，Ctrl+A 全选。Delete 弹出回收确认 |
| 立即复制 | Ctrl+C 后在目标目录按 Ctrl+V，或点击双栏中的“复制到另一栏”。原目录创建副本，跨目录同名时询问，复制在后台进行 |
| 移动 | 在同一窗口、同一本地卷内 Ctrl+X 后到目标目录 Ctrl+V，点击确认才移动。已有同名项时拒绝移动。跨卷请用复制 |
| 选择复制方式 | Ctrl+Shift+V 打开“高级复制”，设置本次复制的校验、同名处理和引擎。复制时可查看进度或取消，完成后可查看明细 |
| 确认磁盘类型 | Ctrl+4 或“磁盘信息”查看盘符、容量、介质、总线和型号。F5 重新检测。USB 转接器可能遮蔽真实型号或介质 |
| 找大文件 | 点击磁盘容量条旁的图表分析整盘，或用“分析空间”扫描当前目录。点击矩形下钻目录，双击最大文件中的项目回到文件夹定位 |
| 运行命令 | 点“终端”或按 Ctrl+反引号。支持本机 Git Bash、PowerShell 7 和 Windows PowerShell。Shell 中执行 `cd` 后浏览区跟随。Ctrl+C 中断命令，拖选文字后右键复制，Delete 编辑命令 |

### 1.7 的粘贴操作

- **Ctrl+V** 在原目录创建副本，例如 `报告 - 副本.docx`、`报告 - 副本 (2).docx`。粘贴到其他目录时直接在后台安全复制。双栏的“复制到另一栏”遵循相同规则。
- **同名冲突**在写入前一次处理整批。按 1 保留两者、2 跳过同名项、3 请求替换，Esc 取消。保留两者会创建独立文件夹，跳过会略过整个同名文件夹。确认替换会合并文件夹并替换其中的同名文件。
- **Ctrl+Shift+V** 在目标文件夹打开“高级复制”。可选 SHA-256、差异更新或 Robocopy。默认合并文件夹、跳过同名文件，选项只对本次生效。终端中该快捷键仍粘贴文本。
- **跨应用复制**支持 Windows 文件列表中的本地文件与文件夹，来源需在同一目录。外部剪切、虚拟项目、网络路径和目录联接不支持导入。

## 文件和大小的口径

**安全复制**按文件提交，支持本机文件与文件夹混选，可校验主数据流 SHA-256。同名差异更新和覆盖需要逐次确认。取消时保留已提交的文件和已创建的目录。Windows Robocopy 直接写入目标，取消后可能留下不完整文件。需要续传时从第一次差异更新就启用 `/Z`。

**整盘分析**对支持的本地 NTFS 卷根优先尝试 MFT，按需单独请求管理员授权。无法读取时回退到目录枚举，并显示原因。统计使用逻辑大小，硬链接按路径计数。[MFT 口径](docs/ntfs-mft.md) · [与 WizTree 的早期对照](docs/directory-scan-1.3.1.md)

## 从 1.5 升级

1.6 起只发布 Rust + GPUI 桌面。每个标签可开一个终端，切换 Shell 会提示结束旧会话。1.7 优化了打包方式、大目录索引、字形与缩略图缓存，见[体积和内存实测](docs/atlas-size-memory.md)与[渲染复测](docs/atlas-rendering-memory.md)。预览会限制文件大小和像素，遇到离线文件、目录联接等只显示基本信息。

WPF 的深色主题、可拖动分栏、同标签多终端、WSL 和文件区反向同步到 Shell 尚未移植。使用这些功能前请先查看[迁移清单和测量结果](docs/gpui-migration.md)。历史版本保留在 [Releases](https://github.com/WendellZ524/Atlas/releases)。

## 开发和验证

Windows x64 需要 PowerShell 7.2+、Rust stable MSVC（含 rust-docs）、Visual Studio C++ 构建工具和 Windows SDK。在仓库根目录运行以下命令。

```powershell
rustup component add rust-docs
./build.ps1
./verify.ps1 -Package
```

`dist/Atlas-win-x64.zip` 是唯一桌面包。验证还需要 .NET 10 SDK 和 Node.js 22，用于对照测试及性能报告。可交互桌面运行 `./verify.ps1 -ReleaseCandidate`，测试解压后的实际程序。[验证说明](docs/verification.md) · [GPUI 源码](labs/atlas-gpui/) · [终端](docs/gpui-terminal.md) · [主线决策](docs/adr/0002-single-main.md)

- [需求](docs/spec.md) · [领域词汇](GLOSSARY.md) · [工单](docs/issues) · [架构决策](docs/adr/)
- [候选项目比较](research/README.md) · [Rust 重写评估](docs/rust-rewrite-assessment.md) · [复制实测](docs/media-benchmarks.md) · [同目录安全复制实验](docs/desktop-safe-copy-acceptance.md)
- [MITNC-1.0（MIT + NO CLAUDE）](LICENSE) · 第三方依赖说明随包提供
