use crate::icons;
use gpui::{App, AppContext, Context, RenderImage, Window};
use image::{DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage};
use std::{
    collections::{HashSet, VecDeque},
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io::{Cursor, Read},
    os::windows::fs::MetadataExt,
    path::Path,
    sync::Arc,
};

const EDGE: u32 = 192;
pub(super) const MAX_BYTES: u64 = 12 * 1024 * 1024;
const MAX_PIXELS: u64 = 16_000_000;
const CAPACITY: usize = 128;
const PARALLEL: usize = 2;
// Keep a short zoom history on the CPU. This holds a typical viewport of
// 192px tiles, never the decoded full-size user photographs.
const ZOOM_BYTES: usize = 5 * 1024 * 1024;

// Shared with the layout. Sizes are in logical pixels until the request is queued.
pub(super) fn slot(zoom: u8, icon: bool) -> (f32, f32) {
    match (zoom, icon) {
        (0 | 1, _) => (18., 18.),
        (2, _) => (48., 48.),
        (4, true) => (128., 128.),
        (4, false) => (170., 142.),
        (_, true) => (72., 72.),
        (_, false) => (114., 91.),
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Raster {
    width: u32,
    height: u32,
}

impl Raster {
    fn for_view(zoom: u8, icon: bool, scale: f32) -> Self {
        let (width, height) = slot(zoom, icon);
        let edge = if icon { icons::EDGE } else { EDGE };
        let pixels = |v: f32| ((v * scale).ceil() as u32).clamp(1, edge);
        // Preserve the original source at maximum zoom, including its exact aspect ratio.
        if zoom == 4 || pixels(width) == edge {
            Self {
                width: edge,
                height: edge,
            }
        } else {
            Self {
                width: pixels(width),
                height: pixels(height),
            }
        }
    }

    fn covers(self, requested: Self) -> bool {
        self.width >= requested.width && self.height >= requested.height
    }

    // Match D3D11's linear sampling at pixel centers, after the same initial
    // downsample and EXIF transform. Upload only the resulting BGRA tile.
    fn fit(self, source: &RgbaImage) -> Option<RgbaImage> {
        let (w, h) = source.dimensions();
        if w <= self.width && h <= self.height {
            return None;
        }
        let ratio = (self.width as f32 / w as f32).min(self.height as f32 / h as f32);
        // GPUI snaps the two edges of a centered image independently. Rounding
        // just its length can lose one scanline (e.g. 192x108 in a 114x91 slot).
        let span = |extent: u32, available: u32| {
            let length = extent as f32 * ratio;
            let start = (available as f32 - length) * 0.5;
            ((start + length).round() - start.round()).max(1.) as u32
        };
        let width = span(w, self.width);
        let height = span(h, self.height);
        if width < 2 || height < 2 {
            return None;
        }
        Some(RgbaImage::from_fn(width, height, |x, y| {
            let u = (x as f32 + 0.5) / width as f32;
            let v = (y as f32 + 0.5) / height as f32;
            image::imageops::sample_bilinear(source, u, v).unwrap()
        }))
    }
}

#[derive(Clone, Copy)]
enum Source {
    Photo(ImageFormat),
    Icon(icons::Kind),
}

impl Source {
    fn for_entry(path: &Path, length: u64, grid: bool) -> Option<Self> {
        if let Some(kind) = icons::Kind::from_path(path) {
            return Some(Self::Icon(kind));
        }
        if !grid || !(1..=MAX_BYTES).contains(&length) {
            return None;
        }
        match ImageFormat::from_extension(path.extension()?)? {
            format @ (ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP) => {
                Some(Self::Photo(format))
            }
            _ => None,
        }
    }

    fn load(self, path: &Path, raster: Raster) -> Option<Tile> {
        let pixels = match self {
            Self::Photo(format) => load(path, format),
            Self::Icon(kind) => icons::load(path, kind),
        }?;
        Some(Tile::new(pixels, raster))
    }
}

struct Tile {
    image: Arc<RenderImage>,
    original: Option<RgbaImage>,
    raster: Raster,
}

impl Tile {
    const FULL: Raster = Raster {
        width: EDGE,
        height: EDGE,
    };

    fn new(source: RgbaImage, raster: Raster) -> Self {
        let (pixels, original, raster) = match raster.fit(&source) {
            Some(small) => (small, Some(source), raster),
            None => (source, None, Self::FULL),
        };
        Self {
            image: Arc::new(RenderImage::new([Frame::new(pixels)])),
            original,
            raster,
        }
    }

    fn upgrade(&mut self, requested: Raster) -> Option<Arc<RenderImage>> {
        if self.raster.covers(requested) {
            return None;
        }
        let full = self.original.take()?;
        let old = std::mem::replace(self, Self::new(full, Self::FULL));
        Some(old.image)
    }
}

struct Preview {
    id: usize,
    icon: bool,
    tile: Option<Tile>,
    probe_hash: Option<u64>,
}

#[derive(Default)]
pub struct Thumbnails {
    generation: u64,
    requested: usize,
    pub decoded: usize,
    pub failed: usize,
    icons: usize,
    icon_failed: usize,
    pending: Vec<(u64, usize)>,
    // Keep failures too, so corrupt files don't trigger continuous retries.
    cache: VecDeque<Preview>,
}

impl Thumbnails {
    pub fn clear(&mut self, cx: &mut App) {
        self.generation += 1;
        // Old jobs still occupy worker slots until they finish.
        for item in self.cache.drain(..) {
            if let Some(tile) = item.tile {
                cx.drop_image(tile.image, None);
            }
        }
    }

    pub fn preview(&self, id: usize, grid: bool) -> Option<(Arc<RenderImage>, bool)> {
        let p = self.cache.iter().find(|p| p.id == id && (grid || p.icon))?;
        Some((p.tile.as_ref()?.image.clone(), p.icon))
    }

    fn trim_originals(&mut self) {
        let mut remaining = ZOOM_BYTES;
        for item in self.cache.iter_mut().rev() {
            if let Some(tile) = &mut item.tile
                && let Some(pixels) = &tile.original
            {
                let bytes = pixels.as_raw().len();
                if bytes <= remaining {
                    remaining -= bytes;
                } else {
                    tile.original = None;
                }
            }
        }
    }

    // Promote already decoded tiles before building the first enlarged frame.
    // Entries outside the byte budget use the normal asynchronous loader.
    pub(super) fn prepare_zoom(&mut self, zoom: u8, window: &mut Window, cx: &mut App) {
        let scale = window.scale_factor();
        let photo = Raster::for_view(zoom, false, scale);
        let icon = Raster::for_view(zoom, true, scale);
        for item in &mut self.cache {
            if let Some(tile) = &mut item.tile
                && let Some(old) = tile.upgrade(if item.icon { icon } else { photo })
            {
                cx.drop_image(old, Some(window));
            }
        }
    }

    pub fn count(&self) -> usize {
        self.cache
            .iter()
            .filter(|p| !p.icon && p.tile.is_some())
            .count()
    }

    pub fn icon_report(&self) -> String {
        let unique = self
            .cache
            .iter()
            .filter_map(|p| p.probe_hash)
            .collect::<HashSet<_>>()
            .len();
        format!(
            " | icons={} | iconfailed={} | unique={unique}",
            self.icons, self.icon_failed
        )
    }
}

impl crate::Browser {
    pub(super) fn request_thumbnail(&mut self, id: usize, scale: f32, cx: &mut Context<Self>) {
        let thumbs = &mut self.thumbs;
        let entry = self.listing.entry(id);
        if entry.directory {
            return;
        }
        let Some(source) = Source::for_entry(Path::new(&entry.name), entry.bytes, self.grid) else {
            return;
        };

        // A large viewport can fit more thumbnails than our LRU. Budget the current
        // paint so its last rows never evict the first and cause an endless repaint.
        if thumbs.requested == 0 {
            let browser = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = browser.update(cx, |this, _| this.thumbs.requested = 0);
            });
        }
        if thumbs.requested >= CAPACITY {
            return;
        }
        thumbs.requested += 1;
        let icon = matches!(source, Source::Icon(_));
        let raster = Raster::for_view(self.zoom, icon, scale);
        if let Some(index) = thumbs.cache.iter().position(|p| p.id == id) {
            let item = thumbs.cache.remove(index).unwrap();
            let ready = item
                .tile
                .as_ref()
                .is_none_or(|tile| tile.raster.covers(raster));
            thumbs.cache.push_back(item);
            if ready {
                return;
            }
            // The previous tile remains visible until its replacement is ready.
        }
        // No backlog. On completion the next paint requests only currently visible rows.
        let key = (thumbs.generation, id);
        if thumbs.pending.len() >= PARALLEL || thumbs.pending.contains(&key) {
            return;
        }
        let path = self.path.join(&entry.name);
        thumbs.pending.push(key);
        let job = cx.background_spawn(async move { source.load(&path, raster) });
        cx.spawn(async move |this, cx| {
            let tile = job.await;
            let _ = this.update(cx, |this, cx| {
                let thumbs = &mut this.thumbs;
                thumbs.pending.retain(|k| *k != key);
                if thumbs.generation == key.0 {
                    match (icon, tile.is_some()) {
                        (true, true) => thumbs.icons += 1,
                        (true, false) => thumbs.icon_failed += 1,
                        (false, true) => thumbs.decoded += 1,
                        (false, false) => thumbs.failed += 1,
                    }
                    let probe_hash = if this.probe && icon {
                        tile.as_ref()
                            .and_then(|tile| tile.image.as_bytes(0))
                            .map(|pixels| {
                                let mut hasher = DefaultHasher::new();
                                pixels.hash(&mut hasher);
                                hasher.finish()
                            })
                    } else {
                        None
                    };
                    let mut preview = Preview {
                        id,
                        icon,
                        tile,
                        probe_hash,
                    };
                    let old = if let Some(i) = thumbs.cache.iter().position(|p| p.id == id) {
                        thumbs.cache.remove(i)
                    } else if thumbs.cache.len() >= CAPACITY {
                        thumbs.cache.pop_front()
                    } else {
                        None
                    };
                    if let Some(old) = old {
                        if old.id == id && preview.tile.is_none() {
                            // The file might have gone offline during zoom. Keep
                            // the last successful image without retrying every frame.
                            preview = old;
                            if let Some(tile) = &mut preview.tile {
                                tile.raster = raster;
                            }
                        } else if let Some(tile) = old.tile {
                            cx.drop_image(tile.image, None);
                        }
                    }
                    thumbs.cache.push_back(preview);
                    thumbs.trim_originals();
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn load(path: &Path, format: ImageFormat) -> Option<RgbaImage> {
    let meta = fs::symlink_metadata(path).ok()?;
    // Avoid following reparse points or fetching offline cloud placeholders.
    if !meta.is_file()
        || meta.file_attributes() & (0x400 | 0x1000 | 0x400000) != 0
        || meta.len() > MAX_BYTES
    {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    File::open(path)
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    decode_bgra(&bytes, format, EDGE)
}

pub(super) fn decode(bytes: &[u8], format: ImageFormat, edge: u32) -> Option<RenderImage> {
    Some(RenderImage::new([Frame::new(decode_bgra(
        bytes, format, edge,
    )?)]))
}

fn decode_bgra(bytes: &[u8], format: ImageFormat, edge: u32) -> Option<RgbaImage> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    if width == 0
        || height == 0
        || u64::from(width) * u64::from(height) > MAX_PIXELS
        || decoder.total_bytes() > 64 * 1024 * 1024
    {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    if width > edge || height > edge {
        image = image.thumbnail(edge, edge);
    }
    image.apply_orientation(orientation);
    let mut rgba = image.into_rgba8();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2); // GPUI's atlas expects BGRA.
    }
    Some(rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centered_tiles_keep_the_displayed_extent_and_bgra() {
        let grid = Raster::for_view(3, false, 1.);
        for (w, h, size) in [
            (192, 192, (91, 91)),
            (192, 108, (114, 65)),
            (108, 192, (52, 91)),
            (192, 120, (114, 71)),
            (18, 9, (18, 9)),
            (192, 1, (192, 1)),
        ] {
            let color = image::Rgba([191, 2, 114, 27]);
            let source = RgbaImage::from_pixel(w, h, color);
            let result = grid.fit(&source).unwrap_or(source);
            assert_eq!(result.dimensions(), size);
            assert!(result.pixels().all(|p| *p == color));
        }
    }

    #[test]
    fn zoom_or_dpi_increase_requires_an_upgrade_but_never_upscales_the_source() {
        for icon in [true, false] {
            let large = Raster::for_view(3, icon, 1.);
            let maximum = Raster::for_view(4, icon, 1.);
            assert!(!large.covers(maximum));
            assert!(maximum.covers(large));
            assert!(large.covers(Raster::for_view(2, icon, 1.5)));
            assert!(!large.covers(Raster::for_view(3, icon, 1.25)));
            assert_eq!(Raster::for_view(3, icon, 2.), maximum);
            let edge = if icon { icons::EDGE } else { EDGE };
            let source =
                RgbaImage::from_fn(edge, edge, |x, y| image::Rgba([x as u8, y as u8, 8, 255]));
            assert!(maximum.fit(&source).is_none());
        }
        assert_eq!(Raster::for_view(0, true, 1.25).width, 23);
    }

    #[test]
    fn zoom_history_is_bounded_and_promotes_the_original_without_io() {
        let mut thumbnails = Thumbnails::default();
        let grid = Raster::for_view(3, false, 1.);
        for id in 0..40 {
            thumbnails.cache.push_back(Preview {
                id,
                icon: false,
                probe_hash: None,
                tile: Some(Tile::new(
                    RgbaImage::from_pixel(EDGE, EDGE, image::Rgba([id as u8, 6, 3, 255])),
                    grid,
                )),
            });
        }
        thumbnails.trim_originals();
        assert_eq!(thumbnails.count(), 40);
        let bytes: usize = thumbnails
            .cache
            .iter()
            .filter_map(|p| p.tile.as_ref()?.original.as_ref())
            .map(|img| img.as_raw().len())
            .sum();
        assert!(bytes <= ZOOM_BYTES);
        assert!(
            thumbnails.cache[0]
                .tile
                .as_ref()
                .unwrap()
                .original
                .is_none()
        );
        let latest = thumbnails.cache.back_mut().unwrap().tile.as_mut().unwrap();
        assert!(latest.upgrade(grid).is_none());
        let previous = latest.upgrade(Tile::FULL).unwrap();
        assert_eq!(previous.as_bytes(0).unwrap().len(), 91 * 91 * 4);
        let full = latest.image.as_bytes(0).unwrap();
        assert_eq!(full.len(), 192 * 192 * 4);
        assert_eq!(&full[..4], &[39, 6, 3, 255]);
        assert!(latest.upgrade(Tile::FULL).is_none());
    }

    #[test]
    fn program_icons_ignore_photo_limits_and_pictures_stay_grid_only() {
        for name in ["test.ExE", "示例.LNK", "test.URL", "test.ICO"] {
            for grid in [false, true] {
                assert!(matches!(
                    Source::for_entry(Path::new(name), MAX_BYTES + 1, grid),
                    Some(Source::Icon(_))
                ));
            }
        }
        let photo = Path::new("test.png");
        assert!(Source::for_entry(photo, MAX_BYTES + 1, true).is_none());
        assert!(Source::for_entry(photo, 100, false).is_none());
        assert!(matches!(
            Source::for_entry(photo, 100, true),
            Some(Source::Photo(_))
        ));
        assert!(Source::for_entry(Path::new("fake.exe.txt"), 100, true).is_none());
    }

    #[test]
    fn png_scales_proportionally_and_uses_gpui_channel_order() {
        let source = image::RgbaImage::from_pixel(384, 128, image::Rgba([213, 11, 3, 255]));
        let mut bytes = Cursor::new(Vec::new());
        source.write_to(&mut bytes, ImageFormat::Png).unwrap();
        let result = decode(bytes.get_ref(), ImageFormat::Png, EDGE).unwrap();
        let data = result.as_bytes(0).unwrap();
        assert_eq!(data.len(), 192 * 64 * 4);
        assert_eq!(&data[..4], &[3, 11, 213, 255]);
    }

    #[test]
    fn rejects_corrupt_files_and_oversized_headers() {
        for format in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::WebP] {
            assert!(decode(b"not an image", format, EDGE).is_none());
        }
        let mut bytes = Cursor::new(Vec::new());
        image::GrayImage::new(8193, 1)
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        assert!(decode(bytes.get_ref(), ImageFormat::Png, EDGE).is_none());
    }
}
