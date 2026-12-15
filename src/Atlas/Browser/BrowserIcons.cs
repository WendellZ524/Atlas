using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace Atlas;

// Keep the file preview machinery out of folder rows, including recycled containers.
public sealed class ThumbnailSelector : DataTemplateSelector
{
    public DataTemplate? Folder { get; set; }
    public DataTemplate? File { get; set; }

    public override DataTemplate? SelectTemplate(object item, DependencyObject container) =>
        item is BrowserItem { IsFolder: true } ? Folder : File;
}

public static class BrowserIcons
{
    public static DrawingImage Folder { get; } = Icon(
        // Back, inset paper, front flap. All sizes share this one drawing.
        Layer("M2,11 Q2,7 6,7 H16 Q18,7 19.5,8.5 L22,11 H42 Q46,11 46,15 V36 Q46,41 41,41 H7 Q2,41 2,36 Z",
            "#F6A82D"),
        Layer("M5,16 Q5,13 8,13 H40 Q43,13 43,16 V20 H5 Z", "#FFFBF2"),
        Layer("M2,22 Q2,19 5,19 H21 Q23,19 24.5,17.5 L26,16 Q27,15 29,15 H43 Q46,15 46,18 V36 Q46,40 42,40 H6 Q2,40 2,36 Z",
            "#FFE08A", "#FFB635"));

    public static DrawingImage Document { get; } = Icon(
        Layer("M8,6 Q8,3 11,3 H29 L40,14 V42 Q40,45 37,45 H11 Q8,45 8,42 Z", "#B0C7D7", "#7897AE"),
        Layer("M9,6 Q9,4 11,4 H28 V12 Q28,15 31,15 H39 V42 Q39,44 37,44 H11 Q9,44 9,42 Z", "#FFFFFF", "#E3EFF7"),
        Layer("M15,21 H33 V23 H15 Z M15,27 H33 V29 H15 Z M15,33 H27 V35 H15 Z", "#94AFC3", "#799AB2"));

    private static GeometryDrawing Layer(string path, string color) =>
        new(new SolidColorBrush((Color)ColorConverter.ConvertFromString(color)), null, Geometry.Parse(path));

    private static GeometryDrawing Layer(string path, string top, string bottom) =>
        new(new LinearGradientBrush((Color)ColorConverter.ConvertFromString(top),
            (Color)ColorConverter.ConvertFromString(bottom), 90), null, Geometry.Parse(path));

    private static DrawingImage Icon(params GeometryDrawing[] layers)
    {
        var drawing = new DrawingGroup();
        // A transparent square keeps the same padding and aspect ratio in every view.
        drawing.Children.Add(new GeometryDrawing(Brushes.Transparent, null,
            new RectangleGeometry(new Rect(0, 0, 48, 48))));
        foreach (var layer in layers) drawing.Children.Add(layer);
        var image = new DrawingImage(drawing);
        image.Freeze();
        return image;
    }
}
