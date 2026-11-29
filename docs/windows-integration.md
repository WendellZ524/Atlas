# Atlas 1.1 · 系统复制与磁盘识别

## Windows 调用与证书

Atlas 从 `Environment.SystemDirectory` 取得 Windows 系统目录，直接创建其中的 `robocopy.exe` 进程，每个路径与开关分别传参。这个部署方式使用目标机器已有的 Windows 组件，应用包只交付 Atlas 与其运行时。微软将 Robocopy 列为适用于 Windows 10/11 等版本的系统命令。[Robocopy 文档](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/robocopy) · [Windows 许可条款入口](https://www.microsoft.com/useterms)

本机 Windows 11 上，系统 Robocopy 的 Authenticode 验证通过，签名主体为 Microsoft Windows。Atlas 的便携 EXE 使用普通用户令牌，调用系统工具完成可写目录复制。该调用无需另购 Robocopy 证书或输入密钥。分发 Atlas 自身的签名要求取决于分发渠道、SmartScreen 和组织策略。[微软的 Windows 应用签名说明](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options)

## 复制行为

| 选项 | 用户可观察的结果 |
|---|---|
| 跳过已有文件 | 新文件和空目录被复制，已有目标文件保留 |
| 差异更新 | 根据大小和修改时间更新现有目标，保留仅在目标中存在的项目 |
| 可续传 `/Z` | 与差异更新一起使用。从首次传输开始启用，中断后用相同路径和选项再次入队 |
| 状态与取消 | 进度以原生调用批次计。详情保留退出码和失败诊断。取消会停止活动进程；直接写入的文件可能只完成了一部分 |

多选时按来源父目录合并明确选择的文件，每批至多 256 个且受原生命令行长度限制。差异更新会预检已有目标树中的硬链接，遇到目标重解析点、来源与目标重叠等情况会给出原因。单独选中名称以短横线开头的文件时，Atlas 安全复制仍可处理该文件。需要逐文件原子提交或 SHA-256 校验时，选择 Atlas 安全复制。

## 盘符到物理设备

“磁盘信息”从 Windows Storage 获取卷、分区、磁盘和物理设备，并以独立列展示连接总线与介质。例如 SATA 可以连接 SSD 或 HDD，USB 也可以连接其中任一种。映射结合磁盘号、设备型号、容量及可用标识，用于区分返回重复设备标识的 USB 桥。Storage Spaces 显示虚拟卷及 Windows 报告的各个物理成员。[Windows 物理磁盘属性](https://learn.microsoft.com/en-us/windows-hardware/drivers/storage/msft-physicaldisk)

如果 USB 设备只上报转接芯片而未说明盘芯介质，Atlas 在后台尝试读取该卷的 ATA 设备标识，核对实际对应的磁盘号，解析型号与旋转介质字段。成功时同时显示盘芯型号与转接设备。设备不支持查询或信息不足时展示“未知”。检测只读取设备信息，刷新不需要对卷做测速。

应用也可将同一份实时清单作为 JSON 写到标准输出。例如在发布目录中运行以下 PowerShell 命令。

```powershell
$inventory = (.\Atlas.exe --disk-info | Out-String) | ConvertFrom-Json
$inventory.Volumes | Select-Object Letter, DiskNumber, Bus, Medium, DeviceModel, MediaSource
```

## 核对依据

磁盘对照测试记录两款命令行工具在已确认的物理卷上的端到端耗时。Atlas 的文件选择检查、目标树预检及队列 UI 会产生额外开销。用户界面另从发布版验证同名跳过、差异更新和磁盘信息刷新。[介质基准与补测脚本](media-benchmarks.md) · [桌面与后端回归](verification.md)
