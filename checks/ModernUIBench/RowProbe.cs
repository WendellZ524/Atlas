using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

sealed class RowProbe(Rectangle sample) : IDisposable
{
    nint capture = Open();
    bool started;
    public bool Fresh { get; private set; }
    readonly byte[] pixels = new byte[sample.Width * sample.Height * 4];

    static nint Open()
    {
        Marshal.ThrowExceptionForHR(OpenCapture(out nint handle));
        return handle;
    }

    public static bool Visible(nint hwnd) =>
        hwnd != 0 && IsWindowVisible(hwnd) && GetWindowRect(hwnd, out var r) && r.Right - r.Left >= 480;

    public byte[] Read(nint hwnd)
    {
        if (!started)
        {
            Marshal.ThrowExceptionForHR(StartCapture(capture, hwnd));
            started = true;
        }
        int result = ReadCapture(capture, sample.X, sample.Y, sample.Width, sample.Height, pixels);
        Marshal.ThrowExceptionForHR(result);
        Fresh = result == 0; // S_FALSE means the compositor supplied no new frame.
        var luma = new byte[sample.Width * sample.Height];
        for (int i = 0; i < luma.Length; i++)
            luma[i] = (byte)((pixels[i * 4] + 2 * pixels[i * 4 + 1] + pixels[i * 4 + 2]) / 4);
        return luma;
    }

    public void Save(string file)
    {
        using var crop = new Bitmap(sample.Width, sample.Height, PixelFormat.Format32bppRgb);
        var bits = crop.LockBits(new Rectangle(Point.Empty, sample.Size), ImageLockMode.WriteOnly, crop.PixelFormat);
        Marshal.Copy(pixels, 0, bits.Scan0, pixels.Length);
        crop.UnlockBits(bits);
        crop.Save(file, ImageFormat.Png);
    }
    public void Dispose() { if (capture != 0) CloseCapture(capture); capture = 0; }

    [StructLayout(LayoutKind.Sequential)] struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] static extern bool IsWindowVisible(nint hwnd);
    [DllImport("user32.dll")] static extern bool GetWindowRect(nint hwnd, out Rect rect);
    [DllImport("capture.dll")] static extern int OpenCapture(out nint handle);
    [DllImport("capture.dll")] static extern int StartCapture(nint handle, nint hwnd);
    [DllImport("capture.dll")] static extern int ReadCapture(nint handle, int x, int y, int w, int h, [In, Out] byte[] pixels);
    [DllImport("capture.dll")] static extern void CloseCapture(nint handle);
    [DllImport("user32.dll")] public static extern bool SetProcessDpiAwarenessContext(nint value);
    [DllImport("winmm.dll")] public static extern uint timeBeginPeriod(uint ms);
    [DllImport("winmm.dll")] public static extern uint timeEndPeriod(uint ms);

    // Pearson correlation is independent of a uniform hover tint behind the text.
    public static double Similarity(byte[] a, byte[] b)
    {
        long x = 0, y = 0, xx = 0, yy = 0, xy = 0, n = a.Length;
        for (int i = 0; i < n; i++)
        {
            x += a[i]; y += b[i]; xx += a[i] * a[i]; yy += b[i] * b[i]; xy += a[i] * b[i];
        }
        long vx = n * xx - x * x, vy = n * yy - y * y;
        if (vx < 25 * n * n || vy < 25 * n * n) return -1; // blank frame
        return (n * xy - x * y) / Math.Sqrt((double)vx * vy);
    }

}
