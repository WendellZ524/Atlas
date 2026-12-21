//! Browser-only file commands. Shell and text editors keep their own shortcuts.
use crate::{Action, Browser, Filter, file_keys::PendingMove, terminal::native_handle};
use atlas_rust::desktop::{self, valid_file_name};
use gpui::{prelude::*, *};
use std::{
    fs, io,
    os::windows::ffi::OsStrExt,
    path::{Component, Path, PathBuf, Prefix},
};
use windows::Win32::System::WindowsProgramming::DRIVE_FIXED;
use windows_sys::Win32::{
    Storage::FileSystem::{GetDriveTypeW, MoveFileW},
    UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW},
};

enum EditKind {
    Address,
    Create,
    Rename(PathBuf),
    Recycle(Vec<PathBuf>),
    Move(PendingMove),
}

pub(super) struct Editor {
    directory: PathBuf,
    kind: EditKind,
    focus: FocusHandle,
    field: Option<Entity<Filter>>,
}

fn address(base: &Path, input: &str) -> Result<PathBuf, String> {
    let text = input.trim();
    let text = text
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(text);
    if text.is_empty() || text.contains(['\0', '"']) {
        return Err("请输入目录路径".into());
    }
    let mut value = PathBuf::from(text);
    if matches!(value.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
        && !value.has_root()
    {
        if text.len() != 2 {
            return Err("盘符后请使用完整的目录路径".into());
        }
        value.push(r"\");
    }
    std::path::absolute(base.join(value)).map_err(|e| e.to_string())
}

fn target_name(parent: &Path, name: &str) -> Result<PathBuf, String> {
    if !valid_file_name(name.as_ref()) || name.encode_utf16().count() > 255 {
        return Err("请使用有效的单个名称，不能包含路径、保留名或末尾的点和空格".into());
    }
    Ok(parent.join(name))
}

fn valid_selection(parent: &Path, expected: &[PathBuf], current: &[PathBuf]) -> bool {
    !expected.is_empty()
        && expected == current
        && expected.iter().all(|path| {
            path.parent() == Some(parent) && path.file_name().is_some_and(valid_file_name)
        })
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn rename(source: &Path, target: &Path) -> io::Result<()> {
    // std::fs::rename can replace a same-name destination on Windows.
    if source == target || unsafe { MoveFileW(wide(source).as_ptr(), wide(target).as_ptr()) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn recycle(owner: usize, directory: &Path, items: &[PathBuf]) -> Result<(), String> {
    // Resolve the containing directory, so a junction cannot silently redirect
    // a local selection to a share or a removable volume without a recycle bin.
    let resolved = directory.canonicalize().map_err(|e| e.to_string())?;
    let letter = match resolved.components().next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::VerbatimDisk(c) | Prefix::Disk(c) => c,
            _ => return Err("此位置无法使用本地回收站".into()),
        },
        _ => return Err("无法确定回收站位置".into()),
    };
    let root = [u16::from(letter), b':' as u16, b'\\' as u16, 0];
    let mut info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        i64Size: 0,
        i64NumItems: 0,
    };
    if unsafe {
        GetDriveTypeW(root.as_ptr()) != DRIVE_FIXED
            || SHQueryRecycleBinW(root.as_ptr(), &mut info) < 0
    } {
        return Err("回收站不可用，未删除任何项目".into());
    }
    // Run the existing FOFX_RECYCLEONDELETE operation on a fresh Shell STA.
    // Never fall back to a permanent filesystem deletion.
    desktop::recycle_files(owner, items)
}

impl Browser {
    pub(super) fn open_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self.probe
            || !self.terminal_lab
            || self.editor.is_some()
            || self.pending.is_some()
            || path.parent() != Some(self.path.as_path())
            || !path.file_name().is_some_and(valid_file_name)
        {
            return;
        }
        self.error = native_handle(window)
            .and_then(|hwnd| desktop::open_file(hwnd as _, &path))
            .err();
        cx.notify();
    }

    fn edit(&mut self, kind: EditKind, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_busy || self.editor.is_some() {
            return;
        }
        if !matches!(kind, EditKind::Address)
            && (!self.terminal_lab || self.copying || self.pending.is_some())
        {
            return;
        }
        self.dismiss_transfer();
        let field = match &kind {
            EditKind::Address => {
                let initial = self.path.to_string_lossy();
                Some(cx.new(|cx| {
                    Filter::for_editor(&initial, "输入目录路径", initial.len(), window, cx)
                }))
            }
            EditKind::Create => {
                let name = "新建文件夹";
                Some(cx.new(|cx| Filter::for_editor(name, "文件夹名称", name.len(), window, cx)))
            }
            EditKind::Rename(path) => {
                let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                    self.error = Some("此名称无法无损编辑".into());
                    cx.notify();
                    return;
                };
                let directory = self
                    .selected
                    .is_some_and(|i| self.listing.entry(self.visible[i]).directory);
                let selected = if directory {
                    name.len()
                } else {
                    path.file_stem().map_or(name.len(), |stem| stem.len())
                };
                Some(cx.new(|cx| Filter::for_editor(name, "新名称", selected, window, cx)))
            }
            EditKind::Recycle(_) | EditKind::Move(_) => None,
        };
        let focus = field
            .as_ref()
            .map_or_else(|| cx.focus_handle(), |f| f.focus_handle(cx));
        window.focus(&focus, cx);
        self.error = None;
        self.editor = Some(Editor {
            directory: self.path.clone(),
            kind,
            focus,
            field,
        });
        cx.notify();
    }

    pub(super) fn confirm_move(
        &mut self,
        task: PendingMove,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(EditKind::Move(task), window, cx);
    }

    pub(super) fn begin_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(EditKind::Address, window, cx);
    }

    pub(super) fn new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(EditKind::Create, window, cx);
    }

    pub(super) fn file_op_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.focus.is_focused(window)
            || self.editor.is_some()
            || event.keystroke.modifiers.platform
        {
            return false;
        }
        let mods = &event.keystroke.modifiers;
        let command = (
            mods.control,
            mods.shift,
            mods.alt,
            event.keystroke.key.as_str(),
        );
        match command {
            (true, false, false, "l") | (false, false, true, "d") => self.begin_address(window, cx),
            (true, true, false, "n" | "N") => self.new_folder(window, cx),
            (false, false, false, "f2" | "delete") if self.terminal_lab && !event.is_held => {
                let paths = self.selected_paths();
                if command.3 == "f2" {
                    if let [path] = paths.as_slice() {
                        self.edit(EditKind::Rename(path.clone()), window, cx);
                    } else {
                        self.error = Some("请选择一个项目重命名".into());
                        cx.notify();
                    }
                } else if !paths.is_empty() {
                    self.edit(EditKind::Recycle(paths), window, cx);
                }
            }
            _ => return false,
        }
        cx.stop_propagation();
        true
    }

    fn cancel_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor = None;
        self.error = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn submit_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let Some(editor) = self.editor.as_ref() else {
            return Ok(());
        };
        if self.path != editor.directory || self.file_busy || self.pending.is_some() {
            return Err("当前目录已改变或正在读取，请重新选择".into());
        }
        let text = if let Some(field) = &editor.field {
            if field.read(cx).is_composing() {
                return Ok(());
            }
            field.read(cx).text()
        } else {
            ""
        };
        if matches!(editor.kind, EditKind::Address) {
            let path = address(&editor.directory, text)?;
            self.cancel_editor(window, cx);
            self.act(Action::Go(path), window, cx);
            return Ok(());
        }
        if !self.terminal_lab || self.copying {
            return Err("文件操作当前不可用".into());
        }
        if self.probe
            && (matches!(editor.kind, EditKind::Recycle(_))
                || std::env::var_os("ATLAS_GPUI_FILE_OPS_ROOT").as_deref()
                    != Some(editor.directory.as_os_str()))
        {
            return Err("测试窗口禁止此操作".into());
        }
        let hwnd = native_handle(window)? as usize;
        let target = match &editor.kind {
            EditKind::Rename(path)
                if !valid_selection(
                    &self.path,
                    std::slice::from_ref(path),
                    &self.selected_paths(),
                ) =>
            {
                return Err("选择已变化，请重试".into());
            }
            EditKind::Rename(_) | EditKind::Create => Some(target_name(&editor.directory, text)?),
            EditKind::Recycle(items) => {
                if !valid_selection(&self.path, items, &self.selected_paths()) {
                    return Err("选择已变化，请重新确认".into());
                }
                None
            }
            EditKind::Move(task) => {
                task.claim(hwnd as isize, &self.path, self.probe)?;
                None
            }
            EditKind::Address => unreachable!(),
        };
        let Editor {
            kind, directory, ..
        } = self.editor.take().unwrap();
        self.file_busy = true;
        self.error = None;
        self.notice = Some("正在处理文件…".into());
        window.focus(&self.focus, cx);
        let worker = cx.background_spawn(async move {
            match (kind, target) {
                (EditKind::Create, Some(dest)) => fs::create_dir(&dest)
                    .map(|()| format!("已新建  ·  {}", dest.display()))
                    .map_err(|e| format!("无法新建文件夹  ·  {e}")),
                (EditKind::Rename(source), Some(dest)) => rename(&source, &dest)
                    .map(|()| format!("已重命名  ·  {}", dest.display()))
                    .map_err(|e| format!("无法重命名  ·  {e}")),
                (EditKind::Move(task), None) => task.run(),
                (EditKind::Recycle(items), None) => {
                    let n = items.len();
                    std::thread::Builder::new()
                        .name("atlas-recycle".into())
                        .spawn(move || recycle(hwnd, &directory, &items))
                        .map_err(|e| e.to_string())?
                        .join()
                        .map_err(|_| "Windows 回收操作中断".to_owned())?
                        .map(|()| format!("已移入回收站  ·  {n} 项"))
                }
                _ => unreachable!(),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = worker.await;
            let _ = cx.update(|window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.file_busy = false;
                    // Windows can partially complete a batch before cancellation.
                    this.refresh_file_views(window, cx);
                    // A listing refresh resets directory errors. Keep the operation
                    // outcome visible after that refresh, including failures.
                    this.notice =
                        Some(result.unwrap_or_else(|error| format!("操作未完成  ·  {error}")));
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
        Ok(())
    }

    fn commit_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(message) = self.submit_editor(window, cx) {
            self.error = Some(message);
            cx.notify();
        }
    }

    pub(super) fn editor_view(&self, cx: &mut Context<Self>) -> Div {
        let Some(editor) = &self.editor else {
            return div();
        };
        let color = if editor.field.is_some() {
            0x007668
        } else {
            0xb34530
        };
        let (verb, label) = match &editor.kind {
            EditKind::Address => ("前往", "地址".into()),
            EditKind::Create => ("新建", "文件夹".into()),
            EditKind::Rename(_) => ("保存", "重命名".into()),
            EditKind::Move(task) => ("确认移动", task.description()),
            EditKind::Recycle(items) => (
                "移入回收站",
                if let [path] = items.as_slice() {
                    format!(
                        "确认回收「{}」？",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    )
                } else {
                    format!("确认将选中的 {} 项移入回收站？", items.len())
                },
            ),
        };
        let button = |id: &'static str, caption: &'static str, bg: u32, fg: u32| {
            div()
                .id(id)
                .cursor_pointer()
                .flex_none()
                .rounded(px(7.))
                .px(px(12.))
                .py(px(7.))
                .bg(rgb(bg))
                .text_color(rgb(fg))
                .text_size(px(13.))
                .child(caption)
                .hover(|s| s.opacity(0.85))
        };
        div()
            .flex()
            .items_center()
            .gap(px(9.))
            .h(px(66.))
            .flex_none()
            .when(editor.field.is_none(), |s| s.track_focus(&editor.focus))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let Some(editor) = &this.editor else { return };
                if !editor.focus.is_focused(window)
                    || editor
                        .field
                        .as_ref()
                        .is_some_and(|f| f.read(cx).is_composing())
                {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "escape" => this.cancel_editor(window, cx),
                    // Recycle and move require an explicit click, never a held or stray Enter.
                    "enter" if !event.is_held && editor.field.is_some() => {
                        this.commit_editor(window, cx)
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(color))
                    .when(editor.field.is_none(), |s| s.flex_1())
                    .child(label),
            )
            .when_some(editor.field.clone(), |s, field| {
                s.child(div().min_w_0().flex_1().child(field))
            })
            .child(
                button("cancel-edit", "取消", 0xeff5f5, 0x31585a)
                    .on_click(cx.listener(|this, _, window, cx| this.cancel_editor(window, cx))),
            )
            .child(
                button("accept-edit", verb, color, 0xffffff)
                    .on_click(cx.listener(|this, _, window, cx| this.commit_editor(window, cx))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{address, rename, target_name, valid_selection};
    use std::{fs, path::Path};

    #[test]
    fn names_do_not_escape_the_directory_or_target_devices_or_streams() {
        let dir = Path::new(r"C:\example");
        for bad in [
            "..", ".", r"..\a", r"x\y", "con.txt", "aux", "NUL", "a:b", "x ", "a.", "", r"D:\dst",
        ] {
            assert!(target_name(dir, bad).is_err(), "{bad:?}");
        }
        assert_eq!(target_name(dir, "文档").unwrap(), dir.join("文档"));
        assert_eq!(address(dir, "..").unwrap(), Path::new(r"C:\"));
        assert_eq!(address(dir, "Q:").unwrap(), Path::new(r"Q:\"));
        assert_eq!(
            address(dir, r#""D:\有 空格""#).unwrap(),
            Path::new(r"D:\有 空格")
        );
    }

    #[test]
    fn only_the_confirmed_children_in_the_current_directory_can_be_changed() {
        let dir = Path::new(r"C:\example");
        let items = [dir.join("甲"), dir.join("乙")];
        assert!(valid_selection(dir, &items, &items));
        assert!(!valid_selection(dir, &[], &[]));
        assert!(!valid_selection(dir, &items, &items[1..]));
        assert!(!valid_selection(Path::new(r"C:\other"), &items, &items));
        for name in ["..", r"child\nested", "literal.", "CON.txt", "named:stream"] {
            let ambiguous = [dir.join(name)];
            assert!(!valid_selection(dir, &ambiguous, &ambiguous), "{name:?}");
        }
    }

    #[test]
    fn rename_never_replaces_an_existing_destination() {
        let dir = crate::test_directory();
        let source = dir.join("源.txt");
        let dest = dir.join("目标.txt");
        fs::write(&source, b"source").unwrap();
        fs::write(&dest, b"original").unwrap();
        assert!(rename(&source, &dest).is_err());
        assert_eq!(fs::read(&source).unwrap(), b"source");
        assert_eq!(fs::read(&dest).unwrap(), b"original");
        fs::remove_file(&dest).unwrap();
        rename(&source, &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"source");
        fs::remove_file(&dest).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
