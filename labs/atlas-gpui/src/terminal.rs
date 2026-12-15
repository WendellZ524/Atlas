use crate::{
    Action, Browser, file_keys,
    pty::{Event, Session},
    webview::{Message, Surface},
};
use gpui::{prelude::*, *};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows::Win32::Foundation::RECT;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;

pub struct Dock {
    hwnd: isize,
    surface: Surface,
    session: Option<Session>,
    pub cwd: PathBuf,
    started: Instant,
    pub visible: bool,
    pub confirm: bool,
    in_flight: u8,
    pub ready: bool,
    pub stopped: Option<String>,
    pub size: (u16, u16),
    pub large: bool,
    pub check: bool,
    pub progress: String,
    focus_pending: bool,
    warning: Option<String>,
    probe_clipboard: Option<String>,
}

fn native_handle(window: &Window) -> Result<isize, String> {
    match HasWindowHandle::window_handle(window)
        .map_err(|e| e.to_string())?
        .as_raw()
    {
        RawWindowHandle::Win32(handle) => Ok(handle.hwnd.get()),
        _ => Err("未找到 Windows 窗口".into()),
    }
}

impl Dock {
    fn open(window: &Window, dir: &Path, check: bool) -> Result<Self, String> {
        let hwnd = native_handle(window)?;
        let surface = Surface::open(hwnd, check)?;
        if check {
            file_keys::use_private_clipboard();
        }
        Ok(Self {
            hwnd,
            surface,
            session: None,
            cwd: dir.to_path_buf(),
            started: Instant::now(),
            visible: true,
            confirm: false,
            in_flight: 0,
            ready: false,
            stopped: None,
            size: (0, 0),
            large: false,
            check,
            progress: "start".into(),
            focus_pending: true,
            warning: None,
            probe_clipboard: None,
        })
    }

    pub fn layout(&mut self, bounds: Bounds<Pixels>, scale: f32) {
        let to_px = |v: Pixels| (f32::from(v) * scale).round() as i32;
        let rect = RECT {
            left: to_px(bounds.left()),
            top: to_px(bounds.top()),
            right: to_px(bounds.right()),
            bottom: to_px(bounds.bottom()),
        };
        if let Err(e) = self.surface.layout(rect) {
            self.stop(e.to_string());
        }
    }

    fn stop(&mut self, message: String) {
        self.stopped = Some(message);
        self.ready = false;
        self.session.take();
    }

    pub fn focus_files(&mut self) {
        self.focus_pending = false;
        unsafe {
            SetFocus(self.hwnd as _);
        }
    }

    fn toggle(&mut self, window: &Window) -> Result<(), String> {
        self.confirm = false;
        self.visible = !self.visible;
        self.surface.show(self.visible).map_err(|e| e.to_string())?;
        if self.visible {
            self.focus_pending = true;
            self.focus(window)?;
        } else {
            self.focus_files();
        }
        Ok(())
    }

    fn focus(&mut self, window: &Window) -> Result<(), String> {
        if self.visible && self.focus_pending && self.session.is_some() {
            if window.is_window_active() && !self.check {
                self.surface.focus().map_err(|e| e.to_string())?;
            } else {
                self.surface.post("f").map_err(|e| e.to_string())?;
            }
            self.focus_pending = false;
        }
        Ok(())
    }

    pub fn probe(&self) -> String {
        let state = if let Some(e) = &self.stopped {
            format!("failed {e}")
        } else if self.ready {
            "ready".into()
        } else {
            "starting".into()
        };
        format!(
            " | shell={state} | size={}x{} | check={} | hidden={} | confirm={}",
            self.size.0, self.size.1, self.progress, !self.visible, self.confirm
        )
    }

    fn message(&mut self, text: &str, window: &Window, cx: &mut App) -> Result<(), String> {
        if text == "ack" {
            self.in_flight = self.in_flight.saturating_sub(1);
        } else if self.check && text.starts_with("test:") {
            self.progress = text[5..].into();
        } else if let Some(data) = text.strip_prefix('i') {
            if let Some(session) = &self.session
                && let Err(e) = session.write(data)
            {
                self.warning = Some(e);
            }
        } else if let Some(dim) = text.strip_prefix('r') {
            if let Some((cols, rows)) = dim.split_once(',')
                && let (Ok(cols), Ok(rows)) = (cols.parse::<u16>(), rows.parse::<u16>())
                && cols > 0
                && rows > 0
            {
                self.size = (cols, rows);
                if self.session.is_none() {
                    self.session = Some(Session::start(&self.cwd)?);
                }
                if let Some(session) = &self.session {
                    session.resize(cols, rows);
                }
                self.focus(window)?;
            }
        } else if let Some(selection) = text.strip_prefix("copy:").filter(|t| !t.is_empty()) {
            if self.check {
                file_keys::use_private_clipboard();
                self.probe_clipboard = Some(selection.to_owned());
                if selection == "ATLAS_SELECTED" {
                    self.surface
                        .post("test:copied")
                        .map_err(|e| e.to_string())?;
                }
                self.progress = if selection == "ATLAS_SELECTED" {
                    "copied".into()
                } else {
                    "failed selection".into()
                };
            } else {
                cx.write_to_clipboard(ClipboardItem::new_string(selection.to_owned()));
            }
        } else if text == "paste" {
            let data = if self.check {
                self.probe_clipboard.clone()
            } else {
                cx.read_from_clipboard().and_then(|item| item.text())
            };
            if let Some(data) = data {
                if data.len() > 65536 {
                    self.warning = Some("粘贴内容超过 64 KiB，未发送".into());
                    return Ok(());
                }
                self.surface
                    .post(&format!("p{data}"))
                    .map_err(|e| e.to_string())?;
            }
        } else if text == "toggle" {
            self.toggle(window)?;
        }
        Ok(())
    }

    fn tick(&mut self, window: &Window, cx: &mut App) -> Result<Option<PathBuf>, String> {
        if !self.ready && self.started.elapsed() > Duration::from_secs(25) {
            return Err("启动终端超时".into());
        }
        for _ in 0..128 {
            match self.surface.next() {
                None => break,
                Some(Message::Opened(controller, web)) => self
                    .surface
                    .attach(controller, web)
                    .map_err(|e| e.to_string())?,
                Some(Message::Failed(reason)) => return Err(reason),
                Some(Message::Text(text)) => self.message(&text, window, cx)?,
            }
        }
        let mut navigate = None;
        let mut output = String::new();
        // Bound both the pipe queue and the number of output messages awaiting xterm parsing.
        while self.in_flight < 4 && output.len() < 64 * 1024 {
            match self.session.as_ref().and_then(Session::try_event) {
                None => break,
                Some(Event::Output(vt)) => output.push_str(&vt),
                Some(Event::Directory(path)) => {
                    let changed = self.cwd != path;
                    if !self.ready && self.check {
                        self.surface.post("test:start").map_err(|e| e.to_string())?;
                    }
                    self.ready = true;
                    if changed {
                        self.cwd = path.clone();
                        navigate = Some(path);
                    }
                }
                Some(Event::Error(reason)) => return Err(reason),
                Some(Event::Exited(code)) => {
                    self.stop(format!("Git Bash 已退出（{code}）"));
                    break;
                }
            }
        }
        if !output.is_empty() {
            self.surface
                .post(&format!("w{output}"))
                .map_err(|e| e.to_string())?;
            self.in_flight += 1;
        }
        Ok(navigate)
    }
}

impl Browser {
    pub fn start_dock(&mut self, window: &mut Window, cx: &mut Context<Self>, check: bool) {
        self.dock = match Dock::open(window, &self.path, check) {
            Ok(dock) => Some(dock),
            Err(msg) => {
                self.error = Some(format!("终端无法启动 · {msg}"));
                cx.notify();
                return;
            }
        };
        let executor = cx.background_executor().clone();
        self.dock_task = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                executor.timer(Duration::from_millis(16)).await;
                let tick = cx.update(|window, cx| {
                    this.update(cx, |this, cx| this.tick_dock(window, cx))
                        .unwrap_or(false)
                });
                if !matches!(tick, Ok(true)) {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn tick_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(dock) = &mut self.dock else {
            return false;
        };
        let previous = (dock.size, dock.visible, dock.ready, dock.progress.clone());
        let target = match dock.tick(window, cx) {
            Ok(target) => target,
            Err(error) => {
                dock.stop(error);
                None
            }
        };
        let running = dock.stopped.is_none();
        if let Some(warning) = dock.warning.take() {
            self.notice = Some(warning);
            cx.notify();
        }
        if !running || previous != (dock.size, dock.visible, dock.ready, dock.progress.clone()) {
            cx.notify();
        }
        if let Some(path) = target {
            cx.notify();
            if self.path != path {
                self.act(Action::Go(path), window, cx);
            }
        }
        running
    }

    pub fn file_shortcut(&mut self, copying: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        if self.copying || self.pending.is_some() {
            return;
        }
        let result = (|| -> Result<(), String> {
            let hwnd = native_handle(window)?;
            if copying {
                let Some(i) = self.selected else {
                    return Err("请先选择一个文件".into());
                };
                let file = self.listing.entry(self.visible[i]);
                file_keys::copy(&self.path.join(&file.name), hwnd)?;
                self.notice = Some(format!(
                    "已复制到剪贴板  ·  {}",
                    file.name.to_string_lossy()
                ));
            } else {
                let task = file_keys::paste(&self.path, hwnd)?;
                self.copying = true;
                self.notice = Some("正在复制文件…".into());
                let worker = cx.background_spawn(async move { task.run() });
                cx.spawn_in(window, async move |this, cx| {
                    let result = worker.await;
                    let _ = cx.update(|window, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.copying = false;
                            match result {
                                Ok(path) => {
                                    this.notice = Some(format!("复制完成  ·  {}", path.display()));
                                    if path.parent() == Some(this.path.as_path())
                                        && this.pending.is_none()
                                    {
                                        this.act(Action::Reload, window, cx);
                                    }
                                }
                                Err(message) => {
                                    this.notice = None;
                                    this.error = Some(message);
                                }
                            }
                            cx.notify();
                        });
                    });
                })
                .detach();
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.error = Some(error);
        }
        cx.notify();
    }

    pub fn end_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dock) = &mut self.dock else { return };
        if !dock.confirm && dock.stopped.is_none() {
            dock.confirm = true;
        } else {
            dock.focus_files();
            self.dock_task.take();
            self.dock.take();
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    pub fn toggle_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dock) = &mut self.dock {
            if let Err(err) = dock.toggle(window) {
                dock.stop(err);
            }
            if !dock.visible {
                window.focus(&self.focus, cx);
            }
            cx.notify();
        } else if self.terminal_lab {
            self.start_dock(window, cx, false);
        }
    }
}
