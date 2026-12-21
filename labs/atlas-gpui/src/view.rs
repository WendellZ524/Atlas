mod analysis;
#[path = "storage.rs"]
pub(super) mod storage;
use super::{Action, Browser, Command};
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

fn pictogram(path: &Path, directory: bool, scale: f32) -> Div {
    let sz = if scale > 1. { 14.2 * scale } else { 17. };
    if directory {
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
        "jpg" | "jpeg" | "png" | "webp" | "bmp" | "gif" | "ico" => ("\u{eb9f}", 0x9870bf),
        "mp4" | "webm" | "mov" => ("\u{e714}", 0xb36e95),
        "rs" | "ts" | "cs" | "js" | "ps1" | "html" => ("\u{e943}", TEAL),
        "lnk" => ("\u{e71b}", 0x5785ab),
        "url" => ("\u{e774}", 0x5785ab),
        "exe" => ("\u{e71d}", 0x5785ab),
        "pdf" => ("\u{ea90}", 0xc55b43),
        "zip" | "7z" | "rar" => ("\u{f012}", 0xc18a32),
        _ => ("\u{e8a5}", 0x5785ab),
    };
    glyph(symbol, sz, color)
}

pub(crate) struct Hint(pub(crate) SharedString);

impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        label(self.0.clone(), 12., INK)
            .bg(rgb(0xffffff))
            .border_1()
            .border_color(rgb(LINE))
            .rounded(px(5.))
            .px(px(8.))
            .py(px(4.))
            .shadow_sm()
    }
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
            .tooltip(move |_, cx| {
                cx.new(|_| {
                    Hint(
                        match id {
                            "back" => "后退  Alt+←",
                            "forward" => "前进  Alt+→",
                            "up" => "上一级  Alt+↑",
                            "reload" => "刷新  F5",
                            "details" => "详情  Ctrl+0",
                            "grid" => "大图标  Ctrl+滚轮缩放",
                            _ => "刷新  F5",
                        }
                        .into(),
                    )
                })
                .into()
            })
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
        let current = self.space.as_ref().map_or(&self.path, |page| &page.root);
        let mut rail = div()
            .id("places")
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w(px(192.))
            .bg(rgb(RAIL))
            .px(px(12.))
            .border_r_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .h(px(69.))
                    .flex_none()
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
        for (i, place) in self.shortcuts.iter().enumerate() {
            if i == 0 || i == 5 {
                rail = rail.child(
                    label(if i == 0 { "快速访问" } else { "此电脑" }, 12., MUTED)
                        .flex_none()
                        .line_height(px(17.))
                        .ml(px(12.))
                        .mt(px(if i == 0 { 11. } else { 15. }))
                        .mb(px(if i == 0 { 9. } else { 5. })),
                );
            }
            let active = self.storage.is_none() && &place.path == current;
            let target = place.path.clone();
            let icon = glyph(place.icon, 16., if active { TEAL } else { 0x526e75 });
            let entry = row()
                .id(("shortcut", i))
                .mb(px(3.))
                .flex_none()
                .rounded(px(7.))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(0xe5efed)))
                .when(active, |s| s.bg(rgb(SELECT)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.storage = None;
                    this.close_space(cx);
                    this.act(Action::Go(target.clone()), window, cx)
                }));
            let Some(drive) = &place.drive else {
                rail = rail.child(
                    entry
                        .px(px(13.))
                        .h(px(37.))
                        .gap(px(13.))
                        .child(icon)
                        .child(place.name.clone()),
                );
                continue;
            };
            let usage = drive.used_fraction();
            let title = row()
                .w_full()
                .h(px(22.))
                .gap(px(8.))
                .child(icon)
                .child(label(place.name.clone(), 13., INK).flex_1().min_w_0())
                .when(usage.is_some(), |s| {
                    let path = place.path.clone();
                    let hint = SharedString::from(format!("分析 {} 盘空间", drive.letter));
                    s.child(
                        row()
                            .id(("drive-analysis", i))
                            .aria_label(hint.clone())
                            .tooltip(move |_, cx| cx.new(|_| Hint(hint.clone())).into())
                            .size(px(22.))
                            .flex_none()
                            .justify_center()
                            .rounded(px(5.))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(0xffffff)))
                            .child(glyph("\u{eca5}", 14., TEAL))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.storage = None;
                                this.analyze(path.clone(), window, cx)
                            })),
                    )
                });
            let mut drive_row = entry
                .h(px(56.))
                .px(px(10.))
                .flex_col()
                .justify_center()
                .gap(px(3.))
                .child(title);
            if let Some(fraction) = usage {
                let (free, total) = drive.capacity().unwrap();
                let hint = SharedString::from(format!(
                    "已用 {}（{:.1}%）  ·  可用 {}  ·  总计 {}",
                    crate::places::bytes(total - free),
                    fraction * 100.,
                    crate::places::bytes(free),
                    crate::places::bytes(total)
                ));
                drive_row = drive_row.child(
                    div()
                        .id(("capacity", i))
                        .tooltip(move |_, cx| cx.new(|_| Hint(hint.clone())).into())
                        .w_full()
                        .h(px(4.))
                        .rounded(px(2.))
                        .bg(rgb(0xd6e2e3))
                        .child(
                            div()
                                .h_full()
                                .w(relative(fraction))
                                .rounded(px(2.))
                                .bg(rgb(if fraction >= 0.9 { 0xc4523b } else { TEAL })),
                        ),
                );
            }
            rail = rail.child(
                drive_row.child(
                    label(drive.caption.clone(), 11., MUTED)
                        .w_full()
                        .line_height(px(15.)),
                ),
            );
        }
        self.storage_sidebar(rail, cx)
    }

    pub(super) fn row_height(&self) -> f32 {
        [39., 34., 98., 148., 210.][self.zoom as usize]
    }

    pub(super) fn set_zoom(&mut self, requested: i32, cx: &mut Context<Self>) {
        let level = requested.clamp(0, 4) as u8;
        if self.zoom == level {
            return;
        }
        self.zoom = level;
        self.grid = level != 0;
        self.scroll = UniformListScrollHandle::new();
        self.bar = crate::scrollbar::Bar::new(self.scroll.clone());
        self.columns = 1;
        cx.notify();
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
                    .child(label(self.path.display().to_string(), 13., INK).flex_1())
                    .id("address")
                    .cursor_text()
                    .on_click(cx.listener(|this, _, w, cx| this.begin_address(w, cx))),
            )
            .child(self.filter.clone())
    }

    fn heading(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let title = self
            .path
            .file_name()
            .unwrap_or(self.path.as_os_str())
            .to_string_lossy()
            .into_owned();
        let compact = width < 880.;
        let command = |name: &'static str, symbol: &'static str| {
            row()
                .h(px(34.))
                .flex_none()
                .cursor_pointer()
                .px(px(if compact { 7. } else { 10. }))
                .rounded(px(7.))
                .gap(px(6.))
                .hover(|s| s.bg(rgb(RAIL)))
                .child(glyph(symbol, 16., TEAL))
                .when(!compact, |s| s.child(label(name, 13., INK)))
        };
        row()
            .h(px(64.))
            .flex_none()
            .gap(px(if compact { 3. } else { 9. }))
            .child(
                label(title, if compact { 17. } else { 23. }, INK)
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .when(!compact, |s| {
                s.child(
                    label(format!("{} 项", self.visible.len()), 12., TEAL)
                        .flex_none()
                        .px(px(9.))
                        .py(px(3.))
                        .rounded(px(10.))
                        .bg(rgb(0xe3f4ef)),
                )
            })
            .child(div().flex_1())
            .when(self.terminal_lab, |s| {
                s.child(
                    command("新标签", "\u{e710}")
                        .id("new-tab")
                        .tooltip(|_, cx| cx.new(|_| Hint("新建标签  Ctrl+T".into())).into())
                        .aria_label("新标签 Ctrl+T")
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.workspace_command(Command::NewTab, w, cx)
                        })),
                )
                .child(
                    command("新建", "\u{e8f4}")
                        .id("new-folder")
                        .tooltip(|_, cx| cx.new(|_| Hint("新建文件夹".into())).into())
                        .aria_label("新建文件夹")
                        .on_click(cx.listener(|this, _, w, cx| this.new_folder(w, cx))),
                )
                .child(
                    command(if self.split { "单栏" } else { "双栏" }, "\u{e89f}")
                        .id("split")
                        .tooltip(|_, cx| cx.new(|_| Hint("切换单栏与双栏  F6".into())).into())
                        .aria_label("单栏或双栏 F6")
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.workspace_command(Command::Split, w, cx)
                        })),
                )
                .when(self.split, |s| {
                    s.child(
                        command("复制到另一栏", "\u{e8c8}")
                            .id("copy-across")
                            .tooltip(|_, cx| {
                                cx.new(|_| Hint("复制到另一栏，同名时询问".into())).into()
                            })
                            .aria_label("复制到另一栏")
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.workspace_command(Command::CopyAcross, w, cx)
                            })),
                    )
                })
                .child(
                    command("高级复制", "\u{e896}")
                        .id("transfers")
                        .tooltip(|_, cx| cx.new(|_| Hint("高级复制  Ctrl+Shift+V".into())).into())
                        .aria_label("高级复制 Ctrl+Shift+V")
                        .on_click(cx.listener(|this, _, w, cx| this.toggle_transfer(w, cx))),
                )
            })
            .child(
                row()
                    .id("analyze")
                    .tooltip(|_, cx| cx.new(|_| Hint("分析当前目录的空间用量".into())).into())
                    .flex_none()
                    .cursor_pointer()
                    .rounded(px(7.))
                    .px(px(12.))
                    .h(px(34.))
                    .gap(px(8.))
                    .bg(rgb(0xe3f4ef))
                    .hover(|s| s.bg(rgb(SELECT)))
                    .child(glyph("\u{eca5}", 16., TEAL))
                    .when(!compact, |s| s.child(label("分析空间", 13., TEAL)))
                    .aria_label("分析空间")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.analyze(this.path.clone(), window, cx)
                    })),
            )
            .when(self.terminal_lab, |s| {
                s.child(
                    row()
                        .id("terminal-toggle")
                        .tooltip(|_, cx| cx.new(|_| Hint("显示或隐藏终端".into())).into())
                        .cursor_pointer()
                        .rounded(px(7.))
                        .px(px(12.))
                        .h(px(34.))
                        .gap(px(8.))
                        .bg(rgb(0xe3f4ef))
                        .hover(|s| s.bg(rgb(SELECT)))
                        .child(glyph("\u{e756}", 16., TEAL))
                        .when(!compact, |s| s.child(label("终端", 13., TEAL)))
                        .aria_label("终端")
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_dock(window, cx))),
                )
            })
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

    fn header(&self, wide: bool, cx: &mut Context<Self>) -> Div {
        let field = |col: i32, title: &'static str| {
            let active = self.options.column == col;
            let arrow = if self.options.reverse {
                "  ↓"
            } else {
                "  ↑"
            };
            label(
                if active {
                    format!("{title}{arrow}")
                } else {
                    title.to_owned()
                },
                12.,
                if active { TEAL } else { MUTED },
            )
            .id(("sort", col as usize))
            .cursor_pointer()
            .hover(|s| s.text_color(rgb(TEAL)))
            .on_click(cx.listener(move |this, _, w, cx| {
                if this.pending.is_none() && this.editor.is_none() {
                    this.options.reverse = if this.options.column == col {
                        !this.options.reverse
                    } else {
                        col >= 2
                    };
                    this.options.column = col;
                    this.act(Action::Reload, w, cx);
                }
            }))
        };
        row()
            .h(px(35.))
            .flex_none()
            .px(px(12.))
            .gap(px(16.))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(field(0, "名称").flex_1().min_w_0())
            .when(wide, |s| s.child(field(1, "类型").w(px(115.))))
            .child(field(2, "大小").w(px(95.)).text_right())
            .child(field(3, "修改日期").pl(px(18.)).w(px(177.)))
    }

    fn item(&mut self, i: usize, wide: bool, cx: &mut Context<Self>) -> AnyElement {
        let id = self.visible[i];
        let file = self.listing.entry(id);
        let name = file.name.to_string_lossy().into_owned();
        let selected = self.selected == Some(i) || self.multi.contains(&i);
        let base = row()
            .id(("item", i))
            .rounded(px(6.))
            .min_w_0()
            .when(selected, |s| s.bg(rgb(SELECT)))
            .when(!selected, |s| s.hover(|s| s.bg(rgb(0xf1f7f6))))
            .when(file.directory, |s| s.cursor_pointer())
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let mods = event.modifiers();
                if mods.control || mods.shift {
                    this.mark(i, mods.control, mods.shift, window, cx)
                } else {
                    this.select(i, event.click_count() >= 2, window, cx)
                }
            }));
        let icon = match self.thumbs.preview(id, self.grid) {
            Some((data, is_icon)) => {
                let (width, height) = crate::thumbs::slot(self.zoom, is_icon);
                img(data)
                    .w(px(width))
                    .h(px(height))
                    .object_fit(ObjectFit::Contain)
                    .into_any_element()
            }
            None => pictogram(
                Path::new(&file.name),
                file.directory,
                [1., 1., 2.4, 3.8, 6.][self.zoom as usize],
            )
            .into_any_element(),
        };
        if self.zoom == 1 {
            base.flex_none()
                .w(relative(1. / self.columns as f32))
                .h(px(34.))
                .gap(px(8.))
                .px(px(6.))
                .child(icon)
                .child(label(name, 13., INK).min_w_0())
                .into_any_element()
        } else if self.grid {
            base.flex_col()
                .flex_none()
                .w(relative(1. / self.columns as f32))
                .h(px(self.row_height() - 4.))
                .px(px(8.))
                .pt(px(5.))
                .child(
                    row()
                        .justify_center()
                        .h(px(self.row_height() - 45.))
                        .child(icon),
                )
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

    fn dock_view(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let terminal = self.dock.as_ref().unwrap().clone();
        let dock = terminal.read(cx);
        let current = dock.cwd == self.path;
        let engine = dock.engine;
        let compact = self.split || f32::from(window.viewport_size().width) < 980.;
        let shell_name = |shell: crate::pty::ShellKind| match shell {
            crate::pty::ShellKind::PowerShell if compact => "PS 7",
            crate::pty::ShellKind::WindowsPowerShell if compact => "PS 5.1",
            _ => shell.label(),
        };
        let end_label = match dock.confirm {
            Some(crate::terminal::End::SwitchTo(next)) => {
                format!("结束并切换至 {}", shell_name(next))
            }
            Some(crate::terminal::End::Close) => "确认结束".to_owned(),
            None => "结束".to_owned(),
        };
        let path = dock.cwd.display().to_string();
        let subtitle = if let Some(error) = &dock.stopped {
            error.clone()
        } else if !dock.ready {
            "正在启动…".into()
        } else {
            path
        };
        let height = (f32::from(window.viewport_size().height)
            * if dock.large { 0.54 } else { 0.36 })
        .clamp(180., 580.);
        div()
            .flex()
            .flex_col()
            .flex_none()
            .mb(px(12.))
            .h(px(height))
            .rounded(px(9.))
            .bg(rgb(0x111827))
            .child(
                row()
                    .h(px(38.))
                    .flex_none()
                    .px(px(13.))
                    .gap(px(11.))
                    .rounded_t(px(9.))
                    .bg(rgb(0x1d2a3b))
                    .child(glyph("\u{e756}", 15., 0x63dfbe))
                    .children(
                        crate::pty::ShellKind::installed()
                            .iter()
                            .map(|&(shell, _)| {
                                let selected = engine == shell;
                                label(
                                    shell_name(shell),
                                    12.,
                                    if selected { 0x65e7c4 } else { 0xc2d0e1 },
                                )
                                .id(("engine", shell as usize))
                                .flex_none()
                                .px(px(6.))
                                .py(px(3.))
                                .rounded(px(5.))
                                .cursor_pointer()
                                .when(selected, |s| s.bg(rgb(0x19444a)))
                                .hover(|s| s.bg(rgb(0x304c61)))
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.choose_shell(shell, window, cx);
                                    },
                                ))
                            }),
                    )
                    .child(
                        label(
                            subtitle,
                            12.,
                            if dock.stopped.is_some() {
                                0xffbb94
                            } else {
                                0xa8bbcd
                            },
                        )
                        .flex_1(),
                    )
                    .when(!current && dock.ready && dock.confirm.is_none(), |s| {
                        s.child(
                            label("转到终端目录", 12., 0x65e7c4)
                                .id("goto-shell")
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if let Some(dock) = &this.dock {
                                        let path = dock.read(cx).cwd.clone();
                                        this.act(Action::Go(path), window, cx);
                                    }
                                })),
                        )
                    })
                    .when(dock.stopped.is_some(), |s| {
                        s.child(
                            label("重新启动", 12., 0x65e7c4)
                                .id("restart")
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.choose_shell(engine, window, cx)
                                })),
                        )
                    })
                    .when(dock.confirm.is_some(), |s| {
                        s.child(
                            label("取消", 12., 0xdee6ee)
                                .id("cancel-end")
                                .flex_none()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if let Some(dock) = &mut this.dock {
                                        dock.update(cx, |d, cx| {
                                            d.confirm = None;
                                            window.focus(&d.focus, cx);
                                        });
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .child(
                        label(
                            end_label,
                            12.,
                            if dock.confirm.is_some() {
                                0xffc5a3
                            } else {
                                0xdee6ee
                            },
                        )
                        .id("end")
                        .flex_none()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| this.end_dock(window, cx))),
                    )
                    .child(
                        label(if dock.large { "还原" } else { "展开" }, 12., 0xdee6ee)
                            .id("enlarge")
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(dock) = &mut this.dock {
                                    dock.update(cx, |d, _| d.large = !d.large);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        label("收起", 12., 0xdee6ee)
                            .id("collapse")
                            .cursor_pointer()
                            .on_click(
                                cx.listener(|this, _, window, cx| this.toggle_dock(window, cx)),
                            ),
                    ),
            )
            .child(terminal)
    }

    fn status(&self, cx: &mut Context<Self>) -> Div {
        let status = if let Some(err) = &self.error {
            err.clone()
        } else if self.pending.is_some() {
            "正在读取目录…".to_owned()
        } else if let Some(notice) = &self.notice {
            notice.clone()
        } else if self.multi.len() > 1 {
            format!("已选 {} 项", self.multi.len())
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
            .when(self.has_transfer_details(), |s| {
                s.child(
                    label("复制详情", 12., TEAL)
                        .id("transfer-details")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_details(cx))),
                )
            })
            .child(
                label(
                    ["详情", "列表", "小图标", "大图标", "超大图标"][self.zoom as usize],
                    12.,
                    TEAL,
                )
                .id("reset-zoom")
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.set_zoom(0, cx))),
            )
            .when(!self.split, |s| {
                s.child(label("Ctrl + F  筛选     ·     F5  刷新", 12., MUTED))
            })
    }
}

impl Browser {
    fn frame(&self, cx: &mut Context<Self>) -> Div {
        div()
            .size_full()
            .flex()
            .bg(rgb(0xffffff))
            .text_color(rgb(INK))
            .font_family("Microsoft YaHei UI")
            .text_size(px(14.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if let Some(space) = &this.space {
                    space.bar.mouse_move(event, cx);
                } else {
                    this.bar.mouse_move(event, cx);
                }
            }))
            .when(!self.split, |s| s.child(self.sidebar(cx)))
    }
}

impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(preview) = &self.preview {
            return self.preview_view(preview, window, cx);
        }
        if self.storage.is_some() {
            return self.frame(cx).child(self.storage_view(window, cx));
        }
        if let Some(space) = &self.space {
            if self.probe {
                window.set_window_title(&space.report());
            }
            return self.frame(cx).child(self.analysis_view(window, cx));
        }
        if self.probe && self.editor.is_some() {
            window.on_next_frame(|w, _| w.set_window_title("Atlas GPUI | editor"));
        } else if self.probe
            && (!self.split
                || self.focus.is_focused(window)
                || self
                    .dock
                    .as_ref()
                    .is_some_and(|dock| dock.read(cx).focus.is_focused(window)))
        {
            let caption = format!(
                "Atlas GPUI | {}/{} | {} | thumbs={}",
                self.visible.len(),
                self.listing.len(),
                self.filter.read(cx).text(),
                self.thumbs.count()
            );
            let caption = format!(
                "{caption}{}",
                self.dock
                    .as_ref()
                    .map(|d| d.read(cx).probe(window))
                    .unwrap_or_else(|| if self.terminal_lab {
                        " | shell=closed".into()
                    } else {
                        String::new()
                    })
            );
            let caption =
                if let Some(dock) = self.dock.as_ref().map(|d| d.read(cx)).filter(|d| d.check) {
                    let index = self.selected.map(|i| i.to_string()).unwrap_or_default();
                    if self.system_clipboard_check {
                        format!(
                            "{caption} | pubseq={} | rejected={} | selected={index}",
                            dock.published_sequence,
                            self.error.is_some()
                        )
                    } else {
                        let ime = if dock.is_composing() {
                            "terminal"
                        } else if self.filter.read(cx).is_composing() {
                            "filter"
                        } else {
                            "none"
                        };
                        format!("{caption} | selected={index} | ime={ime}")
                    }
                } else {
                    caption
                };
            let handle = self.scroll.clone();
            let (decoded, failed) = (self.thumbs.decoded, self.thumbs.failed);
            let icons = if self.terminal_lab {
                format!("{}{}", self.transfer_probe(), self.workspace_probe(cx))
            } else {
                let volumes = self
                    .shortcuts
                    .iter()
                    .filter_map(|p| p.drive.as_ref()?.capacity())
                    .count();
                format!(
                    "{} | volumes={volumes} | picked={}",
                    self.thumbs.icon_report(),
                    self.selected.is_some()
                )
            };
            let height = self.row_height();
            window.on_next_frame(move |window, _| {
                let top = (-f32::from(handle.0.borrow().base_handle.offset().y) / height).floor()
                    as usize;
                window.set_window_title(&format!(
                    "{caption} | top={top} | decoded={decoded} | failed={failed}{icons}"
                ));
            });
        }
        let width = f32::from(window.viewport_size().width);
        let available = if self.split {
            width / 2. - 47.
        } else {
            width - 240.
        };
        let wide = available >= 700.;
        let columns = if self.grid {
            ((available / [1., 205., 98., 142., 196.][self.zoom as usize]).floor() as usize).max(1)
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
        self.thumbs.prepare_zoom(self.zoom, window, cx);
        let scale = window.scale_factor();
        let content = if count == 0 {
            let msg = if self.pending.is_some() {
                "正在读取目录…"
            } else if let Some(error) = &self.error {
                error.as_str()
            } else if self.filter.read(cx).text().is_empty() {
                "此文件夹为空"
            } else {
                "没有匹配的项目"
            };
            row()
                .justify_center()
                .flex_1()
                .child(label(msg.to_owned(), 15., MUTED))
                .into_any_element()
        } else {
            uniform_list(
                "files",
                count,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .map(|r| {
                            let end = ((r + 1) * columns).min(this.visible.len());
                            // GPUI lays out row zero for measurement even when it is offscreen.
                            // Only prepainted rows should trigger decoding or update the LRU.
                            let browser = cx.weak_entity();
                            row()
                                .on_children_prepainted(move |_, _, cx| {
                                    let _ = browser.update(cx, |this, cx| {
                                        for i in r * columns..end {
                                            this.request_thumbnail(this.visible[i], scale, cx);
                                        }
                                    });
                                })
                                .h(px(this.row_height()))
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
        self.frame(cx).child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .h_full()
                .px(px(23.))
                .child(if self.editor.is_some() {
                    self.editor_view(cx)
                } else {
                    self.toolbar(cx)
                })
                .child(self.heading(available, cx))
                .child(self.transfer_bar(cx))
                .when(!self.grid, |s| s.child(self.header(wide, cx)))
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .pt(px(4.))
                        .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                            if e.modifiers.control {
                                let y = f32::from(e.delta.pixel_delta(px(20.)).y);
                                if y != 0. {
                                    this.set_zoom(
                                        this.zoom as i32 + if y > 0. { 1 } else { -1 },
                                        cx,
                                    );
                                }
                                cx.stop_propagation();
                            }
                        }))
                        .child(content),
                )
                .child(self.status(cx))
                .when(
                    self.dock.as_ref().is_some_and(|d| d.read(cx).visible),
                    |s| s.child(self.dock_view(window, cx)),
                ),
        )
    }
}
