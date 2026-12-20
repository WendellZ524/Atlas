use crate::icons;
use gpui::{App, AppContext, Context, RenderImage};
use image::{DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits};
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

    fn load(self, path: &Path) -> Option<Arc<RenderImage>> {
        match self {
            Self::Photo(format) => load(path, format),
            Self::Icon(kind) => icons::load(path, kind).map(Arc::new),
        }
    }
}

struct Preview {
    id: usize,
    icon: bool,
    image: Option<Arc<RenderImage>>,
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
            if let Some(image) = item.image {
                cx.drop_image(image, None);
            }
        }
    }

    pub fn preview(&self, id: usize, grid: bool) -> Option<(Arc<RenderImage>, bool)> {
        let p = self.cache.iter().find(|p| p.id == id && (grid || p.icon))?;
        Some((p.image.clone()?, p.icon))
    }

    pub fn count(&self) -> usize {
        self.cache
            .iter()
            .filter(|p| !p.icon && p.image.is_some())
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
    pub(super) fn request_thumbnail(&mut self, id: usize, cx: &mut Context<Self>) {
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
        if let Some(index) = thumbs.cache.iter().position(|p| p.id == id) {
            let item = thumbs.cache.remove(index).unwrap();
            thumbs.cache.push_back(item);
            return;
        }
        // No backlog. On completion the next paint requests only currently visible rows.
        let key = (thumbs.generation, id);
        if thumbs.pending.len() >= PARALLEL || thumbs.pending.contains(&key) {
            return;
        }
        let path = self.path.join(&entry.name);
        thumbs.pending.push(key);
        let job = cx.background_spawn(async move { source.load(&path) });
        cx.spawn(async move |this, cx| {
            let image = job.await;
            let _ = this.update(cx, |this, cx| {
                let thumbs = &mut this.thumbs;
                thumbs.pending.retain(|k| *k != key);
                if thumbs.generation == key.0 {
                    if thumbs.cache.len() >= CAPACITY
                        && let Some(old) = thumbs.cache.pop_front().and_then(|item| item.image)
                    {
                        cx.drop_image(old, None);
                    }
                    let icon = matches!(source, Source::Icon(_));
                    match (icon, image.is_some()) {
                        (true, true) => thumbs.icons += 1,
                        (true, false) => thumbs.icon_failed += 1,
                        (false, true) => thumbs.decoded += 1,
                        (false, false) => thumbs.failed += 1,
                    }
                    let probe_hash = if this.probe && icon {
                        image
                            .as_ref()
                            .and_then(|img| img.as_bytes(0))
                            .map(|pixels| {
                                let mut hasher = DefaultHasher::new();
                                pixels.hash(&mut hasher);
                                hasher.finish()
                            })
                    } else {
                        None
                    };
                    thumbs.cache.push_back(Preview {
                        id,
                        icon,
                        image,
                        probe_hash,
                    });
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn load(path: &Path, format: ImageFormat) -> Option<Arc<RenderImage>> {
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
    decode(&bytes, format, EDGE).map(Arc::new)
}

pub(super) fn decode(bytes: &[u8], format: ImageFormat, edge: u32) -> Option<RenderImage> {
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
    Some(RenderImage::new([Frame::new(rgba)]))
}

#[cfg(test)]
mod tests {
    use super::*;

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
