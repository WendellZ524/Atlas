using System.Windows;
using System.Windows.Controls;

namespace Atlas;

public partial class ShortcutsWindow : Window
{
    private sealed record Shortcut(string Action, string Keys);

    private static readonly Shortcut[] Commands =
    [
        new("文件浏览", "Ctrl + 1"), new("传输队列", "Ctrl + 2"),
        new("空间分析", "Ctrl + 3"), new("磁盘信息", "Ctrl + 4"),
        new("打开或收起双栏", "F6"), new("切换左右栏", "Shift + F6"),
        new("放大或缩小列表、预览", "Ctrl + 滚轮"),
        new("放大或缩小", "Ctrl + 加号 / 减号"), new("还原缩放", "Ctrl + 0"),
        new("快速预览", "空格"), new("打开或收起终端", "Ctrl + `"),
        new("新建标签", "Ctrl + T"), new("关闭标签", "Ctrl + W"),
        new("编辑地址", "Ctrl + L / Alt + D"), new("筛选当前目录", "Ctrl + F"),
        new("后退或前进", "Alt + ← / →"), new("上一级", "Alt + ↑"),
        new("新建文件夹", "Ctrl + Shift + N"), new("复制选中文件", "Ctrl + C"),
        new("终端中断命令或取消输入", "Ctrl + C"), new("复制终端选区", "右键 / Ctrl + Shift + C"),
        new("剪切", "Ctrl + X"), new("粘贴", "Ctrl + V"), new("重命名", "F2"),
        new("刷新", "F5"), new("移到回收站", "Delete"), new("快捷键帮助", "F1")
    ];

    public ShortcutsWindow()
    {
        InitializeComponent();
        Rows.ItemsSource = Commands;
        Loaded += (_, _) => Filter.Focus();
    }

    private void FilterChanged(object sender, TextChangedEventArgs e)
    {
        if (Rows == null) return;
        var term = Filter.Text.Replace(" ", "");
        var matches = Commands.Where(c => c.Action.Contains(term) ||
            c.Keys.Replace(" ", "").Contains(term, StringComparison.OrdinalIgnoreCase)).ToArray();
        Rows.ItemsSource = matches;
        Empty.Visibility = matches.Length == 0 ? Visibility.Visible : Visibility.Collapsed;
        Results.ScrollToTop();
    }
}
