//! Space opens a bounded, read-only preview. No shell associations or preview handlers run.
use crate::{Browser, thumbs};
use gpui::{prelude::*, *};
use image::ImageFormat;
use std::{
    fs::{self, OpenOptions},
    io::Read,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, Prefix},
    sync::{Arc, Mutex},
};
use windows::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
    GetDriveTypeW,
};

const MAX_TEXT: u64 = 64 * 1024;
const EDGE: u32 = 1280;
const UNSAFE_ATTRIBUTES: u32 = FILE_ATTRIBUTE_REPARSE_POINT
    | FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_RECALL_ON_OPEN
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
// A rapid sequence of close / reopen must not queue unbounded image decodes.
static DECODER: Mutex<()> = Mutex::new(());

enum Content {
    Loading,
    Info(&'static str),
    Text(SharedString),
    Image(Arc<RenderImage>),
}

pub(super) struct Preview {
    request: Arc<()>,
    name: SharedString,
    details: SharedString,
    path: SharedString,
    content: Content,
}

fn plain_text(bytes: &[u8]) -> Option<String> {
    let text = match bytes {
        [0xff, 0xfe, rest @ ..] | [0xfe, 0xff, rest @ ..] => {
            let (units, tail) = rest.as_chunks::<2>();
            if !tail.is_empty() {
                return None;
            }
            let convert = if bytes[0] == 0xff {
                u16::from_le_bytes
            } else {
                u16::from_be_bytes
            };
            char::decode_utf16(units.iter().copied().map(convert))
                .collect::<Result<String, _>>()
                .ok()?
        }
        _ => std::str::from_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
            .ok()?
            .to_owned(),
    };
    if text
        .chars()
        .any(|ch| ch.is_control() && !matches!(ch, '\t' | '\n' | '\r'))
    {
        return None;
    }
    Some(
        text.replace("\r\n", "\n")
            .replace('\r', "\n")
            .replace('\t', "    "),
    )
}

fn local_path(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    let root = [u16::from(letter), b':' as u16, b'\\' as u16, 0];
    if !path.is_absolute()
        || !matches!(
            unsafe { GetDriveTypeW(root.as_ptr()) },
            DRIVE_FIXED | DRIVE_REMOVABLE
        )
    {
        return false;
    }
    // Check parents from the drive root down before accessing the selected item.
    let parents = path.ancestors().skip(1).collect::<Vec<_>>();
    parents.into_iter().rev().all(|dir| {
        fs::symlink_metadata(dir)
            .is_ok_and(|m| m.is_dir() && m.file_attributes() & UNSAFE_ATTRIBUTES == 0)
    })
}

fn read_file(path: &Path, limit: u64) -> Result<Vec<u8>, &'static str> {
    const SKIP: &str = "链接、网络位置和离线文件只显示属性";
    const ERROR: &str = "无法读取此文件";
    const TOO_BIG: &str = "文件超过预览大小限制";
    if !local_path(path)
        || !path
            .file_name()
            .is_some_and(atlas_rust::desktop::valid_file_name)
    {
        return Err(SKIP);
    }
    let validate = |meta: fs::Metadata| {
        if !meta.is_file() || meta.file_attributes() & UNSAFE_ATTRIBUTES != 0 {
            Err(SKIP)
        } else if meta.len() > limit {
            Err(TOO_BIG)
        } else {
            Ok(meta.len() as usize)
        }
    };
    validate(fs::symlink_metadata(path).map_err(|_| ERROR)?)?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL)
        .open(path)
        .map_err(|_| ERROR)?;
    let size = validate(file.metadata().map_err(|_| ERROR)?)?;
    let mut bytes = Vec::with_capacity(size);
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ERROR)?;
    if bytes.len() as u64 > limit {
        return Err(TOO_BIG);
    }
    Ok(bytes)
}

fn load(path: &Path) -> Result<Content, &'static str> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some(format @ (ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP)) =
        ImageFormat::from_extension(&ext)
    {
        let _slot = DECODER
            .try_lock()
            .map_err(|_| "正在处理另一张图片，请稍后重试")?;
        let bytes = read_file(path, thumbs::MAX_BYTES)?;
        let image = thumbs::decode(&bytes, format, EDGE).ok_or("图片损坏或分辨率超过限制")?;
        return Ok(Content::Image(Arc::new(image)));
    }
    if !matches!(
        ext.as_str(),
        "txt"
            | "md"
            | "log"
            | "csv"
            | "tsv"
            | "json"
            | "toml"
            | "yaml"
            | "yml"
            | "ini"
            | "xml"
            | "html"
            | "css"
            | "js"
            | "ts"
            | "py"
            | "rs"
            | "cs"
            | "c"
            | "cpp"
            | "h"
            | "java"
            | "go"
            | "ps1"
            | "sh"
            | "sql"
            | "gitignore"
            | ""
    ) {
        return Err("此类型仅显示文件属性");
    }
    let bytes = read_file(path, MAX_TEXT)?;
    let text = plain_text(&bytes).ok_or("二进制内容或不支持的文本编码")?;
    if text.is_empty() {
        return Err("空文件");
    }
    if text.lines().take(1025).count() > 1024 || text.lines().any(|line| line.len() > 4096) {
        return Err("文本行数或单行长度超过预览限制");
    }
    Ok(Content::Text(text.into()))
}

impl Browser {
    pub(super) fn release_preview(&mut self, cx: &mut App) {
        if let Some(Preview {
            content: Content::Image(image),
            ..
        }) = self.preview.take()
        {
            cx.drop_image(image, None);
        }
    }

    pub(super) fn preview_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke;
        let space = key.key == "space" && key.modifiers == Modifiers::default();
        if self.preview.is_some() {
            if !event.is_held && (space || key.key == "escape") {
                self.release_preview(cx);
                cx.notify();
            }
            cx.stop_propagation();
            return true;
        }
        if !space
            || event.is_held
            || !self.focus.is_focused(window)
            || self.pending.is_some()
            || self.multi.len() > 1
        {
            return false;
        }
        let Some(&index) = self.selected.and_then(|i| self.visible.get(i)) else {
            return false;
        };
        let entry = self.listing.entry(index);
        let path = self.path.join(&entry.name);
        let size = if entry.directory {
            String::new()
        } else {
            format!("  ·  {}", crate::places::bytes(entry.bytes))
        };
        let request = Arc::new(());
        self.preview = Some(Preview {
            request: request.clone(),
            name: entry.name.to_string_lossy().into_owned().into(),
            details: format!(
                "{}{size}  ·  修改于 {}",
                entry.cell(1).to_string_lossy(),
                entry.cell(3).to_string_lossy()
            )
            .into(),
            path: path.display().to_string().into(),
            content: if entry.directory {
                Content::Info("文件夹属性")
            } else {
                Content::Loading
            },
        });
        if !entry.directory {
            let job = cx.background_spawn(async move { load(&path).unwrap_or_else(Content::Info) });
            cx.spawn(async move |this, cx| {
                let content = job.await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(active) = &mut this.preview
                        && Arc::ptr_eq(&request, &active.request)
                    {
                        active.content = content;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.stop_propagation();
        cx.notify();
        true
    }

    pub(super) fn preview_view(
        &self,
        preview: &Preview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.probe {
            let kind = match preview.content {
                Content::Loading => "loading",
                Content::Info(_) => "info",
                Content::Text(_) => "text",
                Content::Image(_) => "image",
            };
            window.on_next_frame(move |w, _| {
                w.set_window_title(&format!("Atlas GPUI | preview={kind}"))
            });
        }
        let body = div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .rounded(px(10.))
            .bg(rgb(0xf3f7f7))
            .p(px(16.));
        let center = |s: Div| {
            s.flex()
                .items_center()
                .justify_center()
                .text_color(rgb(0x4c6870))
        };
        let body = match &preview.content {
            Content::Image(image) => body
                .child(
                    img(image.clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
                .into_any_element(),
            Content::Text(text) => body
                .id("preview-text")
                .overflow_y_scroll()
                .font_family("Consolas")
                .line_height(px(22.))
                .child(text.clone())
                .into_any_element(),
            Content::Info(reason) => center(body).child(*reason).into_any_element(),
            Content::Loading => center(body).child("正在读取…").into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .p(px(22.))
            .gap(px(14.))
            .font_family("Microsoft YaHei UI")
            .text_size(px(14.))
            .bg(rgb(0xffffff))
            .text_color(rgb(0x1a343b))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(19.))
                            .child(preview.name.clone()),
                    )
                    .child(
                        div()
                            .id("close-preview")
                            .flex_none()
                            .cursor_pointer()
                            .px(px(12.))
                            .py(px(6.))
                            .rounded(px(7.))
                            .text_color(rgb(0x007668))
                            .bg(rgb(0xe3f4ef))
                            .hover(|s| s.bg(rgb(0xd8efeb)))
                            .child("关闭  Esc")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.release_preview(cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .truncate()
                    .text_color(rgb(0x637981))
                    .child(preview.details.clone()),
            )
            .child(body)
            .child(
                div()
                    .flex_none()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(rgb(0x637981))
                    .child(preview.path.clone()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Content, EDGE, MAX_TEXT, load, local_path, plain_text, read_file};
    use std::{fs, path::Path};

    #[test]
    fn unicode_and_binary_are_distinct() {
        assert_eq!(plain_text(b"\xef\xbb\xbfok\r\n").as_deref(), Some("ok\n"));
        assert_eq!(plain_text(&[0xff, 0xfe, 0x2d, 0x4e]).as_deref(), Some("中"));
        assert_eq!(plain_text(&[0xfe, 0xff, 0x4e, 0x2d]).as_deref(), Some("中"));
        assert!(plain_text(&[0xfe, 0xff, 0x4e]).is_none());
        assert!(plain_text(b"MZ\0binary").is_none());
        assert!(plain_text(&[0xff, 0x80]).is_none());
        assert!(!local_path(Path::new(r"\\server\share\text.txt")));
    }

    #[test]
    fn bounded_text_and_pictures_never_fall_through_to_open() {
        let root = crate::test_directory();
        let note = root.join("示例.txt");
        fs::write(&note, "中文").unwrap();
        assert!(matches!(load(&note),Ok(Content::Text(value)) if value.as_ref()=="中文"));
        fs::File::create(&note)
            .unwrap()
            .set_len(MAX_TEXT + 1)
            .unwrap();
        assert!(load(&note).is_err());
        assert!(read_file(&root, MAX_TEXT).is_err());
        assert!(load(&root.join("binary.exe")).is_err());
        let picture = root.join("示例.png");
        image::GrayImage::new(EDGE * 2, 40).save(&picture).unwrap();
        let Ok(Content::Image(rendered)) = load(&picture) else {
            panic!("PNG rejected")
        };
        assert_eq!(rendered.as_bytes(0).unwrap().len(), EDGE as usize * 20 * 4);
        image::GrayImage::new(8193, 1).save(&picture).unwrap();
        assert!(load(&picture).is_err());
        fs::remove_file(&note).unwrap();
        fs::remove_file(&picture).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
