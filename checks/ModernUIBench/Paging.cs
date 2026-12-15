using System.Runtime.InteropServices;
using System.Windows.Automation;

static class Paging
{
    public static Action<bool> Sender(nint hwnd, string method)
    {
        if (method == "keys")
            return down =>
            {
                int vk = down ? 34 : 33;
                int scan = (down ? 0x151 : 0x149) << 16 | 1;
                if (!PostMessage(hwnd, 0x100, vk, scan) || !PostMessage(hwnd, 0x101, vk, scan | unchecked((int)0xC0000000)))
                    throw new InvalidOperationException("Cannot post page key.");
            };
        var list = AutomationElement.FromHandle(hwnd).FindFirst(TreeScope.Descendants, new PropertyCondition(AutomationElement.AutomationIdProperty, "BrowserList"));
        if (list is null) throw new InvalidOperationException("BrowserList missing.");
        var scroll = (ScrollPattern)list.GetCurrentPattern(ScrollPattern.Pattern);
        return down => scroll.Scroll(ScrollAmount.NoAmount, down ? ScrollAmount.LargeIncrement : ScrollAmount.LargeDecrement);
    }
    [DllImport("user32.dll")] static extern bool PostMessage(nint hwnd, uint msg, nint w, nint l);
}
