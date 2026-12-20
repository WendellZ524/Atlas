//! Native GPUI terminal. ConPTY IO stays on its bounded worker queues. All
//! parsing, input routing and painting use the same terminal grid on the UI thread.
mod input;
mod paint;
mod screen;

use crate::{
    Action, Browser, file_keys,
    pty::{Event, Session, ShellKind},
};
use alacritty_terminal::{
    grid::Scroll,
    selection::{Selection, SelectionType},
    term::TermMode,
};
use gpui::{prelude::*, *};
use input::Command;
use paint::{CELL_HEIGHT, CELL_WIDTH};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use screen::{Screen, Size};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub enum End {
    Close,
    SwitchTo(ShellKind),
}

pub struct Dock {
    pub focus: FocusHandle,
    files: FocusHandle,
    pub cwd: PathBuf,
    pub visible: bool,
    pub engine: ShellKind,
    pub confirm: Option<End>,
    pub large: bool,
    pub ready: bool,
    pub stopped: Option<String>,
    pub check: bool,
    prompts: u64,
    session: Option<Session>,
    started: Instant,
    screen: Screen,
    input: input::Composition,
    bounds: Bounds<Pixels>,
    caret: Bounds<Pixels>,
    dragging: bool,
    scroll_delta: f32,
    warning: Option<String>,
    probe_clipboard: Option<String>,
    pub published_sequence: u32,
}

struct HeaderChanged;
impl EventEmitter<HeaderChanged> for Dock {}

pub(super) fn native_handle(window: &Window) -> Result<isize, String> {
    match HasWindowHandle::window_handle(window)
        .map_err(|e| e.to_string())?
        .as_raw()
    {
        RawWindowHandle::Win32(handle) => Ok(handle.hwnd.get()),
        _ => Err("未找到 Windows 窗口".into()),
    }
}

impl Dock {
    fn open(
        browser: &Browser,
        check: bool,
        selected: Option<ShellKind>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        cx.on_blur(&focus, window, |this, window, cx| {
            if this.input.is_composing() {
                this.input.clear();
                crate::cancel_composition(window);
            }
            this.dragging = false;
            cx.notify();
        })
        .detach();
        cx.on_focus(&focus, window, |_, _, cx| cx.notify()).detach();
        window.focus(&focus, cx);
        let engine = selected.unwrap_or_else(ShellKind::preferred);
        let result = match selected {
            Some(engine) => Session::start_with(&browser.path, engine),
            None => Session::start(&browser.path),
        };
        let (session, stopped) = match result {
            Ok(session) => (Some(session), None),
            Err(error) => (None, Some(error)),
        };
        Self {
            focus,
            files: browser.focus.clone(),
            cwd: browser.path.clone(),
            visible: true,
            engine,
            confirm: None,
            large: false,
            ready: false,
            stopped,
            check,
            prompts: 0,
            session,
            started: Instant::now(),
            screen: Screen::new(),
            input: Default::default(),
            bounds: Default::default(),
            caret: Default::default(),
            dragging: false,
            scroll_delta: 0.,
            warning: None,
            published_sequence: 0,
            probe_clipboard: (browser.probe && !(check && browser.system_clipboard_check))
                .then(String::new),
        }
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm = None;
        self.visible = !self.visible;
        window.focus(
            if self.visible {
                &self.focus
            } else {
                &self.files
            },
            cx,
        );
        cx.emit(HeaderChanged);
        cx.notify();
    }

    fn write(&mut self, data: &str) {
        if !data.is_empty()
            && let Some(session) = &self.session
            && let Err(e) = session.write(data)
        {
            self.warning = Some(e);
        }
    }

    fn send(&mut self, data: &str) {
        if data.is_empty() {
            return;
        }
        self.screen.term.selection = None;
        self.screen.term.scroll_display(Scroll::Bottom);
        self.write(data);
    }

    fn copy(&mut self, cx: &mut App) {
        let Some(text) = self
            .screen
            .term
            .selection_to_string()
            .filter(|t| !t.is_empty())
        else {
            return;
        };
        if let Some(clipboard) = &mut self.probe_clipboard {
            file_keys::use_private_clipboard();
            *clipboard = text;
        } else if !self.check || text == "ATLAS_SELECTED" {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.note_publication();
        }
    }

    pub fn note_publication(&mut self) {
        if self.check && self.probe_clipboard.is_none() {
            self.published_sequence =
                unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() };
        }
    }

    fn paste(&mut self, cx: &mut App) {
        let data = self
            .probe_clipboard
            .clone()
            .or_else(|| cx.read_from_clipboard().and_then(|x| x.text()));
        if let Some(text) = data {
            // A concurrent clipboard owner must never inject commands into the live check.
            if self.check && self.probe_clipboard.is_none() && text != "ATLAS_中文📁" {
                return;
            }
            match self.screen.paste(&text) {
                Ok(data) => self.send(&data),
                Err(e) => self.warning = Some(e.into()),
            }
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.check && dispatch_probe_key(event, window) {
            cx.stop_propagation();
            return;
        }
        let app_cursor = self.screen.term.mode().contains(TermMode::APP_CURSOR);
        // Do not consume printable keys. Windows still has to translate them into
        // WM_CHAR / IME results for our EntityInputHandler.
        let Some(command) = input::key(event, app_cursor) else {
            return;
        };
        if self.input.is_composing() {
            if !matches!(&command,Command::Input(text) if text=="\x03") {
                return;
            }
            self.input.clear();
            crate::cancel_composition(window);
        }
        match command {
            Command::Input(text) => self.send(&text),
            Command::Copy => self.copy(cx),
            Command::Paste => self.paste(cx),
            Command::Toggle => self.toggle(window, cx),
            Command::Scroll(n) => self.screen.term.scroll_display(if n > 0 {
                Scroll::PageUp
            } else {
                Scroll::PageDown
            }),
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn pointer_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        if event.button == MouseButton::Right {
            self.copy(cx);
        } else {
            let pos = event.position - self.bounds.origin;
            let (point, side) = self.screen.hit(pos.x.into(), pos.y.into());
            let kind = match event.click_count {
                2 => SelectionType::Semantic,
                3.. => SelectionType::Lines,
                _ => SelectionType::Simple,
            };
            self.screen.term.selection = Some(Selection::new(kind, point, side));
            self.dragging = true;
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn extend_selection(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        let delta = pos - self.bounds.origin;
        let (point, side) = self.screen.hit(delta.x.into(), delta.y.into());
        if let Some(selection) = &mut self.screen.term.selection {
            selection.update(point, side);
        }
        cx.notify();
    }

    fn pointer_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.extend_selection(event.position, cx);
        self.dragging = false;
    }

    fn wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let dy = event.delta.pixel_delta(px(CELL_HEIGHT)).y;
        self.scroll_delta += f32::from(dy) / CELL_HEIGHT;
        let rows = self.scroll_delta.trunc() as i32;
        self.scroll_delta -= rows as f32;
        if rows != 0 {
            let alt = TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL;
            if self.screen.term.mode().contains(alt) && !event.modifiers.shift {
                let arrow = if rows > 0 { "\x1bOA" } else { "\x1bOB" };
                self.send(&arrow.repeat(rows.unsigned_abs().min(64) as usize));
            } else {
                self.screen.term.scroll_display(Scroll::Delta(rows));
            }
            cx.notify();
        }
        cx.stop_propagation();
    }

    fn draw(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.bounds = bounds;
        let size = Size::fit(bounds.size.width.into(), bounds.size.height.into());
        if self.screen.resize(size)
            && let Some(session) = &self.session
        {
            session.resize(size.cols, size.rows);
            if self.check {
                let dock = cx.weak_entity();
                window.on_next_frame(move |_, cx| {
                    let _ = dock.update(cx, |_, cx| cx.notify());
                });
            }
        }
        let focused = self.focus.is_focused(window);
        let previous = self.caret;
        self.caret = paint::paint(
            &self.screen.term,
            bounds,
            focused,
            &mut self.input,
            window,
            cx,
        );
        if focused && self.input.is_composing() && self.caret != previous {
            window.invalidate_character_coordinates();
        }
    }

    // Limit work per frame even when a command produces unbounded output.
    fn poll(&mut self, cx: &mut Context<Self>) -> Result<Option<PathBuf>, String> {
        if !self.ready && self.started.elapsed() > Duration::from_secs(25) {
            return Err("启动终端超时".into());
        }
        let mut target = None;
        let mut bytes = 0;
        while bytes < 65536 {
            match self.session.as_ref().and_then(Session::try_event) {
                None => break,
                Some(Event::Output(data)) => {
                    bytes += data.len();
                    self.screen.feed(&data);
                }
                Some(Event::Directory(path)) => {
                    self.prompts += 1;
                    if self.cwd != path {
                        self.cwd = path.clone();
                        target = Some(path);
                    }
                    if self.check || !self.ready || target.is_some() {
                        cx.emit(HeaderChanged);
                    }
                    self.ready = true;
                }
                Some(Event::Error(err)) => return Err(err),
                Some(Event::Exited(code)) => {
                    return Err(format!("{} 已退出（{code}）", self.engine.label()));
                }
            }
        }
        if self.screen.flush_timeout() || bytes != 0 {
            let replies = self.screen.replies();
            self.write(&replies);
            if self.visible {
                cx.notify();
            }
        }
        Ok(target)
    }

    pub fn is_composing(&self) -> bool {
        self.input.is_composing()
    }

    pub fn probe(&self, window: &Window) -> String {
        let state = if let Some(error) = &self.stopped {
            format!("failed {error}")
        } else if self.ready {
            "ready".into()
        } else {
            "starting".into()
        };
        let size = self.screen.size();
        let mut result = format!(
            " | shell={state} | size={}x{} | hidden={} | confirm={}",
            size.cols,
            size.rows,
            !self.visible,
            self.confirm.is_some()
        );
        if self.check {
            result.push_str(&format!(" | engine={:?}", self.engine));
            let (marker, row) = self.screen.marker();
            let xy = |x: f32| (x * window.scale_factor()).round() as i32;
            let x = xy(f32::from(self.bounds.left()) + CELL_WIDTH * 0.2);
            let y = xy(f32::from(self.bounds.top()) + CELL_HEIGHT * (row as f32 + 0.5));
            let right =
                xy(f32::from(self.bounds.left()) + CELL_WIDTH * (marker.len() as f32 - 0.2));
            let selection = self
                .screen
                .term
                .selection_to_string()
                .unwrap_or_default()
                .len();
            let prompts = self.prompts;
            let clipboard = self.probe_clipboard.as_ref().map_or(0, String::len);
            result.push_str(&format!(" | focus={} | out={marker} | hit={x},{y},{right} | sel={selection} | clip={clipboard} | prompts={prompts}",self.focus.is_focused(window)));
        }
        result
    }
}

impl Render for Dock {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        div()
            .flex_1()
            .min_h_0()
            .mx(px(13.))
            .my(px(9.))
            .overflow_hidden()
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::pointer_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::pointer_down))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    this.extend_selection(event.position, cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::pointer_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::pointer_up))
            .on_scroll(cx.listener(Self::wheel))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| {
                        let focus = entity.read(cx).focus.clone();
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, entity.clone()),
                            cx,
                        );
                        entity.update(cx, |dock, cx| dock.draw(bounds, window, cx));
                    },
                )
                .size_full(),
            )
    }
}

// Only the isolated test window maps function keys to GPUI shortcuts.
pub(super) fn dispatch_probe_key(event: &KeyDownEvent, window: &mut Window) -> bool {
    let shortcut = match event.keystroke.key.as_str() {
        "f7" => "ctrl-c",
        "f8" => "ctrl-v",
        "f9" => "ctrl-\x60",
        _ => return false,
    };
    window.on_next_frame(move |window, cx| {
        window.dispatch_keystroke(Keystroke::parse(shortcut).unwrap(), cx);
    });
    true
}

// A -> B -> A may arrive while the browser still displays A. Reloading A
// cancels the pending B listing before it can replace the latest directory.
fn follow_shell(displayed: &Path, target: PathBuf, loading: bool) -> Option<Action> {
    if target == displayed {
        loading.then_some(Action::Reload)
    } else {
        Some(Action::Go(target))
    }
}

impl Browser {
    pub fn start_dock(&mut self, window: &mut Window, cx: &mut Context<Self>, check: bool) {
        self.start_shell(None, window, cx, check);
    }

    fn start_shell(
        &mut self,
        selected: Option<ShellKind>,
        window: &mut Window,
        cx: &mut Context<Self>,
        check: bool,
    ) {
        let dock = cx.new(|cx| Dock::open(self, check, selected, window, cx));
        cx.subscribe(&dock, |_, _, _: &HeaderChanged, cx| cx.notify())
            .detach();
        if check {
            cx.observe(&dock, |_, _, cx| cx.notify()).detach();
        }
        self.dock = Some(dock);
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
        let Some(dock) = &self.dock else { return false };
        let (target, warning, running) = dock.update(cx, |d, cx| {
            let target = if d.stopped.is_none() {
                match d.poll(cx) {
                    Ok(target) => target,
                    Err(error) => {
                        d.ready = false;
                        d.stopped = Some(error);
                        d.confirm = None;
                        d.session.take();
                        cx.emit(HeaderChanged);
                        cx.notify();
                        None
                    }
                }
            } else {
                None
            };
            (target, d.warning.take(), d.stopped.is_none())
        });
        if let Some(warning) = warning {
            self.notice = Some(warning);
            cx.notify();
        }
        if let Some(path) = target
            && let Some(action) = follow_shell(&self.path, path, self.pending.is_some())
        {
            // Prompts can arrive from a hidden tab or the other pane.
            // Never steal focus from the active file view, editor or shell.
            self.navigate(action, false, window, cx);
        }
        running
    }

    pub fn choose_shell(&mut self, engine: ShellKind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dock) = &self.dock else { return };
        if dock.read(cx).stopped.is_some() {
            self.replace_dock(End::SwitchTo(engine), window, cx);
        } else {
            dock.update(cx, |d, cx| {
                d.confirm = (engine != d.engine).then_some(End::SwitchTo(engine));
                if d.confirm.is_none() {
                    window.focus(&d.focus, cx);
                }
            });
        }
        cx.notify();
    }

    pub fn end_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dock) = &self.dock else { return };
        if let Some(action) = dock.read(cx).confirm {
            self.replace_dock(action, window, cx);
        } else if dock.read(cx).stopped.is_some() {
            self.replace_dock(End::Close, window, cx);
        } else {
            dock.update(cx, |d, _| d.confirm = Some(End::Close));
        }
        cx.notify();
    }

    fn replace_dock(&mut self, action: End, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dock) = self.dock.take() else { return };
        self.dock_task.take();
        let (check, large) = dock.update(cx, |d, _| {
            d.session.take();
            (d.check, d.large)
        });
        match action {
            End::Close => window.focus(&self.focus, cx),
            End::SwitchTo(engine) => {
                self.start_shell(Some(engine), window, cx, check);
                if let Some(next) = &self.dock {
                    next.update(cx, |d, _| d.large = large);
                }
            }
        }
    }

    pub fn toggle_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dock) = &self.dock {
            dock.update(cx, |d, cx| d.toggle(window, cx));
        } else if self.terminal_lab {
            self.start_dock(window, cx, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Path, follow_shell};

    #[test]
    fn shell_return_supersedes_a_slow_navigation() {
        let a = Path::new(r"C:\A");
        let b = Path::new(r"C:\B");
        assert!(matches!(follow_shell(a,b.into(),false),Some(Action::Go(path)) if path == b));
        assert!(matches!(
            follow_shell(a, a.into(), true),
            Some(Action::Reload)
        ));
        assert!(follow_shell(a, a.into(), false).is_none());
    }
}
