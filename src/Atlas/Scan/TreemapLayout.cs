using System.Drawing;

namespace Atlas.Scan;

/// <summary>A leaf rectangle in the treemap: a file, or an aggregate of items too small to show.</summary>
public readonly record struct Tile(SpaceNode Node, RectangleF Rect, bool IsAggregate);

/// <summary>
/// Squarified treemap layout (Bruls, Huizing &amp; van Wijk): lays out children
/// in rows along the shorter side of the remaining rectangle, keeping tiles as
/// close to square as possible. Pure function of the tree — no UI dependencies.
/// Assumes each directory's children are pre-sorted by Bytes descending
/// (the squarified algorithm requires descending order).
/// </summary>
public static class TreemapLayout
{
    public static List<Tile> Compute(SpaceNode root, float width, float height, float minTileArea = 550f)
    {
        var tiles = new List<Tile>();
        if (root.Bytes > 0 && width > 1 && height > 1)
        {
            var rootRect = new RectangleF(0, 0, width, height);
            LayoutDirectory(root, rootRect, minTileArea, tiles);
        }
        return tiles;
    }

    private static void LayoutDirectory(
        SpaceNode dir, RectangleF rect, float minTileArea, List<Tile> tiles)
    {
        var children = dir.Children;
        if (children is null || children.Length == 0)
        {
            // Unreadable or empty directory occupying visible space: show as an aggregate tile.
            tiles.Add(new Tile(dir, rect, IsAggregate: true));
            return;
        }

        long total = dir.Bytes;
        if (total <= 0)
            return;

        double scale = (double)rect.Width * rect.Height / total;

        // Children are sorted descending, so once one falls below the minimum
        // tile area every remaining one does too — collapse them into a single
        // pseudo-item laid out as one aggregate tile.
        var items = new List<(SpaceNode? Node, double Area)>(Math.Min(children.Length, 48));
        long restBytes = total;
        foreach (var c in children)
        {
            if (c.Bytes <= 0)
                break;
            double area = c.Bytes * scale;
            if ((area < minTileArea && items.Count > 0) || items.Count == 47)
                break;
            items.Add((c, area));
            restBytes -= c.Bytes;
        }
        if (restBytes > 0)
            items.Add((null, restBytes * scale));

        Squarify(dir, items, rect, tiles);
    }

    private static void Squarify(
        SpaceNode dir, List<(SpaceNode? Node, double Area)> items, RectangleF rect, List<Tile> tiles)
    {
        int start = 0;
        while (start < items.Count)
        {
            double shortSide = Math.Min(rect.Width, rect.Height);
            if (shortSide < 1e-3)
                break;

            // Grow the row while doing so improves (does not worsen) the worst aspect ratio.
            double rowArea = items[start].Area;
            double rowMax = rowArea, rowMin = rowArea;
            int end = start + 1;
            double worst = Worst(rowArea, rowMax, rowMin, shortSide);
            while (end < items.Count)
            {
                double a = items[end].Area;
                double newArea = rowArea + a;
                double newMax = Math.Max(rowMax, a);
                double newMin = Math.Min(rowMin, a);
                double newWorst = Worst(newArea, newMax, newMin, shortSide);
                if (newWorst > worst)
                    break;
                rowArea = newArea; rowMax = newMax; rowMin = newMin; worst = newWorst;
                end++;
            }

            // Lay the row along the short side, then shrink the remaining rect.
            bool horizontal = rect.Width >= rect.Height; // row occupies a vertical strip on the left when true
            float thickness = (float)(rowArea / shortSide);
            float offset = 0;
            for (int i = start; i < end; i++)
            {
                float length = (float)(items[i].Area / rowArea * shortSide);
                var tileRect = horizontal
                    ? new RectangleF(rect.X, rect.Y + offset, thickness, length)
                    : new RectangleF(rect.X + offset, rect.Y, length, thickness);
                offset += length;

                var node = items[i].Node;
                tiles.Add(new Tile(node ?? dir, tileRect, IsAggregate: node is null));
            }

            rect = horizontal
                ? new RectangleF(rect.X + thickness, rect.Y, rect.Width - thickness, rect.Height)
                : new RectangleF(rect.X, rect.Y + thickness, rect.Width, rect.Height - thickness);
            start = end;
        }
    }

    /// <summary>Worst (largest) aspect ratio in a row, per the squarified treemap paper.</summary>
    private static double Worst(double rowArea, double maxArea, double minArea, double side)
    {
        double s2 = side * side;
        double r2 = rowArea * rowArea;
        return Math.Max(s2 * maxArea / r2, r2 / (s2 * minArea));
    }
}

