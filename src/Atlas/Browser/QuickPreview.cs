using System.IO;
using System.Text;
using System.Windows.Media.Imaging;

namespace Atlas;

internal sealed record QuickPreview(string? Text = null, bool Truncated = false, BitmapSource? Image = null)
{
    public static QuickPreview Read(string path)
    {
        try { return Load(path); }
        catch (Exception e) when (e is FileFormatException or IOException or UnauthorizedAccessException or NotSupportedException
            or ArgumentException or InvalidOperationException or System.Runtime.InteropServices.COMException)
        {
            return new();
        }
    }

    private static QuickPreview Load(string path)
    {
        string extension = Path.GetExtension(path).ToLowerInvariant();
        bool image = extension is ".png" or ".jpg" or ".jpeg";
        if (!image && extension is not (".txt" or ".md" or ".csv" or ".log" or ".json" or ".xml" or ".ini"
            or ".yaml" or ".yml" or ".cs" or ".js" or ".ts" or ".py" or ".html" or ".css" or ".ps1" or ".rs")) return new();
        if ((File.GetAttributes(path) & (FileAttributes.Directory | FileAttributes.ReparsePoint | FileAttributes.Offline)) != 0)
            return new();
        using var file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
        if (image)
        {
            if (file.Length is 0 or > 12 * 1024 * 1024) return new();
            var bytes = new byte[file.Length];
            file.ReadExactly(bytes);
            using var stream = new MemoryStream(bytes);
            const BitmapCreateOptions options = BitmapCreateOptions.IgnoreColorProfile;
            BitmapDecoder decoder = extension == ".png"
                ? new PngBitmapDecoder(stream, options, BitmapCacheOption.None)
                : new JpegBitmapDecoder(stream, options, BitmapCacheOption.None);
            var frame = decoder.Frames[0];
            if ((long)frame.PixelWidth * frame.PixelHeight > 16_000_000) return new();
            var bitmap = new CachedBitmap(frame, options, BitmapCacheOption.OnLoad);
            bitmap.Freeze();
            return new(Image: bitmap);
        }
        using var reader = new StreamReader(file, Encoding.UTF8);
        const int limit = 32768;
        var buffer = new char[limit + 1];
        int read = reader.ReadBlock(buffer);
        string text = new(buffer, 0, Math.Min(limit, read));
        if (text.Any(c => char.IsControl(c) && !char.IsWhiteSpace(c))) return new();
        return new(text, read > limit);
    }
}
