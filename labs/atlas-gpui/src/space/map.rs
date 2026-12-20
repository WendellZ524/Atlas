const LIMIT: usize = 64;

#[derive(Debug, Default)]
pub(crate) struct Tile {
    pub index: Option<usize>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub bytes: u64,
}

/// Sizes are in descending order. The last tile can represent the entire tail
/// without walking it, since the scanner already counted the directory bytes.
pub(crate) fn layout(
    sizes: impl Iterator<Item = u64>,
    total: u64,
    width: f32,
    height: f32,
) -> Vec<Tile> {
    if total == 0 || ![width, height].iter().all(|v| v.is_finite() && *v > 0.0) {
        return Vec::new();
    }

    let mut tiles = Vec::new();
    let mut remaining = total;
    for (index, size) in sizes.take(LIMIT).enumerate() {
        if size == 0 {
            break;
        }
        let merged = index == LIMIT - 1 && size < remaining;
        let bytes = if merged { remaining } else { size };
        if bytes > remaining {
            return Vec::new();
        }
        tiles.push(Tile {
            index: (!merged).then_some(index),
            bytes,
            ..Tile::default()
        });
        remaining -= bytes;
        if remaining == 0 {
            break;
        }
    }
    if !tiles.is_empty() {
        split(
            &mut tiles,
            total - remaining,
            [0.0, 0.0, 1.0, 1.0],
            [width as f64, height as f64],
        );
    }
    tiles
}

fn split(tiles: &mut [Tile], total: u64, bounds: [f64; 4], screen: [f64; 2]) {
    let [x, y, w, h] = bounds;
    if let [tile] = tiles {
        [tile.x, tile.y, tile.w, tile.h] = bounds.map(|v| v as f32);
        return;
    }

    // Split near half the bytes along the longer physical axis.
    let mut count = 1;
    let mut left = tiles[0].bytes;
    while count + 1 < tiles.len() {
        let next = left + tiles[count].bytes;
        if next.abs_diff(total - next) >= left.abs_diff(total - left) {
            break;
        }
        left = next;
        count += 1;
    }
    let right = total - left;
    // Compute both ratios independently so a byte beside a huge file survives.
    let a = left as f64 / total as f64;
    let b = right as f64 / total as f64;
    let (first, second) = if w * screen[0] >= h * screen[1] {
        ([x, y, w * a, h], [x + w * a, y, w * b, h])
    } else {
        ([x, y, w, h * a], [x, y + h * a, w, h * b])
    };
    let (head, tail) = tiles.split_at_mut(count);
    split(head, left, first, screen);
    split(tail, right, second, screen);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_coverage(tiles: &[Tile], total: u64) {
        assert_eq!(tiles.iter().map(|t| t.bytes).sum::<u64>(), total);
        for (i, t) in tiles.iter().enumerate() {
            assert!(t.x >= 0.0 && t.y >= 0.0 && t.w > 0.0 && t.h > 0.0);
            assert!(t.x + t.w <= 1.0 + f32::EPSILON && t.y + t.h <= 1.0 + f32::EPSILON);
            let fraction = t.bytes as f64 / total as f64;
            assert!(((t.w as f64 * t.h as f64) / fraction - 1.0).abs() < 1e-6);
            for u in &tiles[..i] {
                assert!(
                    t.x + t.w <= u.x + f32::EPSILON
                        || u.x + u.w <= t.x + f32::EPSILON
                        || t.y + t.h <= u.y + f32::EPSILON
                        || u.y + u.h <= t.y + f32::EPSILON
                );
            }
        }
    }

    #[test]
    fn ignores_zero_bytes_and_empty_viewports() {
        assert!(layout([0, 0].into_iter(), 0, 50.0, 50.0).is_empty());
        assert!(layout([9].into_iter(), 9, 0.0, 50.0).is_empty());
        let tiles = layout([9, 0, 0].into_iter(), 9, 50.0, 50.0);
        assert_eq!(tiles.len(), 1);
        assert_eq!(tiles[0].index, Some(0));
        check_coverage(&tiles, 9);
    }

    #[test]
    fn splits_on_longer_axis_and_preserves_area() {
        let sizes = [8, 4, 3, 1];
        let wide = layout(sizes.into_iter(), 16, 800.0, 400.0);
        let tall = layout(sizes.into_iter(), 16, 400.0, 800.0);
        assert_eq!((wide[0].w, wide[0].h), (0.5, 1.0));
        assert_eq!((tall[0].w, tall[0].h), (1.0, 0.5));
        check_coverage(&wide, 16);
        check_coverage(&tall, 16);
    }

    #[test]
    fn keeps_the_last_index_unless_more_entries_exist() {
        let exact = layout(std::iter::repeat(1), 64, 800.0, 400.0);
        assert_eq!(exact[63].index, Some(63));
        let sizes = (0..).map(|i| {
            assert!(i < 64, "walked past the visible prefix");
            1
        });
        let many = layout(sizes, 1_000_000, 800.0, 400.0);
        assert_eq!(many.len(), 64);
        assert_eq!(many[62].index, Some(62));
        assert_eq!(many[63].index, None);
        assert_eq!(many[63].bytes, 1_000_000 - 63);
        check_coverage(&many, 1_000_000);
    }

    #[test]
    fn handles_extreme_ratios_without_overflow() {
        let sizes = [u64::MAX - 3, 2, 1];
        let tiles = layout(sizes.into_iter(), u64::MAX, 1200.0, 300.0);
        assert_eq!(tiles.len(), 3);
        check_coverage(&tiles, u64::MAX);
    }
}
