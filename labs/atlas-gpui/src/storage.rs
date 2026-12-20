//! Volume inventory reads run off the UI thread and never trigger a space scan.
use super::*;
use crate::places::bytes;
use atlas_rust::storage::{Volume, volumes};
use std::path::PathBuf;

#[derive(Default)]
pub(crate) struct Storage {
    rows: Vec<Volume>,
    selected: usize,
    error: Option<String>,
    scroll: ScrollHandle,
}

fn selection(rows: &[Volume], previous: &str) -> usize {
    rows.iter()
        .position(|v| v.letter.eq_ignore_ascii_case(previous))
        .or_else(|| rows.iter().position(|v| v.size > 0))
        .unwrap_or(0)
}

fn root(letter: &str, size: u64) -> Option<PathBuf> {
    (size > 0 && letter.len() == 1 && letter.as_bytes()[0].is_ascii_alphabetic())
        .then(|| PathBuf::from(format!("{letter}:\\")))
}

fn value(text: &str) -> &str {
    if text.trim().is_empty() { "—" } else { text }
}

fn fields(v: &Volume) -> [String; 7] {
    let capacity = |n| if v.size == 0 { "—".into() } else { bytes(n) };
    [
        format!("{}:  {}", v.letter, v.label),
        value(&v.medium).to_owned(),
        value(&v.bus).to_owned(),
        value(&v.model).to_owned(),
        value(&v.file_system).to_owned(),
        capacity(v.free),
        capacity(v.size),
    ]
}

// In a split or compact pane, keep the most useful columns visible and
// show the full identity and capacity of the selected drive below.
fn cells(columns: [String; 7], width: f32, heading: bool) -> Div {
    let mut line = row()
        .w_full()
        .h(px(if heading { 33. } else { 42. }))
        .px(px(9.))
        .gap(px(8.))
        .flex_none();
    for (i, text) in columns.into_iter().enumerate() {
        if (width < 800. && matches!(i, 3 | 4)) || (width < 560. && matches!(i, 2 | 6)) {
            continue;
        }
        let cell = label(
            text,
            if heading { 12. } else { 13. },
            if heading { MUTED } else { INK },
        );
        let cell = match i {
            0 | 3 => cell.flex_1().min_w_0(),
            1 | 2 => cell.w(px(76.)).flex_none(),
            4 => cell.w(px(68.)).flex_none(),
            _ => cell.w(px(85.)).flex_none().text_right(),
        };
        line = line.child(cell);
    }
    line
}

fn button(text: &'static str, primary: bool) -> Div {
    row()
        .h(px(33.))
        .px(px(12.))
        .flex_none()
        .rounded(px(7.))
        .cursor_pointer()
        .bg(rgb(if primary { TEAL } else { RAIL }))
        .hover(move |s| s.bg(rgb(if primary { 0x005f55 } else { SELECT })))
        .child(label(text, 13., if primary { 0xffffff } else { INK }))
}

impl Browser {
    pub(super) fn storage_sidebar(&self, rail: Stateful<Div>, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .h_full()
            .flex_none()
            .w(px(192.))
            .bg(rgb(RAIL))
            .child(rail)
            .child(
                row()
                    .id("storage")
                    .flex_none()
                    .h(px(42.))
                    .px(px(21.))
                    .gap(px(9.))
                    .cursor_pointer()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .when(self.storage.is_some(), |s| s.bg(rgb(SELECT)))
                    .hover(|s| s.bg(rgb(SELECT)))
                    .child(glyph("\u{eda2}", 15., TEAL))
                    .child(label("磁盘信息", 13., INK).flex_1())
                    .child(label("Ctrl + 4", 11., MUTED))
                    .on_click(cx.listener(|this, _, window, cx| this.show_storage(window, cx))),
            )
    }

    pub(crate) fn show_storage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor = None;
        self.close_space(cx);
        window.focus(&self.focus, cx);
        self.storage.get_or_insert_with(Storage::default);
        cx.notify();
        // Closing and reopening while a query is running reuses the same read.
        if self.reading_storage {
            return;
        }
        self.reading_storage = true;
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async { volumes() }).await;
            let _ = this.update(cx, |this, cx| {
                this.reading_storage = false;
                let Some(page) = &mut this.storage else {
                    return;
                };
                match result {
                    Ok(rows) => {
                        let previous = page
                            .rows
                            .get(page.selected)
                            .map(|v| v.letter.as_str())
                            .unwrap_or_else(|| {
                                this.path.to_str().and_then(|s| s.get(..1)).unwrap_or("")
                            });
                        page.selected = selection(&rows, previous);
                        page.rows = rows;
                        page.error = None;
                        page.scroll.scroll_to_item(page.selected);
                    }
                    Err(reason) => {
                        page.error = Some(reason);
                        page.rows.clear();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn leave_storage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.storage = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn open_volume(&mut self, scan: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self
            .storage
            .as_ref()
            .and_then(|p| p.rows.get(p.selected))
            .and_then(|v| root(&v.letter, v.size))
        else {
            return;
        };
        if self.reading_storage {
            return;
        }
        self.leave_storage(window, cx);
        if scan {
            self.analyze(path, window, cx);
        } else {
            self.act(Action::Go(path), window, cx);
        }
    }

    pub(crate) fn storage_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = &mut self.storage else {
            return;
        };
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => self.leave_storage(window, cx),
            "f5" if !event.is_held => self.show_storage(window, cx),
            "enter" if !event.is_held => self.open_volume(false, window, cx),
            "up" | "down" | "home" | "end" if !page.rows.is_empty() => {
                let last = page.rows.len() - 1;
                page.selected = match key {
                    "up" => page.selected.saturating_sub(1),
                    "down" => (page.selected + 1).min(last),
                    "home" => 0,
                    _ => last,
                };
                page.scroll.scroll_to_item(page.selected);
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    pub(super) fn storage_view(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let page = self.storage.as_ref().unwrap();
        let busy = self.reading_storage;
        let width = f32::from(window.viewport_size().width);
        let width = if self.split { width / 2. } else { width - 192. };
        let selected = page.rows.get(page.selected);
        let status = if busy {
            "正在读取 Windows 存储信息…".to_owned()
        } else if let Some(error) = &page.error {
            format!("读取失败 · {error}")
        } else if page.rows.is_empty() {
            "未找到可用卷".to_owned()
        } else {
            format!("{} 个盘符", page.rows.len())
        };
        if self.probe {
            let state = if busy {
                "loading"
            } else if page.error.is_some() {
                "error"
            } else {
                "ready"
            };
            window.set_window_title(&format!(
                "Atlas GPUI | storage={state} | rows={} | selected={}",
                page.rows.len(),
                page.selected
            ));
        }
        let mut pane = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(18.))
            .pb(px(14.))
            .child(
                row()
                    .gap(px(12.))
                    .flex_none()
                    .h(px(66.))
                    .child(button("← 返回文件", false).id("storage-back").on_click(
                        cx.listener(|this, _, window, cx| this.leave_storage(window, cx)),
                    ))
                    .child(
                        label("磁盘信息", 20., INK)
                            .flex_none()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(label(status.clone(), 12., MUTED).flex_1().min_w_0())
                    .when(!busy, |s| {
                        s.child(button("重新检测", false).id("storage-refresh").on_click(
                            cx.listener(|this, _, window, cx| this.show_storage(window, cx)),
                        ))
                    }),
            );
        if page.rows.is_empty() {
            return pane.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(MUTED))
                    .child(status),
            );
        }
        let mut list = div()
            .id("volume-rows")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&page.scroll);
        for (i, volume) in page.rows.iter().enumerate() {
            list = list.child(
                cells(fields(volume), width, false)
                    .id(("volume", i))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(page.selected == i, |s| s.bg(rgb(SELECT)))
                    .hover(|s| s.bg(rgb(RAIL)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(page) = &mut this.storage {
                            page.selected = i;
                            cx.notify();
                        }
                    })),
            );
        }
        pane = pane
            .child(
                cells(
                    [
                        "卷",
                        "介质",
                        "总线",
                        "设备型号",
                        "文件系统",
                        "可用空间",
                        "总容量",
                    ]
                    .map(String::from),
                    width,
                    true,
                )
                .bg(rgb(RAIL))
                .rounded(px(6.)),
            )
            .child(list);
        if let Some(v) = selected {
            let [caption, medium, bus, model, fs, free, total] = fields(v);
            let enabled = !busy && root(&v.letter, v.size).is_some();
            pane = pane
                .child(
                    div()
                        .id("volume-details")
                        .flex_none()
                        .max_h(px(140.))
                        .overflow_y_scroll()
                        .bg(rgb(RAIL))
                        .rounded(px(8.))
                        .p(px(12.))
                        .mt(px(8.))
                        .text_size(px(13.))
                        .line_height(px(21.))
                        .child(
                            div()
                                .text_color(rgb(TEAL))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("{caption}    {medium}  ·  {bus}  ·  {model}")),
                        )
                        .child(format!(
                            "{fs}   ·   可用 {free}   ·   总计 {total}\n{}",
                            v.details
                        )),
                )
                .child(
                    row()
                        .flex_none()
                        .mt(px(10.))
                        .gap(px(10.))
                        .when(enabled, |s| {
                            s.child(button("浏览此卷", true).id("storage-open").on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.open_volume(false, window, cx)
                                }),
                            ))
                            .child(
                                button("分析此卷空间", false)
                                    .id("storage-analyze")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_volume(true, window, cx)
                                    })),
                            )
                        })
                        .when(!enabled, |s| {
                            s.child(label(
                                if busy {
                                    "正在重新检测…"
                                } else {
                                    "此卷暂不可用"
                                },
                                12.,
                                MUTED,
                            ))
                        })
                        .child(div().flex_1())
                        .child(label("Esc 返回", 12., MUTED)),
                );
        }
        pane
    }
}

#[cfg(test)]
mod tests {
    use super::{Path, root};
    #[test]
    fn only_valid_online_drive_letters_can_open_or_scan() {
        for letter in ["", "C:", "1", r"\\server", "..", "盘"] {
            assert!(root(letter, 1).is_none());
        }
        assert!(root("C", 0).is_none());
        assert_eq!(root("D", 1).as_deref(), Some(Path::new(r"D:\")));
    }
}
