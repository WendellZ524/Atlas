use gpui::{App, AppContext, Context, RenderImage};
use image::{DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits};
use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{Cursor, Read},
    os::windows::fs::MetadataExt,
    path::Path,
    sync::Arc,
};

const EDGE: u32 = 192;
const MAX_BYTES: u64 = 12 * 1024 * 1024;
const MAX_PIXELS: u64 = 16_000_000;
const CAPACITY: usize = 128;
const PARALLEL: usize = 2;

#[derive(Default)]
pub struct Thumbnails {
    generation: u64,
    requested: usize,
    pub decoded: usize,
    pub failed: usize,
    pending: Vec<(u64, usize)>,
    // Keep failures too, so corrupt files don't trigger continuous retries.
    cache: VecDeque<(usize, Option<Arc<RenderImage>>)>,
}

impl Thumbnails {
    pub fn clear(&mut self, cx: &mut App) {
        self.generation += 1;
        // Old jobs still occupy worker slots until they finish.
        for (_, image) in self.cache.drain(..) {
            if let Some(image) = image {
                cx.drop_image(image, None);
            }
        }
    }

    pub fn preview(&self, id: usize) -> Option<Arc<RenderImage>> {
        self.cache.iter().find(|(key, _)| *key == id)?.1.clone()
    }

    pub fn count(&self) -> usize {
        self.cache.iter().filter(|(_, img)| img.is_some()).count()
    }
}

impl crate::Browser {
    pub(super) fn request_thumbnail(&mut self, id: usize, cx: &mut Context<Self>) {
        let thumbs = &mut self.thumbs;
        let entry = self.listing.entry(id);
        if entry.directory || !(1..=MAX_BYTES).contains(&entry.bytes) {
            return;
        }
        let Some(format) = Path::new(&entry.name)
            .extension()
            .and_then(ImageFormat::from_extension)
        else {
            return;
        };
        if !matches!(
            format,
            ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
        ) {
            return;
        }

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
        if let Some(index) = thumbs.cache.iter().position(|(key, _)| *key == id) {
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
        let job = cx.background_spawn(async move { load(&path, format) });
        cx.spawn(async move |this, cx| {
            let image = job.await;
            let _ = this.update(cx, |this, cx| {
                let thumbs = &mut this.thumbs;
                thumbs.pending.retain(|k| *k != key);
                if thumbs.generation == key.0 {
                    if thumbs.cache.len() >= CAPACITY
                        && let Some((_, Some(old))) = thumbs.cache.pop_front()
                    {
                        cx.drop_image(old, None);
                    }
                    if image.is_some() {
                        thumbs.decoded += 1;
                    } else {
                        thumbs.failed += 1;
                    }
                    thumbs.cache.push_back((id, image));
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
    decode(&bytes, format).map(Arc::new)
}

fn decode(bytes: &[u8], format: ImageFormat) -> Option<RenderImage> {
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
    if width > EDGE || height > EDGE {
        image = image.thumbnail(EDGE, EDGE);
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
    fn png_scales_proportionally_and_uses_gpui_channel_order() {
        let source = image::RgbaImage::from_pixel(384, 128, image::Rgba([213, 11, 3, 255]));
        let mut bytes = Cursor::new(Vec::new());
        source.write_to(&mut bytes, ImageFormat::Png).unwrap();
        let result = decode(bytes.get_ref(), ImageFormat::Png).unwrap();
        let data = result.as_bytes(0).unwrap();
        assert_eq!(data.len(), 192 * 64 * 4);
        assert_eq!(&data[..4], &[3, 11, 213, 255]);
    }

    #[test]
    fn rejects_corrupt_files_and_oversized_headers() {
        for format in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::WebP] {
            assert!(decode(b"not an image", format).is_none());
        }
        let mut bytes = Cursor::new(Vec::new());
        image::GrayImage::new(8193, 1)
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        assert!(decode(bytes.get_ref(), ImageFormat::Png).is_none());
    }
}
