use super::{Action, Browser};
use gpui::{prelude::*, *};
use std::path::Path;

const INK: u32 = 0x1a343b;
const TEAL: u32 = 0x007668;
const MUTED: u32 = 0x637981;
const LINE: u32 = 0xe4ebeb;
const RAIL: u32 = 0xf3f7f7;
const SELECT: u32 = 0xd8efeb;

fn row() -> Div {
    div().flex().items_center()
}

fn glyph(symbol: &'static str, size: f32, color: u32) -> Div {
    div()
        .font_family("Segoe Fluent Icons")
        .text_size(px(size))
        .line_height(px(size + 5.))
        .text_color(rgb(color))
        .child(symbol)
}

fn label(text: impl Into<SharedString>, size: f32, color: u32) -> Div {
    div()
        .truncate()
        .text_size(px(size))
        .text_color(rgb(color))
        .child(text.into())
}

fn pictogram(path: &Path, directory: bool, large: bool) -> Div {
    let sz = if large { 54. } else { 17. };
    if directory {
        let scale = if large { 3.8 } else { 1. };
        let rect = |x: f32, y: f32, w: f32, h: f32, c| {
            div()
                .absolute()
                .left(px(x * scale))
                .top(px(y * scale))
                .w(px(w * scale))
                .h(px(h * scale))
                .rounded(px(1.8 * scale))
                .bg(rgb(c))
        };
        return div()
            .relative()
            .w(px(18. * scale))
            .h(px(16. * scale))
            .child(rect(0., 1., 8., 6., 0xe79828))
            .child(rect(0., 3., 18., 12., 0xe79828))
            .child(rect(1.4, 4., 15.2, 6., 0xfff3cd))
            .child(rect(0., 5.5, 18., 9.5, 0xffc559));
    }
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let (symbol, color) = match ext.as_str() {
        "jpg" | "jpeg" | "png" | "webp" | "bmp" | "gif" => ("\u{eb9f}", 0x9870bf),
        "mp4" | "webm" | "mov" => ("\u{e714}", 0xb36e95),
        "rs" | "ts" | "cs" | "js" | "ps1" | "html" => ("\u{e943}", TEAL),
        "pdf" => ("\u{ea90}", 0xc55b43),
        "zip" | "7z" | "rar" => ("\u{f012}", 0xc18a32),
        _ => ("\u{e8a5}", 0x5785ab),
    };
    glyph(symbol, sz, color)
}

impl Browser {
    fn button(
        &self,
        id: &'static str,
        symbol: &'static str,
        action: Action,
        enabled: bool,
        active: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        row()
            .id(id)
            .justify_center()
            .size(px(31.))
            .rounded(px(6.))
            .when(active, |s| s.bg(rgb(0xffffff)).shadow_sm())
            .when(enabled, |s| {
                s.cursor_pointer().hover(|s| s.bg(rgb(0xe1edeb))).on_click(
                    cx.listener(move |this, _, window, cx| this.act(action.clone(), window, cx)),
                )
            })
            .child(glyph(
                symbol,
                15.,
                if active {
                    TEAL
                } else if enabled {
                    INK
                } else {
                    0xb0bfc1
                },
            ))
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rail = div()
            .id("places")
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(192.))
            .h_full()
            .bg(rgb(RAIL))
            .px(px(12.))
            .border_r_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .h(px(69.))
                    .px(px(10.))
                    .gap(px(11.))
                    .child(
                        row()
                            .size(px(31.))
                            .rounded(px(9.))
                            .justify_center()
                            .bg(rgb(TEAL))
                            .child(glyph("\u{e81e}", 19., 0xffffff)),
                    )
                    .child(
                        div()
                            .font_family("Segoe UI")
                            .text_size(px(22.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Atlas"),
                    ),
            );
        for (i, crate::places::Place { icon, name, path }) in self.shortcuts.iter().enumerate() {
            if i == 0 || i == 5 {
                rail = rail.child(
                    label(if i == 0 { "快速访问" } else { "此电脑" }, 12., MUTED)
                        .ml(px(12.))
                        .mt(px(if i == 0 { 11. } else { 26. }))
                        .mb(px(9.)),
                );
            }
            let active = path == &self.path;
            let target = path.clone();
            rail = rail.child(
                row()
                    .id(("shortcut", i))
                    .px(px(13.))
                    .mb(px(3.))
                    .h(px(37.))
                    .flex_none()
                    .gap(px(13.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(0xe5efed)))
                    .when(active, |s| s.bg(rgb(SELECT)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.act(Action::Go(target.clone()), window, cx)
                    }))
                    .child(glyph(icon, 16., if active { TEAL } else { 0x526e75 }))
                    .child(name.clone()),
            );
        }
        rail.child(div().flex_1()).child(
            row()
                .px(px(11.))
                .gap(px(9.))
                .h(px(51.))
                .child(glyph("\u{e72e}", 14., MUTED))
                .child(label("只读预览", 12., MUTED)),
        )
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        row()
            .h(px(66.))
            .flex_none()
            .gap(px(4.))
            .child(self.button(
                "back",
                "\u{e72b}",
                Action::Back,
                !self.back.is_empty(),
                false,
                cx,
            ))
            .child(self.button(
                "forward",
                "\u{e72a}",
                Action::Forward,
                !self.forward.is_empty(),
                false,
                cx,
            ))
            .child(self.button(
                "up",
                "\u{e74a}",
                Action::Up,
                self.path.parent().is_some(),
                false,
                cx,
            ))
            .child(self.button("reload", "\u{e72c}", Action::Reload, true, false, cx))
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .h(px(34.))
                    .mx(px(8.))
                    .px(px(12.))
                    .gap(px(10.))
                    .border_1()
                    .border_color(rgb(0xd6e0e1))
                    .rounded(px(7.))
                    .bg(rgb(0xf9fbfb))
                    .child(glyph("\u{e8b7}", 15., TEAL))
                    .child(label(self.path.display().to_string(), 13., INK).flex_1()),
            )
            .child(self.filter.clone())
    }

    fn heading(&self, cx: &mut Context<Self>) -> Div {
        let title = self
            .path
            .file_name()
            .unwrap_or(self.path.as_os_str())
            .to_string_lossy()
            .into_owned();
        row()
            .h(px(64.))
            .flex_none()
            .gap(px(13.))
            .child(label(title, 23., INK).font_weight(FontWeight::SEMIBOLD))
            .child(
                label(format!("{} 项", self.visible.len()), 12., TEAL)
                    .flex_none()
                    .px(px(9.))
                    .py(px(3.))
                    .rounded(px(10.))
                    .bg(rgb(0xe3f4ef)),
            )
            .child(div().flex_1())
            .child(
                row()
                    .bg(rgb(0xecf2f2))
                    .p(px(3.))
                    .gap(px(3.))
                    .rounded(px(8.))
                    .child(self.button(
                        "details",
                        "\u{e8fd}",
                        Action::Grid(false),
                        true,
                        !self.grid,
                        cx,
                    ))
                    .child(self.button(
                        "grid",
                        "\u{e80a}",
                        Action::Grid(true),
                        true,
                        self.grid,
                        cx,
                    )),
            )
    }

    fn header(&self, wide: bool) -> Div {
        row()
            .h(px(35.))
            .flex_none()
            .px(px(12.))
            .gap(px(16.))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .gap(px(7.))
                    .flex_1()
                    .child(label("名称", 12., MUTED))
                    .child(glyph("\u{e70e}", 10., TEAL)),
            )
            .when(wide, |s| s.child(label("类型", 12., MUTED).w(px(115.))))
            .child(label("大小", 12., MUTED).w(px(95.)).text_right())
            .child(label("修改日期", 12., MUTED).pl(px(18.)).w(px(177.)))
    }

    fn item(&mut self, i: usize, wide: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = self.visible[i];
        let preview = if self.grid {
            self.thumbs.preview(id)
        } else {
            None
        };
        let file = self.listing.entry(id);
        let name = file.name.to_string_lossy().into_owned();
        let selected = self.selected == Some(i);
        let base = row()
            .id(("item", i))
            .rounded(px(6.))
            .min_w_0()
            .when(selected, |s| s.bg(rgb(SELECT)))
            .when(!selected, |s| s.hover(|s| s.bg(rgb(0xf1f7f6))))
            .when(file.directory, |s| s.cursor_pointer())
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.select(i, event.click_count() >= 2, window, cx)
            }));
        let icon = pictogram(Path::new(&file.name), file.directory, self.grid);
        if self.grid {
            let preview = match preview {
                Some(data) => img(data)
                    .w(px(114.))
                    .h(px(91.))
                    .object_fit(ObjectFit::Contain)
                    .into_any_element(),
                None => icon.into_any_element(),
            };
            base.flex_col()
                .flex_none()
                .w(relative(1. / self.columns as f32))
                .h(px(144.))
                .px(px(8.))
                .pt(px(5.))
                .child(row().justify_center().h(px(103.)).child(preview))
                .child(label(name, 13., INK).max_w_full())
                .into_any_element()
        } else {
            let col = |n| file.cell(n).to_string_lossy().into_owned();
            base.w_full()
                .h(px(39.))
                .px(px(12.))
                .gap(px(16.))
                .child(
                    row()
                        .min_w_0()
                        .flex_1()
                        .gap(px(12.))
                        .child(row().justify_center().w(px(19.)).flex_none().child(icon))
                        .child(label(name, 14., INK).flex_1()),
                )
                .when(wide, |s| s.child(label(col(1), 13., MUTED).w(px(115.))))
                .child(label(col(2), 13., MUTED).w(px(95.)).text_right())
                .child(label(col(3), 13., MUTED).pl(px(18.)).w(px(177.)))
                .into_any_element()
        }
    }

    fn status(&self) -> Div {
        let status = if let Some(err) = &self.error {
            err.clone()
        } else if self.pending.is_some() {
            "正在读取目录…".to_owned()
        } else if let Some(i) = self.selected {
            let file = self.listing.entry(self.visible[i]);
            format!(
                "{}  ·  {}",
                file.name.to_string_lossy(),
                file.cell(if file.directory { 1 } else { 2 })
                    .to_string_lossy()
            )
        } else if self.listing.skipped != 0 {
            format!("已跳过 {} 项", self.listing.skipped)
        } else {
            format!("共 {} 项", self.listing.len())
        };
        row()
            .border_t_1()
            .border_color(rgb(LINE))
            .h(px(39.))
            .flex_none()
            .gap(px(12.))
            .child(
                label(
                    status,
                    12.,
                    if self.error.is_some() {
                        0xb03928
                    } else {
                        MUTED
                    },
                )
                .flex_1(),
            )
            .child(label("Ctrl + F  筛选     ·     F5  刷新", 12., MUTED))
    }
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.probe {
            let caption = format!(
                "Atlas GPUI | {}/{} | {} | thumbs={}",
                self.visible.len(),
                self.listing.len(),
                self.filter.read(cx).text(),
                self.thumbs.count()
            );
            let handle = self.scroll.clone();
            let (decoded, failed) = (self.thumbs.decoded, self.thumbs.failed);
            let height = if self.grid { 148. } else { 39. };
            window.on_next_frame(move |window, _| {
                let top = (-f32::from(handle.0.borrow().base_handle.offset().y) / height).floor()
                    as usize;
                window.set_window_title(&format!(
                    "{caption} | top={top} | decoded={decoded} | failed={failed}"
                ));
            });
        }
        let width = f32::from(window.viewport_size().width);
        let wide = width >= 940.;
        let columns = if self.grid {
            (((width - 240.) / 142.).floor() as usize).max(1)
        } else {
            1
        };
        if self.columns != columns {
            self.columns = columns;
            if let Some(i) = self.selected {
                self.scroll
                    .scroll_to_item(i / columns, ScrollStrategy::Nearest);
            }
        }
        let count = self.visible.len().div_ceil(columns);
        let content = if count == 0 {
            let msg = if self.pending.is_some() {
                "正在读取目录…"
            } else if self.error.is_some() {
                "目录不可用"
            } else if self.filter.read(cx).text().is_empty() {
                "此文件夹为空"
            } else {
                "没有匹配的项目"
            };
            row()
                .justify_center()
                .flex_1()
                .child(label(msg, 15., MUTED))
                .into_any_element()
        } else {
            uniform_list(
                "files",
                count,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .map(|r| {
                            if !this.grid {
                                return this.item(r, wide, cx);
                            }
                            let end = ((r + 1) * columns).min(this.visible.len());
                            // GPUI lays out row zero for measurement even when it is offscreen.
                            // Only prepainted rows should trigger decoding or update the LRU.
                            let browser = cx.weak_entity();
                            row()
                                .on_children_prepainted(move |_, _, cx| {
                                    let _ = browser.update(cx, |this, cx| {
                                        for i in r * columns..end {
                                            this.request_thumbnail(this.visible[i], cx);
                                        }
                                    });
                                })
                                .h(px(148.))
                                .w_full()
                                .children((r * columns..end).map(|i| this.item(i, wide, cx)))
                                .into_any_element()
                        })
                        .collect()
                }),
            )
            .with_decoration(self.bar.clone())
            .track_scroll(&self.scroll)
            .size_full()
            .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .bg(rgb(0xffffff))
            .text_color(rgb(INK))
            .font_family("Microsoft YaHei UI")
            .text_size(px(14.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_move(
                cx.listener(|this, event: &MouseMoveEvent, _, cx| this.bar.mouse_move(event, cx)),
            )
            .child(self.sidebar(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px(px(23.))
                    .child(self.toolbar(cx))
                    .child(self.heading(cx))
                    .when(!self.grid, |s| s.child(self.header(wide)))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .overflow_hidden()
                            .pt(px(4.))
                            .child(content),
                    )
                    .child(self.status()),
            )
    }
}
