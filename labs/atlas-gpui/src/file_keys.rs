//! Window-owned clipboard and background transfers for the browser panes.
mod actions;
mod bar;
mod cut;
mod import;
mod plan;
use atlas_rust::transfer::{self, Engine, Existing, Progress, Report, TransferOptions};
pub(crate) use cut::PendingMove;
use import::clipboard_batch;
use plan::{Decision, Outcome, Policy};
use std::{
    cell::RefCell,
    fs::File,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetDriveTypeW, GetFileInformationByHandle,
};
use windows_sys::Win32::System::DataExchange::{
    GetClipboardOwner, GetClipboardSequenceNumber, IsClipboardFormatAvailable,
};

#[derive(Default)]
struct Clipboard {
    private: bool,
    blocked_sequence: Option<u32>,
    selected: Option<Selection>,
}

thread_local! {
    static CLIPBOARD: RefCell<Clipboard> = RefCell::new(Clipboard::default());
}

/// Default window tests use a private clipboard, including the IME checks.
pub fn use_private_clipboard() {
    CLIPBOARD.with_borrow_mut(|c| {
        *c = Clipboard {
            private: true,
            blocked_sequence: None,
            selected: None,
        }
    });
}

fn sequence(hwnd: isize, private: bool) -> Result<u32, String> {
    if private {
        return Ok(1);
    }
    const CF_HDROP: u32 = 15;
    // Check the expected Windows owner, sequence and CF_HDROP format together.
    unsafe {
        let seq = GetClipboardSequenceNumber();
        if seq != 0
            && GetClipboardOwner() as isize == hwnd
            && IsClipboardFormatAvailable(CF_HDROP) != 0
            && seq == GetClipboardSequenceNumber()
        {
            return Ok(seq);
        }
    }
    Err("请先在本窗口复制文件。".into())
}

fn local_path(path: &Path) -> Result<(), String> {
    let mut parts = path.components();
    let local = matches!(
        parts.next(),
        Some(Component::Prefix(prefix)) if matches!(
            prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)
        )
    );
    let valid = path.is_absolute()
        && local
        && parts.all(|p| match p {
            Component::RootDir => true,
            Component::Normal(name) => !name.encode_wide().any(|c| c < 32 || c == b':' as u16),
            _ => false,
        });
    if !valid {
        return Err("请选择本地磁盘上的完整路径。".into());
    }
    let drive: Vec<_> = path
        .ancestors()
        .last()
        .unwrap()
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    // Accept local removable, fixed and RAM drives only.
    if !matches!(unsafe { GetDriveTypeW(drive.as_ptr()) }, 2 | 3 | 6) {
        return Err("复制仅支持本地驱动器。".into());
    }
    Ok(())
}

struct Selection {
    cut: bool,
    owner: isize,
    sequence: u32,
    batch: Arc<Batch>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    id: (u32, u32, u32),
    directory: bool,
}

// Never follow a link or allow a selected file to turn into a directory tree.
// Pin every component without delete sharing until the entire batch finishes.
fn pin_entry(path: &Path, directory: bool) -> Result<(File, Stamp), String> {
    let handle = File::options()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|e| format!("{} · {e}", path.display()))?;
    let meta = handle.metadata().map_err(|e| e.to_string())?;
    if meta.file_attributes() & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_REPARSE_POINT) != 0
        || if directory {
            !meta.is_dir()
        } else {
            !meta.is_file()
        }
    {
        return Err(format!(
            "项目类型已变更，或路径含链接或脱机项目 · {}",
            path.display()
        ));
    }
    let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
    // A successful GetFileInformationByHandle initializes the entire structure.
    if unsafe { GetFileInformationByHandle(handle.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let info = unsafe { info.assume_init() };
    if info.nFileIndexHigh == 0 && info.nFileIndexLow == 0 {
        return Err("无法确认项目标识。".into());
    }
    Ok((
        handle,
        Stamp {
            id: (
                info.dwVolumeSerialNumber,
                info.nFileIndexHigh,
                info.nFileIndexLow,
            ),
            directory,
        },
    ))
}

fn pin_directory(path: &Path) -> Result<(Vec<File>, Stamp), String> {
    local_path(path)?;
    let mut handles = Vec::new();
    let mut last = None;
    for part in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let (handle, stamp) = pin_entry(part, true)?;
        handles.push(handle);
        last = Some(stamp);
    }
    Ok((handles, last.ok_or("请选择目录。")?))
}

// A file-list selection has exactly one parent. Pin the ancestor chain once,
// irrespective of the number of selected rows.
struct Batch {
    paths: Vec<PathBuf>,
    stamps: Vec<Stamp>,
    parent: Stamp,
}

impl Batch {
    fn capture(entries: Vec<(PathBuf, bool)>) -> Result<(Self, Vec<File>), String> {
        let (paths, kinds): (Vec<_>, Vec<_>) = entries.into_iter().unzip();
        let parent = paths
            .first()
            .and_then(|p| p.parent())
            .ok_or("请选择文件或子目录。")?;
        let (mut guard, parent_stamp) = pin_directory(parent)?;
        let mut stamps = Vec::with_capacity(paths.len());
        for (path, directory) in paths.iter().zip(kinds) {
            let name = path.file_name().ok_or("请选择文件或子目录。")?;
            if path.parent() != Some(parent)
                || name.encode_wide().any(|c| c < 32 || c == b':' as u16)
            {
                return Err("请选择同一目录下的普通文件或子目录。".into());
            }
            let (handle, stamp) = pin_entry(path, directory)?;
            guard.push(handle);
            stamps.push(stamp);
        }
        Ok((
            Self {
                paths,
                stamps,
                parent: parent_stamp,
            },
            guard,
        ))
    }

    fn lock(&self, cancel: &AtomicBool) -> Result<Option<Vec<File>>, String> {
        let (mut guard, parent) = pin_directory(self.paths[0].parent().unwrap())?;
        if parent != self.parent {
            return Err("来源目录已更换，请重新复制。".into());
        }
        for (path, expected) in self.paths.iter().zip(&self.stamps) {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            let (handle, current) = pin_entry(path, expected.directory)?;
            if &current != expected {
                return Err(format!("来源已更换，请重新复制 · {}", path.display()));
            }
            guard.push(handle);
        }
        Ok(Some(guard))
    }
}

// Invalidate the previous internal selection even if this request is refused
// before publication. Do not modify the system clipboard until copy succeeds.
fn begin_copy() -> bool {
    CLIPBOARD.with_borrow_mut(|c| {
        c.selected = None;
        c.blocked_sequence = (!c.private).then(|| unsafe { GetClipboardSequenceNumber() });
        c.private
    })
}

fn publish_entries(
    entries: Vec<(PathBuf, bool)>,
    hwnd: isize,
    private: bool,
    cut: bool,
) -> Result<(), String> {
    if hwnd == 0 {
        return Err("没有可用的文件窗口。".into());
    }
    let (batch, _guard) = Batch::capture(entries)?;
    if !private {
        atlas_rust::desktop::copy_files(hwnd as _, &batch.paths, cut)?;
    }
    let seq = sequence(hwnd, private)?;
    CLIPBOARD.with_borrow_mut(|c| {
        c.selected = Some(Selection {
            cut,
            owner: hwnd,
            sequence: seq,
            batch: Arc::new(batch),
        })
    });
    Ok(())
}

fn paste(directory: &Path, hwnd: isize) -> Result<PendingCopy, String> {
    PendingCopy::new(clipboard_batch(hwnd)?, directory)
}

struct PendingCopy {
    batch: Arc<Batch>,
    directory: PathBuf,
    destination: Stamp,
    across: bool,
}

impl PendingCopy {
    fn new(batch: Arc<Batch>, directory: &Path) -> Result<Self, String> {
        let (_, destination) = pin_directory(directory)?;
        Ok(Self {
            batch,
            directory: directory.to_owned(),
            destination,
            across: false,
        })
    }

    fn still_selected(&self, hwnd: isize, path: &Path) -> bool {
        self.directory == path && import::still_selected(hwnd, &self.batch)
    }

    #[cfg(test)]
    fn run(
        self,
        options: &TransferOptions,
        cancel: &AtomicBool,
        update: impl Fn(Progress) + Sync,
    ) -> Result<Report, String> {
        match self.execute(options, Policy::Advanced, cancel, update)? {
            Outcome::Finished(report) => Ok(report),
            Outcome::Choose(..) => unreachable!(),
        }
    }
}

use crate::{Browser, terminal::native_handle};
use gpui::{AppContext, Context, Task, Window};
use std::time::Duration;

struct Running {
    started: std::time::Instant,
    stop: Arc<AtomicBool>,
    progress: Arc<Mutex<Progress>>,
    _refresh: Task<()>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(super) struct TransferState {
    show_details: bool,
    decision: Option<Decision>,
    ask: bool,
    options: TransferOptions,
    running: Option<Running>,
    summary: String,
    details: Vec<String>,
    failed: bool,
}

fn describe(report: &Report, engine: Engine) -> String {
    let label = if report.canceled && report.changed && engine == Engine::Robocopy {
        "已取消，目标可能有不完整文件"
    } else if report.canceled {
        "已取消"
    } else if report.errors > 0 {
        "复制有错误"
    } else {
        "复制完成"
    };
    match engine {
        Engine::Safe => format!(
            "{label}  ·  {} 个文件  ·  {}  ·  跳过 {}  ·  错误 {}",
            report.files,
            crate::places::bytes(report.bytes),
            report.skipped,
            report.errors
        ),
        Engine::Robocopy => format!(
            "Robocopy {label}  ·  {}/{} 批  ·  无需复制 {} 批  ·  错误 {}",
            report.completed_batches, report.total_batches, report.no_copy_batches, report.errors
        ),
    }
}

fn brief_result(report: &Report, engine: Engine, in_place: bool) -> String {
    if engine != Engine::Safe || report.errors != 0 || report.canceled {
        return describe(report, engine);
    }
    if report.skipped > 0 {
        return if report.changed {
            format!("复制完成，跳过 {} 项", report.skipped)
        } else {
            format!("已跳过 {} 项，目标未改变", report.skipped)
        };
    }
    if in_place && report.changed {
        return "已在原目录创建副本".into();
    }
    if report.files == 0 {
        return "复制完成".into();
    }
    format!(
        "已复制 {} 个文件  ·  {}",
        report.files,
        crate::places::bytes(report.bytes)
    )
}

impl Browser {
    fn ready_for_copy(&mut self, cx: &mut Context<Self>) -> bool {
        if self.copying || self.pending.is_some() || self.file_busy || self.editor.is_some() {
            self.notice = Some(
                if self.copying {
                    "复制进行中，请等待或取消当前任务。"
                } else {
                    "请先完成文件操作或等待目录载入。"
                }
                .into(),
            );
            cx.notify();
            return false;
        }
        self.error = None;
        true
    }

    pub fn file_shortcut(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let cut = key == "x";
        let publication = (cut || key == "c").then(begin_copy);
        if !self.ready_for_copy(cx) {
            return;
        }
        self.dismiss_transfer();
        let result = (|| -> Result<(), String> {
            let hwnd = native_handle(window)?;
            if let Some(private) = publication {
                let entries = self.selected_entries();
                let count = entries.len();
                if cut && self.probe && !private {
                    return Err("测试窗口仅允许使用隔离的剪切选区。".into());
                }
                publish_entries(entries, hwnd, private, cut)?;
                if self.system_clipboard_check
                    && let Some(dock) = &self.dock
                {
                    dock.update(cx, |d, _| d.note_publication());
                }
                self.notice = Some(if cut {
                    format!("已剪切 {count} 项  ·  在目标目录按 Ctrl+V 确认移动")
                } else {
                    format!("已复制 {count} 项到剪贴板")
                });
            } else if let Some(task) = PendingMove::from_clipboard(hwnd, &self.path)? {
                self.confirm_move(task, window, cx);
            } else {
                let task = paste(&self.path, hwnd)?;
                self.start_copy(task, TransferOptions::default(), Policy::Ask, window, cx);
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.error = Some(error);
        }
        cx.notify();
    }

    /// Copy directly to the other pane without taking over the Windows clipboard.
    pub(super) fn copy_to(
        &mut self,
        destination: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.ready_for_copy(cx) {
            return;
        }
        self.dismiss_transfer();
        let task = Batch::capture(self.selected_entries())
            .and_then(|(batch, _guard)| PendingCopy::new(Arc::new(batch), &destination));
        match task {
            Ok(mut task) => {
                task.across = true;
                self.start_copy(task, TransferOptions::default(), Policy::Ask, window, cx);
            }
            Err(message) => self.error = Some(message),
        }
        cx.notify();
    }

    fn start_copy(
        &mut self,
        task: PendingCopy,
        options: TransferOptions,
        policy: Policy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.copying = true;
        self.notice = Some(format!(
            "正在复制 {} 项至 {}",
            task.batch.paths.len(),
            task.directory.display()
        ));
        self.transfer = TransferState {
            options: options.clone(),
            ..Default::default()
        };
        let stop = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new(Progress::default()));
        let executor = cx.background_executor().clone();
        let refresh = cx.spawn(async move |this, cx| {
            loop {
                executor.timer(Duration::from_millis(125)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        self.transfer.running = Some(Running {
            started: std::time::Instant::now(),
            stop: stop.clone(),
            progress: progress.clone(),
            _refresh: refresh,
        });
        let engine = options.engine;
        let in_place = task.batch.parent == task.destination;
        let worker = cx.background_spawn(async move {
            task.execute(&options, policy, &stop, |update| {
                *progress.lock().unwrap() = update
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = worker.await;
            let _ = cx.update(|window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.copying = false;
                    let stopped = this
                        .transfer
                        .running
                        .take()
                        .is_some_and(|run| run.stop.load(Ordering::Relaxed));
                    match result {
                        Ok(Outcome::Choose(task, conflicts)) => {
                            this.notice = None;
                            if stopped {
                                this.notice = Some("已取消复制".into());
                            } else if this.can_paste_here(&task, window, cx) {
                                this.transfer.decision = Some(Decision::Conflicts(task, conflicts));
                            } else {
                                this.error = Some("来源或目标已改变，请重新粘贴。".into());
                            }
                            cx.notify();
                            return;
                        }
                        Ok(Outcome::Finished(report)) => {
                            if report.changed {
                                this.refresh_file_views(window, cx);
                            }
                            this.transfer.summary = describe(&report, engine);
                            this.notice = Some(brief_result(&report, engine, in_place));
                            this.transfer.failed = report.errors != 0;
                            this.transfer.details = report.notes;
                        }
                        Err(message) => {
                            this.transfer.summary = message;
                            this.transfer.failed = true;
                        }
                    }
                    if this.transfer.failed {
                        this.error = Some(
                            this.transfer
                                .details
                                .first()
                                .map(|line| {
                                    line.split_once(" · ")
                                        .map_or(line.as_str(), |(_, msg)| msg)
                                        .to_owned()
                                })
                                .unwrap_or_else(|| this.transfer.summary.clone()),
                        );
                        this.notice = None;
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fixture() -> PathBuf {
        use_private_clipboard();
        crate::test_directory()
    }

    fn copy_entries(entries: Vec<(PathBuf, bool)>, hwnd: isize) -> Result<(), String> {
        publish_entries(entries, hwnd, begin_copy(), false)
    }

    fn copy(path: &Path, hwnd: isize) -> Result<(), String> {
        copy_entries(vec![(path.to_owned(), false)], hwnd)
    }
    fn transfer(task: PendingCopy) -> Result<Report, String> {
        task.run(&TransferOptions::default(), &AtomicBool::new(false), |_| {})
    }

    fn ordinary(task: PendingCopy, policy: Policy) -> Result<Outcome, String> {
        task.execute(
            &TransferOptions::default(),
            policy,
            &AtomicBool::new(false),
            |_| {},
        )
    }

    #[test]
    fn ordinary_paste_never_extends_confirmation_to_a_changed_or_new_target() {
        let root = fixture();
        let dst = root.join("target");
        fs::create_dir(&dst).unwrap();
        for name in ["one", "two"] {
            fs::write(root.join(name), b"original").unwrap();
        }
        fs::write(dst.join("one"), b"old").unwrap();
        copy_entries(
            vec![(root.join("one"), false), (root.join("two"), false)],
            1,
        )
        .unwrap();
        for changed in ["one", "two"] {
            let Outcome::Choose(task, conflicts) =
                ordinary(paste(&dst, 1).unwrap(), Policy::Ask).unwrap()
            else {
                panic!("expected a decision before the first write")
            };
            assert_eq!(conflicts.len(), 1);
            assert!(!dst.join("two").exists());
            fs::write(dst.join(changed), b"changed after prompt").unwrap();
            assert!(ordinary(task, Policy::Replace(conflicts)).is_err());
            assert_eq!(fs::read(dst.join("one")).unwrap(), b"changed after prompt");
        }
        assert_eq!(fs::read(dst.join("two")).unwrap(), b"changed after prompt");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_file_and_folder_with_the_same_name_can_be_kept_or_skipped_but_not_replaced() {
        let root = fixture();
        let dst = root.join("target");
        fs::create_dir_all(dst.join("item.txt")).unwrap();
        let src = root.join("item.txt");
        fs::write(&src, b"sentinel").unwrap();
        copy(&src, 1).unwrap();
        for skip in [true, false] {
            let Outcome::Choose(task, conflicts) =
                ordinary(paste(&dst, 1).unwrap(), Policy::Ask).unwrap()
            else {
                panic!("expected file/folder conflict")
            };
            assert!(!conflicts[0].compatible(&task));
            let policy = if skip {
                Policy::Skip(conflicts)
            } else {
                Policy::KeepBoth
            };
            let Outcome::Finished(report) = ordinary(task, policy).unwrap() else {
                panic!()
            };
            assert_eq!(
                (report.errors, report.skipped, report.changed),
                (0, u64::from(skip), !skip)
            );
        }
        assert!(dst.join("item.txt").is_dir());
        assert_eq!(fs::read(dst.join("item - 副本.txt")).unwrap(), b"sentinel");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_folder_can_be_duplicated_but_never_pasted_into_itself() {
        let root = fixture();
        let folder = root.join("winget");
        fs::create_dir(&folder).unwrap();
        copy_entries(vec![(folder.clone(), true)], 1).unwrap();
        assert!(matches!(ordinary(paste(&folder, 1).unwrap(), Policy::Ask),
            Err(message) if message.contains("子文件夹")));
        let Outcome::Finished(report) = ordinary(paste(&root, 1).unwrap(), Policy::Ask).unwrap()
        else {
            panic!("an in-place duplicate should not prompt")
        };
        assert_eq!(
            brief_result(&report, Engine::Safe, true),
            "已在原目录创建副本"
        );
        assert!(root.join("winget - 副本").is_dir());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn blocked_copy_never_pastes_the_previous_selection_in_another_pane() {
        let root = fixture();
        let source = root.join("selected.txt");
        fs::write(&source, b"first").unwrap();
        copy(&source, 1).unwrap();
        let original = paste(&root, 1).unwrap();
        // A second Ctrl+C starts, but a busy pane prevents publication.
        assert!(begin_copy());
        assert!(paste(&root, 1).is_err());
        assert!(!original.still_selected(1, &root));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn canceled_robocopy_warns_about_partial_files_even_with_the_panel_closed() {
        let mut report = Report {
            canceled: true,
            ..Default::default()
        };
        assert!(!describe(&report, Engine::Robocopy).contains("不完整文件"));
        report.changed = true;
        assert!(describe(&report, Engine::Robocopy).contains("不完整文件"));
        assert!(!describe(&report, Engine::Safe).contains("不完整文件"));
    }

    #[test]
    fn selected_folder_and_file_copy_together_with_verification_and_skip_conflicts() {
        let root = fixture();
        let src = root.join("源");
        let sub = src.join("文件夹");
        let dst = root.join("目标");
        fs::create_dir_all(sub.join("empty")).unwrap();
        fs::create_dir_all(dst.join("文件夹")).unwrap();
        fs::write(src.join("root.txt"), b"original").unwrap();
        fs::write(sub.join("a"), b"child").unwrap();
        fs::write(sub.join("b"), b"new").unwrap();
        fs::write(dst.join("文件夹/b"), b"keep").unwrap();
        copy_entries(vec![(src.join("root.txt"), false), (sub, true)], 1).unwrap();
        let report = paste(&dst, 1)
            .unwrap()
            .run(
                &TransferOptions {
                    verify: true,
                    ..Default::default()
                },
                &AtomicBool::new(false),
                |_| {},
            )
            .unwrap();
        assert_eq!(
            (report.files, report.skipped, report.errors),
            (2, 1, 0),
            "{report:?}"
        );
        assert_eq!(fs::read(dst.join("root.txt")).unwrap(), b"original");
        assert_eq!(fs::read(dst.join("文件夹/a")).unwrap(), b"child");
        assert_eq!(fs::read(dst.join("文件夹/b")).unwrap(), b"keep");
        assert!(dst.join("文件夹/empty").is_dir());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn robocopy_preserves_existing_files_in_a_mixed_selection() {
        let root = fixture();
        let src = root.join("来源");
        let dst = root.join("目标");
        let sub = src.join("一 组");
        fs::create_dir_all(sub.join("data")).unwrap();
        fs::create_dir_all(dst.join("一 组")).unwrap();
        fs::write(src.join("read me.txt"), b"root").unwrap();
        fs::write(sub.join("data/file"), b"nested").unwrap();
        fs::write(sub.join("a"), b"new").unwrap();
        fs::write(dst.join("一 组/a"), b"existing").unwrap();
        copy_entries(vec![(src.join("read me.txt"), false), (sub, true)], 1).unwrap();
        let report = paste(&dst, 1)
            .unwrap()
            .run(
                &TransferOptions {
                    engine: Engine::Robocopy,
                    ..Default::default()
                },
                &AtomicBool::new(false),
                |_| {},
            )
            .unwrap();
        assert_eq!(
            (report.completed_batches, report.errors),
            (2, 0),
            "{report:?}"
        );
        assert_eq!(fs::read(dst.join("read me.txt")).unwrap(), b"root");
        assert_eq!(fs::read(dst.join("一 组/data/file")).unwrap(), b"nested");
        assert_eq!(fs::read(dst.join("一 组/a")).unwrap(), b"existing");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn replacement_is_bound_to_the_original_clipboard_and_directory_and_not_retained() {
        let root = fixture();
        let dst = root.join("dst");
        fs::create_dir(&dst).unwrap();
        let source = root.join("a");
        let target = dst.join("a");
        fs::write(&source, b"source").unwrap();
        fs::write(&target, b"old").unwrap();
        copy(&source, 1).unwrap();
        let pending = paste(&dst, 1).unwrap();
        assert!(pending.still_selected(1, &dst));
        assert!(!pending.still_selected(1, &root));
        copy(&source, 1).unwrap();
        assert!(!pending.still_selected(1, &dst));
        for policy in [Existing::Update, Existing::Overwrite] {
            fs::write(&target, b"old").unwrap();
            let report = paste(&dst, 1)
                .unwrap()
                .run(
                    &TransferOptions {
                        existing: policy,
                        ..Default::default()
                    },
                    &AtomicBool::new(false),
                    |_| {},
                )
                .unwrap();
            assert_eq!((report.files, report.errors), (1, 0), "{report:?}");
            assert_eq!(fs::read(&target).unwrap(), b"source");
            fs::write(&target, b"keep").unwrap();
            assert_eq!(transfer(paste(&dst, 1).unwrap()).unwrap().skipped, 1);
            assert_eq!(fs::read(&target).unwrap(), b"keep");
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_replaced_selected_folder_fails_the_whole_job_before_publication() {
        let root = fixture();
        let folder = root.join("source");
        let file = root.join("first");
        let destination = root.join("destination");
        fs::create_dir(&destination).unwrap();
        fs::create_dir(&folder).unwrap();
        fs::write(&file, "original").unwrap();
        copy_entries(vec![(file, false), (folder.clone(), true)], 1).unwrap();
        let task = paste(&destination, 1).unwrap();
        fs::rename(&folder, root.join("old")).unwrap();
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("replacement"), "wrong").unwrap();
        assert!(transfer(task).is_err());
        assert_eq!(fs::read_dir(destination).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn directory_copy_rejects_recursion_and_respects_cancellation() {
        let root = fixture();
        let src = root.join("src");
        let sub = src.join("child");
        let dst = root.join("dst");
        fs::create_dir_all(&sub).unwrap();
        fs::create_dir(&dst).unwrap();
        copy_entries(vec![(src, true)], 1).unwrap();
        assert!(transfer(paste(&sub, 1).unwrap()).unwrap().errors > 0);
        assert_eq!(fs::read_dir(&sub).unwrap().count(), 0);
        let task = paste(&dst, 1).unwrap();
        let report = task
            .run(&TransferOptions::default(), &AtomicBool::new(true), |_| {})
            .unwrap();
        assert!(report.canceled && !report.changed && report.errors == 0);
        assert_eq!(fs::read_dir(&dst).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn paste_captures_the_selected_file_and_destination_before_worker_runs() {
        let root = fixture();
        let dir = root.join("目标 1");
        fs::create_dir(&dir).unwrap();
        let source = root.join("材料 📁.txt");
        fs::write(&source, "原件").unwrap();
        copy(&source, 1).unwrap();
        let work = paste(&dir, 1).unwrap();
        let another = root.join("其他.txt");
        fs::write(&another, "other").unwrap();
        copy(&another, 1).unwrap();
        let report = std::thread::spawn(move || transfer(work))
            .join()
            .unwrap()
            .unwrap();
        assert_eq!((report.files, report.errors, report.skipped), (1, 0, 0));
        let target = dir.join("材料 📁.txt");
        assert_eq!(fs::read_to_string(&target).unwrap(), "原件");
        assert_eq!(fs::read_to_string(&source).unwrap(), "原件");
        fs::remove_file(target).unwrap();
        fs::remove_file(source).unwrap();
        fs::remove_file(another).unwrap();
        fs::remove_dir(dir).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn reject_invalid_clipboard_sources_and_nonlocal_destinations() {
        let root = fixture();
        let file = root.join("示例.txt");
        fs::write(&file, "real").unwrap();
        assert!(copy(&file, 0).is_err());
        assert!(copy(&root, 1).is_err());
        assert!(copy(Path::new(r"\\server\share\file"), 1).is_err());
        assert!(copy(Path::new(r"\\?\GLOBALROOT\Device\HarddiskVolume1\work"), 1).is_err());
        assert!(copy(Path::new(r"C:\work\..\file"), 1).is_err());
        assert!(copy(Path::new(r"C:\work\file:stream"), 1).is_err());
        assert!(paste(&root, 1).is_err());
        copy(&file, 1).unwrap();
        assert!(paste(&root, 2).is_err());
        assert!(paste(Path::new(r"\\server\share"), 1).is_err());
        assert!(paste(Path::new(r".\relative"), 1).is_err());
        fs::remove_file(file).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn a_changed_source_can_never_turn_a_single_file_paste_into_a_tree_copy() {
        let root = fixture();
        let source = root.join("source");
        let dir = root.join("target");
        fs::write(&source, "original").unwrap();
        fs::create_dir(&dir).unwrap();
        copy(&source, 1).unwrap();
        let work = paste(&dir, 1).unwrap();
        let held = root.join("original");
        fs::rename(&source, &held).unwrap();
        fs::create_dir(&source).unwrap();
        fs::write(source.join("child"), "child").unwrap();
        assert!(transfer(work).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_file(source.join("child")).unwrap();
        fs::remove_dir(&source).unwrap();
        fs::write(&source, "replacement").unwrap();
        assert!(transfer(paste(&dir, 1).unwrap()).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_file(source).unwrap();
        fs::remove_file(held).unwrap();
        fs::remove_dir(dir).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn destination_replaced_before_start_is_not_written() {
        let root = fixture();
        let source = root.join("file.txt");
        fs::write(&source, "source").unwrap();
        let dir = root.join("selected");
        fs::create_dir(&dir).unwrap();
        copy(&source, 1).unwrap();
        let work = paste(&dir, 1).unwrap();
        let moved = root.join("renamed");
        fs::rename(&dir, &moved).unwrap();
        fs::create_dir(&dir).unwrap();
        assert!(transfer(work).is_err());
        fs::remove_file(source).unwrap();
        fs::remove_dir(moved).unwrap();
        fs::remove_dir(dir).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn conflict_stays_untouched_and_new_clipboard_content_cancels_a_later_paste() {
        let root = fixture();
        let dir = root.join("dest");
        fs::create_dir(&dir).unwrap();
        let source = root.join("sample.txt");
        let target = dir.join("sample.txt");
        fs::write(&source, "mine").unwrap();
        copy(&source, 1).unwrap();
        let work = paste(&dir, 1).unwrap();
        fs::write(&target, "different").unwrap();
        let report = transfer(work).unwrap();
        assert_eq!((report.files, report.errors, report.skipped), (0, 0, 1));
        assert_eq!(fs::read_to_string(&target).unwrap(), "different");
        use_private_clipboard();
        assert!(paste(&dir, 1).is_err());
        fs::remove_file(target).unwrap();
        fs::remove_file(source).unwrap();
        fs::remove_dir(dir).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
