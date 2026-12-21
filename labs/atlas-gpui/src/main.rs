#![windows_subsystem = "windows"]
mod file_keys;
mod file_ops;
mod workspace;
use workspace::{Command, Workspace};
mod filter;
mod icons;
mod model;
mod places;
mod preview;
mod pty;
mod scrollbar;
mod space;
mod terminal;
mod thumbs;
mod view;

use filter::Filter;
use gpui::{prelude::*, *};
use model::Listing;
use std::{
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use thumbs::Thumbnails;

#[derive(Clone)]
enum Action {
    Go(PathBuf),
    Reveal(PathBuf),
    Back,
    Forward,
    Up,
    Reload,
    Grid(bool),
}

struct Browser {
    owner: WeakEntity<Workspace>,
    split: bool,
    multi: std::collections::BTreeSet<usize>,
    anchor: Option<usize>,
    editor: Option<file_ops::Editor>,
    file_busy: bool,
    transfer: file_keys::TransferState,
    zoom: u8,
    focus: FocusHandle,
    filter: Entity<Filter>,
    path: PathBuf,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    listing: Arc<Listing>,
    options: model::ViewOptions,
    visible: Vec<usize>,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
    pending: Option<Arc<AtomicBool>>,
    error: Option<String>,
    query_id: u64,
    grid: bool,
    columns: usize,
    shortcuts: Vec<places::Place>,
    space: Option<space::Space>,
    storage: Option<view::storage::Storage>,
    reading_storage: bool,
    preview: Option<preview::Preview>,
    bar: scrollbar::Bar,
    thumbs: Thumbnails,
    probe: bool,
    dock: Option<Entity<terminal::Dock>>,
    dock_task: Option<Task<()>>,
    notice: Option<String>,
    copying: bool,
    terminal_lab: bool,
    system_clipboard_check: bool,
}

// The filter and the terminal share one HWND. Switching GPUI focus alone
// leaves the old IME candidate list attached to the newly focused editor.
fn cancel_composition(window: &Window) {
    use windows_sys::Win32::UI::Input::{
        Ime::{CPS_CANCEL, ImmGetContext, ImmNotifyIME, ImmReleaseContext, NI_COMPOSITIONSTR},
        KeyboardAndMouse::GetFocus,
    };
    // GPUI delivers blur after painting the frame. Redraw the old editor
    // even when no new keystroke or PTY output follows the focus change.
    window.on_next_frame(|window, _| window.refresh());
    let Ok(handle) = terminal::native_handle(window) else {
        return;
    };
    let hwnd = handle as _;
    // Only cancel Atlas's own active input context. A thread can have other windows.
    unsafe {
        if GetFocus() != hwnd {
            return;
        }
        let context = ImmGetContext(hwnd);
        if !context.is_null() {
            ImmNotifyIME(context, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
            ImmReleaseContext(hwnd, context);
        }
    }
}

#[cfg(test)]
fn test_directory() -> PathBuf {
    use std::sync::atomic::AtomicUsize;
    use std::time::{SystemTime, UNIX_EPOCH};
    // Concurrent tests can observe the same Windows clock tick.
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("atlas-gpui-{}-{nonce}-{id}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    root
}

fn profile() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\"))
}

impl Browser {
    fn new(
        path: PathBuf,
        owner: WeakEntity<Workspace>,
        initial: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(Self::release_preview).detach();
        let filter = cx.new(|cx| Filter::new(window, cx));
        cx.subscribe(&filter, |this, field, _: &filter::Changed, cx| {
            let text = field.read(cx).text().to_owned();
            this.search(text, cx);
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let shortcuts = places::places();
        let scroll = UniformListScrollHandle::new();
        let mut view = Self {
            owner,
            split: false,
            multi: Default::default(),
            anchor: None,
            editor: None,
            file_busy: false,
            transfer: Default::default(),
            zoom: if std::env::args_os().skip(1).any(|a| a == "--grid") {
                3
            } else {
                0
            },
            focus,
            filter,
            path,
            shortcuts,
            space: None,
            storage: None,
            reading_storage: false,
            preview: None,
            back: vec![],
            forward: vec![],
            listing: Default::default(),
            options: Default::default(),
            visible: vec![],
            bar: scrollbar::Bar::new(scroll.clone()),
            scroll,
            selected: None,
            pending: None,
            error: None,
            query_id: 0,
            grid: std::env::args_os().skip(1).any(|arg| arg == "--grid"),
            columns: 1,
            thumbs: Thumbnails::default(),
            dock: None,
            dock_task: None,
            notice: None,
            copying: false,
            terminal_lab: false,
            system_clipboard_check: false,
            probe: std::env::var_os("ATLAS_GPUI_PROBE").as_deref() == Some("1".as_ref()),
        };
        if view.probe && std::env::var_os("ATLAS_GPUI_PROBE_FIND").as_deref() == Some("1".as_ref())
        {
            window.on_next_frame(|window, cx| {
                window.dispatch_keystroke(Keystroke::parse("ctrl-f").unwrap(), cx);
            });
        }
        let action = if initial && view.path.is_file() {
            let file = view.path.clone();
            view.path = file.parent().map(PathBuf::from).unwrap_or_else(profile);
            Action::Reveal(file)
        } else {
            Action::Reload
        };
        if matches!(action, Action::Reveal(_)) {
            view.refresh_drives(cx);
        }
        view.act(action, window, cx);
        let flag = |name: &str| std::env::args_os().skip(1).any(|s| s == name);
        let check = view.probe && flag("--terminal-check");
        let auto_open = initial && (check || flag("--terminal-lab"));
        view.terminal_lab =
            !flag("--read-only") && (!view.probe || auto_open || flag("--desktop-check") || check);
        if view.terminal_lab {
            if check {
                cx.observe(&view.filter, |_, _, cx| cx.notify()).detach();
                view.system_clipboard_check = std::env::var_os("ATLAS_GPUI_SYSTEM_CLIPBOARD")
                    .as_deref()
                    == Some("1".as_ref());
            }
            if initial && view.probe && !view.system_clipboard_check {
                file_keys::use_private_clipboard();
            }
            if auto_open {
                view.start_dock(window, cx, check);
            }
        }
        view
    }

    fn act(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(action, true, window, cx);
    }

    fn navigate(
        &mut self,
        action: Action,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reload = matches!(action, Action::Reload);
        if !reload && focus {
            self.editor = None;
        }
        if reload {
            self.refresh_drives(cx);
        } else if focus {
            window.focus(&self.focus, cx);
        }
        let target = match &action {
            Action::Grid(grid) => {
                self.grid = *grid;
                self.zoom = if *grid { 3 } else { 0 };
                self.scroll = UniformListScrollHandle::new();
                self.bar = scrollbar::Bar::new(self.scroll.clone());
                cx.notify();
                return;
            }
            Action::Go(path) => Some(path.clone()),
            Action::Reveal(path) => path.parent().map(PathBuf::from),
            Action::Back => self.back.last().cloned(),
            Action::Forward => self.forward.last().cloned(),
            Action::Up => self.path.parent().map(PathBuf::from),
            Action::Reload => Some(self.path.clone()),
        };
        let Some(path) = target else { return };
        let stop = Arc::new(AtomicBool::new(false));
        if let Some(previous) = self.pending.replace(stop.clone()) {
            previous.store(true, Ordering::Relaxed);
        }
        self.error = None;
        cx.notify();
        let query = if reload {
            self.filter.read(cx).text().to_owned()
        } else {
            String::new()
        };
        let view = self.options;
        let worker = cx.background_spawn(async move {
            let result = model::load_cancellable(&path, &stop, view).map(|files| {
                let rows = files.filter(&query);
                (files, rows, query)
            });
            (path, stop, result)
        });
        cx.spawn(async move |this, cx| {
            let (path, stop, result) = worker.await;
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.pending = None;
                match result {
                    Err(error) => {
                        this.error = Some(format!("无法打开 {}  ·  {error}", path.display()))
                    }
                    Ok((files, rows, query)) => {
                        if this.path != path {
                            match action {
                                Action::Back => {
                                    this.back.pop();
                                    this.forward.push(this.path.clone());
                                }
                                Action::Forward => {
                                    this.forward.pop();
                                    this.back.push(this.path.clone());
                                }
                                _ => {
                                    this.back.push(this.path.clone());
                                    this.forward.clear();
                                }
                            }
                            this.dismiss_transfer();
                            this.path = path;
                        }
                        this.query_id += 1;
                        this.thumbs.clear(cx);
                        let old = std::mem::replace(&mut this.listing, Arc::new(files));
                        if !reload {
                            this.reset(rows);
                            this.filter.update(cx, |f, cx| f.clear(cx));
                            if let Action::Reveal(item) = &action {
                                this.selected = this.visible.iter().position(|&i| {
                                    item.file_name() == Some(this.listing.entry(i).name.as_os_str())
                                });
                                if let Some(i) = this.selected {
                                    this.scroll
                                        .scroll_to_item(i / this.columns, ScrollStrategy::Nearest);
                                } else {
                                    this.error =
                                        Some(format!("未找到或已隐藏 · {}", item.display()));
                                }
                            }
                        } else if this.filter.read(cx).text() != query {
                            // The user typed during enumeration. Search the new snapshot.
                            let latest = this.filter.read(cx).text().to_owned();
                            this.reset(Vec::new());
                            this.search(latest, cx);
                        } else {
                            // Refresh can reorder rows. Map the selection by name once,
                            // including the range anchor and every selected entry.
                            if this.selected.is_some()
                                || !this.multi.is_empty()
                                || this.anchor.is_some()
                            {
                                let names: std::collections::HashMap<_, _> = rows
                                    .iter()
                                    .enumerate()
                                    .map(|(i, &row)| (&this.listing.entry(row).name, i))
                                    .collect();
                                let remap = |i: usize| {
                                    names.get(&old.entry(*this.visible.get(i)?).name).copied()
                                };
                                this.selected = this.selected.and_then(remap);
                                this.anchor = this.anchor.and_then(remap);
                                this.multi = this.multi.iter().copied().filter_map(remap).collect();
                            }
                            this.visible = rows;
                        }
                        cx.background_spawn(async move { drop(old) }).detach();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn reset(&mut self, visible: Vec<usize>) {
        self.multi.clear();
        self.anchor = None;
        self.visible = visible;
        self.selected = None;
        self.scroll = UniformListScrollHandle::new();
        self.bar = scrollbar::Bar::new(self.scroll.clone());
    }

    fn search(&mut self, text: String, cx: &mut Context<Self>) {
        self.query_id += 1;
        let id = self.query_id;
        if text.is_empty() {
            self.reset((0..self.listing.len()).collect());
            cx.notify();
            return;
        }
        let listing = self.listing.clone();
        let result = cx.background_spawn(async move { listing.filter(&text) });
        cx.spawn(async move |this, cx| {
            let rows = result.await;
            let _ = this.update(cx, |this, cx| {
                if this.query_id == id {
                    this.reset(rows);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn select(&mut self, index: usize, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_transfer();
        self.multi.clear();
        self.anchor = Some(index);
        self.editor = None;
        let Some(&entry_id) = self.visible.get(index) else {
            return;
        };
        let entry = self.listing.entry(entry_id);
        window.focus(&self.focus, cx);
        if open && entry.directory {
            self.act(Action::Go(self.path.join(&entry.name)), window, cx);
        } else if open && self.terminal_lab {
            self.open_file(self.path.join(&entry.name), window, cx);
        } else {
            if !self.copying {
                self.notice = None;
            }
            self.selected = Some(index);
            cx.notify();
        }
    }

    fn selected_entries(&self) -> Vec<(PathBuf, bool)> {
        let entry = |i: usize| {
            self.visible.get(i).map(|&row| {
                let f = self.listing.entry(row);
                (self.path.join(&f.name), f.directory)
            })
        };
        if self.multi.is_empty() {
            self.selected.and_then(entry).into_iter().collect()
        } else {
            self.multi.iter().copied().filter_map(entry).collect()
        }
    }
    fn selected_paths(&self) -> Vec<PathBuf> {
        self.selected_entries()
            .into_iter()
            .map(|(p, _)| p)
            .collect()
    }
    fn mark(
        &mut self,
        i: usize,
        ctrl: bool,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if i >= self.visible.len() {
            return;
        }
        self.dismiss_transfer();
        window.focus(&self.focus, cx);
        self.editor = None;
        if !self.copying {
            self.notice = None;
        }
        if shift {
            let start = self.anchor.or(self.selected).unwrap_or(0);
            self.anchor = Some(start);
            if !ctrl {
                self.multi.clear();
            }
            self.multi.extend(start.min(i)..=start.max(i));
            self.selected = Some(i);
        } else {
            if self.multi.is_empty() {
                self.multi.extend(self.selected);
            }
            self.anchor = Some(i);
            self.selected = if self.multi.remove(&i) {
                self.multi.last().copied()
            } else {
                self.multi.insert(i);
                Some(i)
            };
        }
        cx.notify();
    }
    fn desktop_probe_key(&self, event: &KeyDownEvent, window: &mut Window) -> bool {
        let shortcut = match event.keystroke.key.as_str() {
            "f13" => "ctrl-x",
            "f14" => "ctrl-shift-v",
            "f1" => "ctrl-=",
            "f10" => "ctrl-4",
            "f11" => "ctrl-a",
            "f12" => "ctrl-t",
            "f4" => "ctrl-w",
            "f3" => "ctrl-tab",
            _ => return false,
        };
        window.on_next_frame(move |w, cx| {
            w.dispatch_keystroke(Keystroke::parse(shortcut).unwrap(), cx);
        });
        true
    }
    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.is_some() {
            return;
        }
        if self.storage.is_some() {
            self.storage_key(event, window, cx);
            return;
        }
        if self.space.is_some() {
            self.space_key(event, window, cx);
            return;
        }
        if self.preview_key(event, window, cx) {
            return;
        }
        let stroke = &event.keystroke;
        let key = stroke.key.as_str();
        let mods = &stroke.modifiers;
        if self
            .dock
            .as_ref()
            .is_some_and(|d| d.read(cx).focus.is_focused(window))
            || (self.filter.read(cx).is_composing()
                && self.filter.focus_handle(cx).is_focused(window))
        {
            return;
        }
        if self.focus.is_focused(window)
            && self.probe
            && self.terminal_lab
            && (self.desktop_probe_key(event, window)
                || terminal::dispatch_probe_key(event, window))
        {
            cx.stop_propagation();
            return;
        }
        if self.focus.is_focused(window) {
            if self.terminal_lab && self.transfer_key(event, window, cx) {
                cx.stop_propagation();
                return;
            }
            let op = match (mods.control, key) {
                (true, "t") => Some(Command::NewTab),
                (true, "w") => Some(Command::Close),
                (true, "tab") => Some(Command::Cycle),
                (false, "f6") => Some(if mods.shift {
                    Command::Other
                } else {
                    Command::Split
                }),
                _ => None,
            };
            if let Some(command) = op {
                if !event.is_held {
                    self.workspace_command(command, window, cx);
                }
                cx.stop_propagation();
                return;
            }
            if mods.control {
                if key == "h" && !mods.alt && !mods.shift {
                    if !event.is_held && self.pending.is_none() {
                        self.options.hidden = !self.options.hidden;
                        self.act(Action::Reload, window, cx);
                        self.notice = Some(
                            if self.options.hidden {
                                "已显示隐藏项"
                            } else {
                                "已恢复常规显示"
                            }
                            .into(),
                        );
                    }
                    cx.stop_propagation();
                    return;
                }
                if key == "a" {
                    self.dismiss_transfer();
                    self.multi = (0..self.visible.len()).collect();
                    self.selected = self.multi.first().copied();
                    self.anchor = self.selected;
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                if matches!(key, "+" | "=" | "-" | "0") {
                    self.set_zoom(
                        if key == "0" {
                            0
                        } else {
                            self.zoom as i32 + if key == "-" { -1 } else { 1 }
                        },
                        cx,
                    );
                    cx.stop_propagation();
                    return;
                }
            }
            if self.terminal_lab && self.file_op_key(event, window, cx) {
                cx.stop_propagation();
                return;
            }
        }
        if mods.control && !mods.alt && !mods.shift && key == "4" {
            if !event.is_held {
                self.show_storage(window, cx);
            }
        } else if mods.control && matches!(key, "`" | "backquote") && self.terminal_lab {
            if !event.is_held {
                self.toggle_dock(window, cx);
            }
        } else if mods.control && key == "f" {
            window.focus(&self.filter.focus_handle(cx), cx);
        } else if key == "escape" {
            self.filter.update(cx, |f, cx| f.clear(cx));
            window.focus(&self.focus, cx);
        } else if self.filter.focus_handle(cx).is_focused(window) {
            if key != "enter" {
                return;
            }
            window.focus(&self.focus, cx);
        } else {
            if self.terminal_lab
                && mods.control
                && !mods.alt
                && !mods.shift
                && matches!(key, "c" | "x" | "v")
            {
                if !event.is_held && self.focus.is_focused(window) {
                    self.file_shortcut(key, window, cx);
                }
                cx.stop_propagation();
                return;
            }
            let cols = self.columns;
            let last = self.visible.len().saturating_sub(1);
            let current = self.selected.unwrap_or(0);
            let top = (-f32::from(self.scroll.0.borrow().base_handle.offset().y)
                / self.row_height())
            .round() as usize;
            let page = (f32::from(self.scroll.0.borrow().base_handle.bounds().size.height)
                / self.row_height())
            .floor()
            .max(1.) as usize;
            let dest = match (mods.alt, key) {
                (true, "left") => {
                    self.act(Action::Back, window, cx);
                    None
                }
                (true, "right") => {
                    self.act(Action::Forward, window, cx);
                    None
                }
                (_, "backspace") | (true, "up") => {
                    self.act(Action::Up, window, cx);
                    None
                }
                (_, "f5") => {
                    self.act(Action::Reload, window, cx);
                    None
                }
                (_, "enter") => {
                    if self.selected.is_some() && !event.is_held {
                        self.select(current, true, window, cx);
                    }
                    None
                }
                (_, "home") => Some(0),
                (_, "end") => Some(last),
                (_, "pageup") => Some(top.saturating_sub(page) * cols),
                (_, "pagedown") => Some((top + page) * cols),
                (_, "down") => Some(self.selected.map_or(0, |i| i + cols)),
                (_, "up") => Some(current.saturating_sub(cols)),
                (_, "left") if self.grid => Some(current.saturating_sub(1)),
                (_, "right") if self.grid => Some(current + 1),
                _ => return,
            };
            if let Some(i) = dest
                && !self.visible.is_empty()
            {
                if mods.shift {
                    self.mark(i.min(last), mods.control, true, window, cx)
                } else {
                    self.select(i.min(last), false, window, cx);
                }
                let row = i.min(last) / cols;
                if matches!(key, "pagedown" | "pageup" | "home" | "end") {
                    self.scroll.scroll_to_item_strict(row, ScrollStrategy::Top);
                } else {
                    self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
                }
            }
        }
        cx.stop_propagation();
    }
}

fn main() {
    // The MFT broker relaunches this same executable. A worker never opens a browser.
    let mut args = std::env::args_os().skip(1);
    let path = args.next();
    if path.as_deref() == Some(std::ffi::OsStr::new("--mft-helper")) {
        if atlas_rust::mft::helper(&args.collect::<Vec<_>>()).is_err() {
            std::process::exit(1);
        }
        return;
    }
    let path = path
        .into_iter()
        .chain(args)
        .find(|value| !value.to_string_lossy().starts_with("--"))
        .map(PathBuf::from)
        .unwrap_or_else(profile);
    let path = std::path::absolute(&path).unwrap_or(path);
    let platform = gpui_platform_windows::WindowsPlatform::new(false).expect("D3D11 platform");
    Application::with_platform(Rc::new(platform)).run(move |cx| {
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1240.), px(810.)), cx);
        let open = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(830.), px(540.))),
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title(if std::env::var_os("ATLAS_GPUI_PROBE").is_some() {
                    "Atlas GPUI"
                } else {
                    "Atlas"
                });
                cx.new(|cx| Workspace::new(path, window, cx))
            },
        );
        cx.spawn(async move |cx| {
            if let Err(error) = open.await {
                eprintln!("Window creation failed: {error}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
    pty::wait_for_shutdown();
}
