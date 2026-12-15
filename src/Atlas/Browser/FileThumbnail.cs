using System.IO;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace Atlas;

// A recycled row must never display the previous file while a Shell provider is busy.
public sealed class FileThumbnail : Image
{
    private static readonly SemaphoreSlim Workers = new(3);
    private static readonly Dictionary<(BrowserItem, int), BitmapSource> Cache = [];
    private static readonly Queue<(BrowserItem, int)> Order = new();
    private long version;
    public static readonly DependencyProperty SnippetProperty =
        DependencyProperty.Register(nameof(Snippet), typeof(string), typeof(FileThumbnail));
    public string? Snippet
    {
        get => (string?)GetValue(SnippetProperty);
        private set => SetValue(SnippetProperty, value);
    }

    private static string? FirstLines(string path)
    {
        try
        {
            if (Path.GetExtension(path).ToLowerInvariant() is not (".txt" or ".md" or ".csv" or ".json" or ".xml"
                or ".log" or ".ini" or ".yaml" or ".yml" or ".cs" or ".xaml" or ".py" or ".js" or ".rs" or ".css")) return null;
            if (!ShellPathAllowed(path)) return null;
            using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
            using var reader = new StreamReader(stream);
            var buffer = new char[384];
            var text = new string(buffer, 0, reader.ReadBlock(buffer)).Trim();
            return text.Length == 0 || text.Any(c => char.IsControl(c) && !char.IsWhiteSpace(c)) ? null : text;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException)
        {
            return null;
        }
    }

    public FileThumbnail()
    {
        Loaded += (_, _) => Request();
        DataContextChanged += (_, _) => Request();

        Unloaded += (_, _) => { version++; Source = null; Snippet = null; };
    }

    protected override void OnPropertyChanged(DependencyPropertyChangedEventArgs e)
    {
        base.OnPropertyChanged(e);
        if (e.Property == WidthProperty) Request();
    }

    private async void Request()
    {
        var ticket = ++version;
        Source = null;
        Snippet = null;
        if (!IsLoaded || DataContext is not BrowserItem { IsFolder: false } file || !(Width >= 1)) return;
        int pixels = (int)Math.Clamp(Math.Ceiling(Width * VisualTreeHelper.GetDpi(this).DpiScaleX), 16, 320);
        var key = (file, pixels);
        bool showText = Width >= 60;
        if (Cache.TryGetValue(key, out var cached)) { Source = cached; return; }
        Source = BrowserIcons.Document;
        await Task.Delay(90);
        if (ticket != version) return;
        await Workers.WaitAsync();
        try
        {
            if (ticket != version) return;
            if (showText)
            {
                var text = await Task.Run(() => FirstLines(file.FullPath));
                if (ticket != version) return;
                if (text != null) { Source = null; Snippet = text; return; }
            }
            var bitmap = await Task.Run(() => Read(file.FullPath, pixels));
            if (ticket != version || bitmap == null) return;
            Source = bitmap;
            if (Cache.TryAdd(key, bitmap))
            {
                Order.Enqueue(key);
                if (Order.Count > 96) Cache.Remove(Order.Dequeue());
            }
        }
        finally { Workers.Release(); }
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct PixelSize { public int Width, Height; }

    [ComImport, Guid("bcc18b79-ba16-442f-80c4-8a59c30c463b"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IImageFactory
    {
        [PreserveSig] int GetImage(PixelSize size, uint flags, out IntPtr handle);
    }

    [DllImport("shell32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern int SHCreateItemFromParsingName(string path, IntPtr context, in Guid iid,
        [MarshalAs(UnmanagedType.Interface)] out IImageFactory factory);

    [DllImport("gdi32.dll")]
    private static extern bool DeleteObject(IntPtr handle);

    internal static BitmapSource? Read(string path, int pixels)
    {
        try
        {
            if (!ShellPathAllowed(path)) return null;
            var iid = typeof(IImageFactory).GUID;
            if (SHCreateItemFromParsingName(path, IntPtr.Zero, in iid, out var factory) < 0) return null;
            IntPtr handle = IntPtr.Zero;
            try
            {
                // Default mode uses the associated icon if the registered provider has no thumbnail.
                if (factory.GetImage(new PixelSize { Width = pixels, Height = pixels }, 0, out handle) < 0 ||
                    handle == IntPtr.Zero) return null;
                var image = Imaging.CreateBitmapSourceFromHBitmap(handle, IntPtr.Zero, Int32Rect.Empty,
                    BitmapSizeOptions.FromEmptyOptions());
                image.Freeze();
                return image;
            }
            finally
            {
                if (handle != IntPtr.Zero) DeleteObject(handle);
                Marshal.ReleaseComObject(factory);
            }
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException
            or InvalidOperationException or NotSupportedException or ExternalException or FormatException)
        {
            return null;
        }
    }

    private static bool ShellPathAllowed(string path)
    {
        if (!Path.IsPathFullyQualified(path) || path.StartsWith(@"\\") ||
            new DriveInfo(path).DriveType is not (DriveType.Fixed or DriveType.Removable)) return false;
        const FileAttributes recall = (FileAttributes)0x00440000;
        return (File.GetAttributes(path) & (FileAttributes.Directory | FileAttributes.ReparsePoint |
            FileAttributes.Offline | recall)) == 0;
    }
}
