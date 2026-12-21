//! Each tab owns its directory, query, selection, scan and shell. Splitting displays
//! two of those same tabs, so changing the layout never discards a live session.
use super::{Action, Browser};
use gpui::{prelude::*, *};
use std::path::PathBuf;

#[derive(Clone, Copy)]
pub(super) enum Command {
    NewTab,
    Close,
    Split,
    Other,
    CopyAcross,
    Cycle,
}

pub(super) struct Workspace {
    tabs: Vec<Entity<Browser>>,
    left: usize,
    right: Option<usize>,
}

impl Workspace {
    pub fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let owner = cx.weak_entity();
        let first = Self::make_tab(path, true, window, cx);
        window.on_window_should_close(cx, move |win, cx| {
            owner
                .update(cx, |this, cx| {
                    let closing: Vec<_> = (0..this.tabs.len()).collect();
                    if !this.can_close(&closing, win, cx) {
                        return false;
                    }
                    for tab in &this.tabs {
                        tab.update(cx, |pane, _| {
                            pane.dock_task.take();
                            pane.dock.take();
                        });
                    }
                    true
                })
                .unwrap_or(true)
        });
        Self {
            tabs: vec![first],
            left: 0,
            right: None,
        }
    }

    fn make_tab(
        path: PathBuf,
        initial: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Browser> {
        let owner = cx.weak_entity();
        let tab = cx.new(|cx| Browser::new(path, owner, initial, window, cx));
        cx.observe(&tab, |this, _, cx| {
            if this.tabs.len() > 1 {
                cx.notify()
            }
        })
        .detach();
        tab
    }

    fn can_close(&self, ids: &[usize], window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut shell = false;
        for &i in ids {
            let tab = self.tabs[i].read(cx);
            if tab.copying || tab.file_busy {
                self.tabs[i].update(cx, |tab, cx| {
                    tab.notice = Some("请等待文件操作结束后再关闭".into());
                    cx.notify()
                });
                return false;
            }
            shell |= !tab.probe
                && tab
                    .dock
                    .as_ref()
                    .is_some_and(|d| d.read(cx).stopped.is_none());
        }
        if !shell {
            return true;
        }
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO, MessageBoxW,
        };
        let message: Vec<u16> = "关闭将终止此处的终端和正在运行的命令。仍要关闭吗？\0"
            .encode_utf16()
            .collect();
        let title: Vec<u16> = "Atlas\0".encode_utf16().collect();
        let Ok(hwnd) = crate::terminal::native_handle(window) else {
            return false;
        };
        // The dialog borrows our own window and the two terminated UTF-16 buffers.
        unsafe {
            MessageBoxW(
                hwnd as _,
                message.as_ptr(),
                title.as_ptr(),
                MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
            ) == IDYES
        }
    }

    fn display(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.right != Some(index) {
            self.left = index
        }
        for (i, tab) in self.tabs.iter().enumerate() {
            let split = self.right.is_some() && (self.left == i || self.right == Some(i));
            tab.update(cx, |tab, cx| {
                tab.split = split;
                if i == index {
                    window.focus(&tab.focus, cx)
                }
                tab.editor = None;
                cx.notify();
            });
        }
        cx.notify();
    }

    fn command(&mut self, index: usize, op: Command, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        let other = self
            .right
            .map(|right| if index == right { self.left } else { right });
        match op {
            Command::NewTab => {
                let path = self.tabs[index].read(cx).path.clone();
                self.tabs.push(Self::make_tab(path, false, window, cx));
                let added = self.tabs.len() - 1;
                if self.right == Some(index) {
                    self.right = Some(added)
                }
                self.display(added, window, cx);
            }
            Command::Split => {
                if self.right.is_some() {
                    self.right = None;
                } else if self.tabs.len() > 1 {
                    self.right = Some((index + 1) % self.tabs.len());
                } else {
                    let path = self.tabs[index].read(cx).path.clone();
                    self.tabs.push(Self::make_tab(path, false, window, cx));
                    self.right = Some(self.tabs.len() - 1);
                }
                self.display(index, window, cx);
            }
            Command::Other => {
                if let Some(target) = other {
                    self.display(target, window, cx)
                }
            }
            Command::Cycle => self.display((index + 1) % self.tabs.len(), window, cx),
            Command::CopyAcross => {
                if let Some(target) = other {
                    let pane = self.tabs[target].read(cx);
                    if pane.pending.is_some()
                        || pane.error.is_some()
                        || pane.space.is_some()
                        || pane.storage.is_some()
                        || pane.preview.is_some()
                        || pane.editor.is_some()
                        || pane.file_busy
                        || pane.copying
                    {
                        self.tabs[index].update(cx, |p, cx| {
                            p.notice = Some("请先在另一栏打开目标文件夹".into());
                            cx.notify()
                        });
                        return;
                    }
                    let dest = pane.path.clone();
                    self.tabs[index].update(cx, |p, cx| p.copy_to(dest, window, cx));
                }
            }
            Command::Close => {
                if self.tabs.len() < 2 || !self.can_close(&[index], window, cx) {
                    return;
                }
                self.tabs.remove(index);
                let keep = if index == self.left {
                    other.unwrap_or(self.left)
                } else {
                    self.left
                };
                let next = if index < keep {
                    keep - 1
                } else {
                    keep.min(self.tabs.len() - 1)
                };
                if self.left == index || self.right == Some(index) {
                    self.right = None
                } else {
                    self.right = self.right.map(|i| i - usize::from(i > index))
                }
                self.display(next, window, cx);
            }
        }
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0xf1f6f6))
            .font_family("Microsoft YaHei UI");
        if self.tabs.len() > 1 {
            let mut strip = div()
                .flex()
                .items_center()
                .h(px(39.))
                .flex_none()
                .px(px(10.))
                .gap(px(5.));
            for (i, tab) in self.tabs.iter().enumerate() {
                let pane = tab.read(cx);
                let title = pane
                    .path
                    .file_name()
                    .unwrap_or(pane.path.as_os_str())
                    .to_string_lossy()
                    .into_owned();
                let active = i == self.left || self.right == Some(i);
                strip = strip.child(
                    div()
                        .id(("tab", i))
                        .flex()
                        .items_center()
                        .min_w_0()
                        .w(px(174.))
                        .px(px(9.))
                        .h(px(30.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .text_size(px(13.))
                        .text_color(rgb(0x1a343b))
                        .bg(rgb(if active { 0xffffff } else { 0xe3eeee }))
                        .child(div().flex_1().min_w_0().truncate().child(if pane.copying {
                            format!("● {title}")
                        } else {
                            title
                        }))
                        .child(
                            div()
                                .id(("close-tab", i))
                                .px(px(5.))
                                .child("×")
                                .hover(|s| s.bg(rgb(0xd8efeb)))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    cx.stop_propagation();
                                    this.command(i, Command::Close, w, cx)
                                })),
                        )
                        .on_click(cx.listener(move |this, _, w, cx| this.display(i, w, cx))),
                );
            }
            root = root.child(strip);
        }
        let mut panes = div().flex().flex_1().min_h_0().w_full().child(
            div()
                .id(("pane", self.left))
                .flex_1()
                .min_w_0()
                .h_full()
                .child(self.tabs[self.left].clone()),
        );
        if let Some(right) = self.right {
            panes = panes
                .child(div().flex_none().w(px(2.)).h_full().bg(rgb(0xc7dcdc)))
                .child(
                    div()
                        .id(("pane", right))
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(self.tabs[right].clone()),
                );
        }
        root.child(panes)
    }
}

impl Browser {
    pub(super) fn other_pane_matches(
        &self,
        destination: &std::path::Path,
        cx: &Context<Self>,
    ) -> bool {
        self.owner.upgrade().is_some_and(|ws| {
            let ws = ws.read(cx);
            let Some(right) = ws.right else { return false };
            let here = cx.entity_id();
            let other = if ws.tabs[ws.left].entity_id() == here {
                right
            } else if ws.tabs[right].entity_id() == here {
                ws.left
            } else {
                return false;
            };
            let pane = ws.tabs[other].read(cx);
            pane.path == destination
                && pane.pending.is_none()
                && pane.editor.is_none()
                && !pane.copying
                && !pane.file_busy
                && pane.space.is_none()
                && pane.storage.is_none()
        })
    }

    pub fn workspace_probe(&self, cx: &App) -> String {
        self.owner
            .upgrade()
            .map(|ws| {
                let ws = ws.read(cx);
                format!(
                    " | tabs={} | split={} | zoom={}",
                    ws.tabs.len(),
                    self.split,
                    self.zoom
                )
            })
            .unwrap_or_default()
    }
    pub fn workspace_command(&self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        let id = cx.entity_id();
        let owner = self.owner.clone();
        window.defer(cx, move |window, cx| {
            let _ = owner.update(cx, |ws, cx| {
                if let Some(index) = ws.tabs.iter().position(|tab| tab.entity_id() == id) {
                    ws.command(index, command, window, cx);
                }
            });
        });
    }
    pub fn refresh_file_views(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let owner = self.owner.clone();
        window.defer(cx, move |window, cx| {
            let _ = owner.update(cx, |ws, cx| {
                for tab in &ws.tabs {
                    tab.update(cx, |pane, cx| {
                        if pane.pending.is_none() && pane.editor.is_none() {
                            pane.act(Action::Reload, window, cx);
                        }
                    });
                }
            });
        });
    }
}
