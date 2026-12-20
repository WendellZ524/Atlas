use super::*;
use crate::{
    places::bytes,
    space::{Space, map},
};
use atlas_rust::scan::ScanResult;

const COLORS: [u32; 10] = [
    0x12796f, 0x426991, 0x946127, 0x726195, 0x39758a, 0xa34e54, 0x577343, 0x446181, 0x826253,
    0x576b75,
];

fn chip(text: &'static str, active: bool) -> Div {
    row()
        .flex_none()
        .h(px(33.))
        .px(px(12.))
        .rounded(px(7.))
        .cursor_pointer()
        .when(active, |s| s.bg(rgb(SELECT)))
        .hover(|s| s.bg(rgb(if active { 0xc5e7e1 } else { RAIL })))
        .child(label(text, 13., if active { TEAL } else { INK }))
}

fn metric(title: &'static str, value: String, color: u32) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .pl(px(17.))
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(label(title, 12., MUTED))
        .child(label(value, 19., color).font_weight(FontWeight::SEMIBOLD))
}

fn count(n: u64) -> String {
    let mut s = n.to_string();
    let mut i = s.len();
    while i > 3 {
        i -= 3;
        s.insert(i, ',');
    }
    s
}

fn metrics(data: &ScanResult, page: &Space) -> Div {
    row()
        .h(px(88.))
        .flex_none()
        .bg(rgb(RAIL))
        .rounded(px(10.))
        .child(metric("逻辑大小", bytes(data.bytes), TEAL))
        .child(metric("文件", count(data.files), INK))
        .child(metric("子文件夹", count(data.directories), INK))
        .child(metric(
            page.method,
            format!("{:.2} 秒", page.elapsed.unwrap_or_default().as_secs_f64()),
            INK,
        ))
}

fn note(text: String) -> Div {
    label(text, 12., 0x8a5516)
        .flex_none()
        .py(px(5.))
        .px(px(9.))
        .bg(rgb(0xfff5e2))
        .rounded(px(5.))
}

impl Browser {
    pub(super) fn analysis_view(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let page = self.space.as_ref().unwrap();
        let busy = page.elapsed.is_none();
        let mut pane = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(23.))
            .child(
                row()
                    .flex_none()
                    .h(px(72.))
                    .gap(px(12.))
                    .child(
                        chip("←  返回文件", false)
                            .id("return-files")
                            .on_click(cx.listener(|this, _, _, cx| this.close_space(cx))),
                    )
                    .child(
                        label("空间分析", 21., INK)
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex_none(),
                    )
                    .child(
                        label(page.root.display().to_string(), 13., MUTED)
                            .min_w_0()
                            .flex_1(),
                    )
                    .child(
                        chip(if busy { "取消扫描" } else { "重新扫描" }, true)
                            .id("rescan")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if busy {
                                    this.close_space(cx)
                                } else {
                                    this.rescan(window, cx)
                                }
                            })),
                    ),
            );
        if let Some(error) = &page.fallback {
            pane = pane.child(note(format!("已改用目录扫描  ·  MFT 不可用  ·  {error}")));
        }
        let Some(data) = page.data.as_deref() else {
            let (title, body) = match &page.error {
                Some(reason) => ("未能完成扫描", reason.clone()),
                None => (
                    "正在分析空间",
                    format!(
                        "{}   ·   {:.1} 秒",
                        page.method,
                        page.started.elapsed().as_secs_f64()
                    ),
                ),
            };
            return pane.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(14.))
                    .child(glyph("\u{eca5}", 40., TEAL))
                    .child(label(title, 19., INK))
                    .child(label(body, 13., MUTED).max_w_full())
                    .child(label("Esc  返回文件", 12., MUTED)),
            );
        };
        pane = pane.child(metrics(data, page));
        if data.errors + data.skipped > 0 {
            let detail = data.first_error.as_deref().unwrap_or("");
            pane = pane.child(note(format!(
                "读取错误 {} 项   ·   已跳过 {} 项   {detail}",
                data.errors, data.skipped
            )));
        }

        let window_width = f32::from(window.viewport_size().width);
        let width = if self.split {
            window_width * 0.5 - 47.
        } else {
            window_width - 238.
        };
        let height = f32::from(window.viewport_size().height) - 282.;
        let dir = data.full_path(page.level);
        let chart = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                row()
                    .flex_none()
                    .h(px(44.))
                    .gap(px(9.))
                    .when(page.level != 0, |s| {
                        s.child(
                            chip("↑ 上一级", true)
                                .id("space-up")
                                .on_click(cx.listener(|this, _, _, cx| this.parent_level(cx))),
                        )
                    })
                    .child(
                        label(
                            if page.level == 0 {
                                "空间分布".into()
                            } else {
                                data.nodes[page.level].name.to_string_lossy().into_owned()
                            },
                            15.,
                            INK,
                        )
                        .min_w_0()
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(div().flex_1())
                    .child(
                        label(
                            if page.sorting() {
                                "排序中…".into()
                            } else {
                                bytes(data.nodes[page.level].bytes)
                            },
                            12.,
                            MUTED,
                        )
                        .flex_none(),
                    ),
            )
            .child(self.chart(page, data, width * 0.55, height, cx));
        let rows = page.rows().len();
        let mut files = div()
            .flex()
            .flex_col()
            .min_w_0()
            .h_full()
            .w(relative(0.43))
            .child(
                row()
                    .h(px(44.))
                    .flex_none()
                    .justify_between()
                    .child(
                        chip("当前目录", !page.top)
                            .id("by-dir")
                            .on_click(cx.listener(|this, _, _, cx| this.space_tab(false, cx))),
                    )
                    .child(
                        chip("最大文件 · 前 100", page.top)
                            .id("by-size")
                            .on_click(cx.listener(|this, _, _, cx| this.space_tab(true, cx))),
                    ),
            );
        if rows == 0 {
            files = files.child(row().flex_1().justify_center().child(label(
                "没有项目",
                13.,
                MUTED,
            )));
        } else {
            let list = uniform_list(
                "analysis-rows",
                rows,
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    range.map(|i| this.analysis_row(i, cx)).collect()
                }),
            )
            .with_decoration(page.bar.clone())
            .track_scroll(&page.scroll)
            .size_full();
            files = files.child(div().flex_1().min_h_0().overflow_hidden().child(list));
        }
        let path = page.selected.map(|id| data.full_path(id)).unwrap_or(dir);
        let hint = if let Some(id) = page.selected {
            format!(
                "{} 字节  ·  双击文件夹进入  ·  双击文件定位",
                count(data.nodes[id].bytes)
            )
        } else if page.top {
            "按整个扫描范围排序  ·  单击查看完整路径".to_owned()
        } else {
            "点击色块进入目录或选中文件  ·  退格键返回上一级".to_owned()
        };
        pane.child(
            row()
                .flex_1()
                .min_h_0()
                .mt(px(8.))
                .gap(px(18.))
                .child(chart)
                .child(files),
        )
        .child(
            row()
                .flex_none()
                .h(px(68.))
                .gap(px(12.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(label(path.display().to_string(), 13., INK))
                        .child(label(hint, 12., MUTED)),
                )
                .when(page.selected.is_some(), |s| {
                    s.child(
                        chip("在文件列表中定位", true)
                            .id("reveal")
                            .on_click(cx.listener(|this, _, window, cx| this.reveal(window, cx))),
                    )
                }),
        )
    }

    fn space_tab(&mut self, top: bool, cx: &mut Context<Self>) {
        if let Some(page) = &mut self.space {
            page.set_top(top);
            cx.notify();
        }
    }

    fn chart(
        &self,
        page: &Space,
        data: &ScanResult,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let total = data.nodes[page.level].bytes;
        if total == 0 {
            return row()
                .flex_1()
                .bg(rgb(RAIL))
                .justify_center()
                .rounded(px(10.))
                .child(label("没有可绘制的文件大小", 13., MUTED));
        }
        let tiles = map::layout(
            page.children.iter().map(|&id| data.nodes[id].bytes),
            total,
            width,
            height,
        );
        let mut chart = div().relative().flex_1().min_h_0().overflow_hidden();
        for (i, t) in tiles.into_iter().enumerate() {
            let id = t.index.map(|i| page.children[i]);
            let tint = if id.is_none() {
                MUTED
            } else {
                COLORS[i % COLORS.len()]
            };
            let (w, h) = (t.w * width, t.h * height);
            let mut tile = div()
                .id(("tile", i))
                .size_full()
                .overflow_hidden()
                .rounded(px(6.))
                .bg(rgb(tint))
                .text_color(rgb(0xffffff))
                .when(id.is_some() && page.selected == id, |s| {
                    s.border_2().border_color(rgb(INK))
                });
            if w > 50. && h > 34. {
                let name = id
                    .map(|id| data.nodes[id].name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "其余项目".into());
                let large = w > 152. && h > 92.;
                tile = tile.p(px(if large { 15. } else { 7. })).child(
                    label(name, if large { 16. } else { 12. }, 0xffffff)
                        .font_weight(FontWeight::SEMIBOLD),
                );
                if h > 58. && w > 70. {
                    let size = if large {
                        format!(
                            "{}  ·  {:.1}%",
                            bytes(t.bytes),
                            t.bytes as f64 * 100. / total as f64
                        )
                    } else {
                        bytes(t.bytes)
                    };
                    tile =
                        tile.child(label(size, if large { 13. } else { 11. }, 0xffffff).mt(px(3.)));
                }
            }
            if let Some(id) = id {
                let dir = data.nodes[id].is_dir;
                tile = tile
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.85))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if dir {
                            this.drill(id, cx);
                        } else if let Some(page) = &mut this.space {
                            if page.top {
                                page.set_top(false);
                            }
                            page.selected = Some(id);
                            page.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
                            cx.notify();
                        }
                    }));
            }
            chart = chart.child(
                div()
                    .absolute()
                    .left(relative(t.x))
                    .top(relative(t.y))
                    .w(relative(t.w))
                    .h(relative(t.h))
                    .overflow_hidden()
                    .p(px(1.5))
                    .child(tile),
            );
        }
        chart
    }

    fn analysis_row(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(page) = &self.space else {
            return div().into_any_element();
        };
        let (Some(data), Some(&id)) = (&page.data, page.rows().get(i)) else {
            return div().into_any_element();
        };
        let node = &data.nodes[id];
        let selected = page.selected == Some(id);
        let icon = if node.is_dir { "\u{e8b7}" } else { "\u{e8a5}" };
        let color = if page.top || i >= 64 {
            MUTED
        } else {
            COLORS[i % COLORS.len()]
        };
        let size = if node.skipped {
            "已跳过".into()
        } else if node.read_error {
            "读取出错".into()
        } else {
            bytes(node.bytes)
        };
        row()
            .id(("analysis-item", i))
            .h(px(39.))
            .w_full()
            .pl(px(9.))
            .pr(px(16.))
            .gap(px(9.))
            .rounded(px(6.))
            .cursor_pointer()
            .when(selected, |s| s.bg(rgb(SELECT)))
            .when(!selected, |s| s.hover(|s| s.bg(rgb(RAIL))))
            .child(glyph(icon, 16., color).flex_none())
            .child(
                label(node.name.to_string_lossy().into_owned(), 13., INK)
                    .min_w_0()
                    .flex_1(),
            )
            .child(label(size, 12., MUTED).flex_none())
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let Some(page) = &mut this.space else { return };
                page.selected = Some(id);
                if event.click_count() >= 2 {
                    if page.data.as_ref().is_some_and(|data| data.nodes[id].is_dir) {
                        this.drill(id, cx);
                    } else {
                        this.reveal(window, cx);
                    }
                }
                cx.notify();
            }))
            .into_any_element()
    }
}
