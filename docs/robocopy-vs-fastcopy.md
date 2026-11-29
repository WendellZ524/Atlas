# Robocopy 与 FastCopy 本机对照

## 测试问题

Atlas 若为一次复制任务启动一个外部程序，用户从提交到结束需要等待多久？测试 Windows 自带的 Robocopy 10.0.26100.9949 与本机已安装的 FastCopy 5.11.3 命令行程序 `fcp.exe`。此前 Atlas 的四并发复制有独立成绩，本记录的两个参测程序均为真实产品。

## 结果

在同一块致态 TiPlus7100s 2 TB NVMe 的 C 盘 NTFS 分区上执行。下表记录各工具按实际执行先后排列的四次耗时，单位为毫秒。中位数取排序后中间两个数的平均值。

| 数据集 | 工具 | 四次耗时（ms） | 中位数（ms） |
|---|---|---|---:|
| 1 个 128 MiB 文件 + 512 个 8 KiB 文件，共 132 MiB | Robocopy | 188.549、188.234、197.334、192.374 | 190.462 |
| 同上 | FastCopy | 1000.324、701.482、969.994、742.622 | 856.308 |
| 3,072 个 4 KiB 文件，共 12 MiB | Robocopy | 891.107、954.459、979.231、1005.317 | 966.845 |
| 同上 | FastCopy | 1094.137、1316.041、1456.340、1214.780 | 1265.411 |
| 1 个 512 MiB 文件 | Robocopy | 208.431、168.810、195.869、223.870 | 202.150 |
| 同上 | FastCopy | 724.847、1011.435、744.191、659.338 | 734.519 |

每轮写入新的目标目录。两个程序都以进程启动至退出计时，正常复制，关闭 FastCopy 内置校验。计时结束后独立比较相对路径、文件大小及每个文件的 SHA-256。24 个计时任务和 6 个预热任务均通过。Robocopy 返回 1 表示完成了新文件复制，FastCopy 返回 0 表示成功。

## 参数与顺序

以下以 SOURCE 和 DEST 表示临时来源与全新目标的绝对路径。FastCopy 使用与已安装文件哈希相同的可执行程序和独立配置，原配置与原日志在测试前后的哈希一致。

```text
robocopy.exe SOURCE DEST /E /MT:8 /R:0 /W:0 /NJH /NJS /NFL /NDL /NP
fcp.exe /ini=atlas-bench.ini /cmd=diff /verify=FALSE /no_ui /balloon=FALSE /log=FALSE /filelog=FALSE /postproc=FALSE SOURCE /to=DEST
```

系统为 Windows 11 专业版 x64，构建号 26200。测试数据按固定种子 1729 生成，先读取源文件进行哈希计算。每组每工具预热一次，保留缓存，使用各工具默认 I/O 策略。混合与大文件组按 F R R F R F F R 的顺序运行，小文件组交换两者位置。F 表示 FastCopy，R 表示 Robocopy。所有测试使用临时数据，测试目录均已清理。

单独对空目录使用相同参数并预热，FastCopy 四次耗时为 654.149、686.054、448.662、475.265 ms，中位 564.707 ms；Robocopy 四次耗时为 28.398、28.891、32.153、29.878 ms，中位 29.385 ms。这项对照说明短任务受程序初始化、目录检查和退出时间影响。各轮以进程退出为完成边界，未测强制刷盘耗时、跨盘传输、NAS、长时间持续吞吐或常驻 FastCopy 窗口。

## 在 Atlas 中如何选择

按任务启动外部进程时，本机三个数据集均由 Robocopy 更早结束。需要网络中断后从文件中途恢复，可使用 Robocopy 的 `/Z`。需要图形操作、复制后立即计算和比较内容哈希，FastCopy 提供内置 Verify 和 SHA-256 等算法；用户也可以通过 fcp.exe 调用这些能力。此次对照将校验放在计时之外，开启内置校验的任务需要单独测量。[Microsoft Robocopy 文档](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/robocopy) · [FastCopy 官方帮助](https://fastcopy.jp/help/fastcopy_eng.htm)
