//! Native Windows desktop. Worker threads exchange paths and results with the UI thread.
//! Synchronous list-view display requests only read the current immutable row snapshot.
pub mod browser;
mod map;
mod native;
mod shell;
pub use shell::{copied_files, copy as copy_files, open as open_file};
mod shell_operation;
mod workspace;

use crate::{mft, scan, storage, transfer};
pub use browser::browse_metrics;
use browser::{Listing, Tab};
use native::*;
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, Sender},
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        FindClose, FindFirstFileW, GetLogicalDrives, MoveFileW, WIN32_FIND_DATAW,
    },
    System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
    UI::{Controls::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

fn size(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let mut val = n as f64;
    let mut unit = "B";
    for next in ["KiB", "MiB", "GiB", "TiB", "PiB"] {
        val /= 1024.;
        unit = next;
        if val < 1024. {
            break;
        }
    }
    format!("{val:.1} {unit}")
}
enum Event {
    Browse {
        tab: u64,
        generation: u64,
        path: PathBuf,
        cursor: Option<usize>,
        selection: Vec<OsString>,
        file_input: bool,
        order: (OsString, i32, bool),
        data: Result<(Listing, Vec<usize>), String>,
    },
    Scan(Result<(scan::ScanResult, String), String>),
    Transfer(usize, transfer::Report),
    Shell(Result<Option<u32>, String>),
    Storage(Result<Vec<storage::Volume>, String>),
}
struct Job {
    sources: Vec<PathBuf>,
    destination: PathBuf,
    options: transfer::TransferOptions,
    sibling_requested: bool,
    cancel: Arc<AtomicBool>,
    progress: Arc<Mutex<Option<transfer::Progress>>>,
    status: String,
    detail: String,
    done: bool,
}
struct App {
    win: Window,
    page: i32,
    tabs: Vec<Tab>,
    active: usize,
    next_id: u64,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    places: Vec<PathBuf>,
    name_action: Option<(Option<PathBuf>, PathBuf)>,
    sources: Vec<PathBuf>,
    advanced_copy: bool,
    jobs: Vec<Job>,
    running: Option<usize>,
    shell_busy: bool,
    completed_cut: Option<u32>,
    closing: bool,
    scan_stop: Option<Arc<AtomicBool>>,
    result: Option<Arc<scan::ScanResult>>,
    scan_source: String,
    node: usize,
    scan_ids: Arc<Vec<usize>>,
    top: bool,
    volumes: Vec<storage::Volume>,
    disk_busy: bool,
}

/// Recycle through the shell's IFileOperation on an STA worker. No fallback to unlink.
pub fn recycle_files(owner: usize, paths: &[PathBuf]) -> Result<(), String> {
    shell::operate(owner, paths, None)
}

pub fn move_files(owner: usize, paths: &[PathBuf], target: &Path) -> Result<(), String> {
    shell::operate(owner, paths, Some(target))
}

pub fn clear_completed_cut(owner: usize, sequence: u32) -> bool {
    shell::clear_completed_cut(owner as _, sequence)
}

pub fn valid_file_name(name: &OsStr) -> bool {
    let p = Path::new(name);
    let text = name.to_string_lossy();
    let stem = text
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "AUX" | "PRN" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        });
    p.components().count() == 1
        && matches!(p.components().next(), Some(Component::Normal(_)))
        && !text.ends_with(['.', ' '])
        && !reserved
        && !text.chars().any(|c| c < ' ' || r#"\/:*?"<>|"#.contains(c))
}

pub fn run(initial: Option<PathBuf>) -> Result<(), String> {
    let hr = unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as _) };
    if hr < 0 {
        return Err(format!("无法初始化 Windows Shell（{hr:#x}）。"));
    }
    let result = run_window(initial);
    unsafe {
        CoUninitialize();
    }
    result
}
fn run_window(initial: Option<PathBuf>) -> Result<(), String> {
    map::register();
    let mut win = Window::new()?;
    for (id, caption) in [(10, "文件浏览"), (12, "空间分析"), (13, "磁盘信息")] {
        win.add(
            id,
            "Button",
            caption,
            WS_TABSTOP | (BS_RADIOBUTTON | BS_PUSHLIKE) as u32,
        )?;
    }
    win.button(11, "复制进度")?;
    win.label(14, "Atlas   /   文件工作台")?;
    win.label(15, "就绪")?;
    win.add(
        124,
        "Button",
        "显示隐藏和系统项目",
        WS_TABSTOP | BS_AUTOCHECKBOX as u32,
    )?;
    win.add(100, "SysTabControl32", "", WS_TABSTOP | TCS_FOCUSNEVER)?;
    for (id, caption) in [
        (101, "＋ 标签"),
        (102, "关闭标签"),
        (103, "← 后退"),
        (104, "前进 →"),
        (105, "↑ 上级"),
        (107, "转到"),
        (108, "刷新"),
        (111, "新建文件夹"),
        (112, "重命名"),
        (113, "剪切"),
        (114, "复制"),
        (115, "粘贴"),
        (116, "回收"),
        (117, "高级复制…"),
        (118, "分析空间"),
        (123, "全选"),
        (120, "确定"),
        (121, "取消"),
    ] {
        win.button(id, caption)?;
    }
    win.edit(106, "输入目录或文件路径")?;
    win.edit(109, "筛选名称")?;
    win.edit(119, "输入名称")?;
    win.combo(122, &[])?;
    win.list(
        110,
        &[
            ("名称", 345),
            ("类型", 125),
            ("大小", 125),
            ("修改时间", 180),
        ],
        true,
    )?;
    win.label(200, "请从文件浏览选择复制来源。")?;
    win.edit(201, "目标文件夹的完整路径")?;
    win.button(202, "选择目标…")?;
    win.combo(
        203,
        &[
            "Atlas 安全复制",
            "Windows Robocopy",
            #[cfg(feature = "sibling-copy-lab")]
            "同目录安全复制（实验）",
        ],
    )?;
    win.combo(204, &["跳过同名文件", "覆盖同名文件"])?;
    win.add(
        205,
        "Button",
        "复制后校验 SHA-256",
        WS_TABSTOP | BS_AUTOCHECKBOX as u32,
    )?;
    win.add(
        206,
        "Button",
        "可续传 /Z",
        WS_TABSTOP | BS_AUTOCHECKBOX as u32,
    )?;
    win.button(207, "开始复制")?;
    win.button(208, "取消任务")?;
    win.button(212, "继续高级复制…")?;
    win.list(
        209,
        &[
            ("状态", 150),
            ("来源", 220),
            ("目标目录", 250),
            ("进度", 330),
        ],
        false,
    )?;
    win.add(
        210,
        "Edit",
        "",
        ES_MULTILINE as u32 | ES_READONLY as u32 | ES_AUTOVSCROLL as u32 | WS_VSCROLL | WS_TABSTOP,
    )?;
    win.label(211, "就绪")?;
    win.edit(300, "输入目录或驱动器根路径")?;
    win.button(301, "选择目录…")?;
    win.combo(311, &[])?;
    win.combo(
        302,
        &["自动 · NTFS 整卷使用 MFT", "普通目录扫描", "NTFS 整卷 MFT"],
    )?;
    for (id, caption) in [
        (303, "开始扫描"),
        (304, "取消扫描"),
        (305, "↑ 上一级"),
        (306, "在文件浏览中定位"),
        (307, "最大文件 · 前 100"),
    ] {
        win.button(id, caption)?;
    }
    win.list(
        308,
        &[
            ("名称", 335),
            ("逻辑大小", 125),
            ("类型", 90),
            ("位置", 370),
        ],
        false,
    )?;
    win.add(309, "AtlasRustTreemap", "空间分布", 0)?;
    win.label(310, "选择文件夹或驱动器。")?;
    win.button(400, "重新检测")?;
    win.list(
        401,
        &[
            ("盘符", 70),
            ("卷标", 140),
            ("文件系统", 95),
            ("介质", 110),
            ("总线", 95),
            ("型号", 250),
            ("容量", 100),
            ("可用", 100),
        ],
        false,
    )?;
    win.add(
        402,
        "Edit",
        "",
        ES_MULTILINE as u32 | ES_READONLY as u32 | WS_VSCROLL | WS_TABSTOP,
    )?;
    win.label(403, "卷与物理设备")?;
    let (tx, rx) = mpsc::channel();
    let mut app = App {
        win,
        page: 0,
        tabs: vec![Tab::new(0)],
        active: 0,
        next_id: 1,
        tx,
        rx,
        places: vec![],
        name_action: None,
        sources: vec![],
        advanced_copy: false,
        jobs: vec![],
        running: None,
        shell_busy: false,
        completed_cut: None,
        closing: false,
        scan_stop: None,
        result: None,
        scan_source: String::new(),
        node: 0,
        scan_ids: Arc::default(),
        top: false,
        volumes: vec![],
        disk_busy: false,
    };
    app.init_places();
    app.sync_tabs();
    app.page(0);
    let path = initial.unwrap_or_else(|| {
        std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\"))
    });
    app.navigate(path, None, vec![]);
    unsafe {
        ShowWindow(app.win.h, SW_SHOW);
        SetTimer(app.win.h, 1, 100, None);
    }
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        loop {
            match GetMessageW(&mut msg, null_mut(), 0, 0) {
                0 => break,
                -1 => return Err(std::io::Error::last_os_error().to_string()),
                _ => (),
            }
            let shortcut = msg.message == WM_KEYDOWN && app.key(msg.wParam as u16, msg.hwnd);
            if !shortcut && IsDialogMessageW(app.win.h, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            for event in actions() {
                app.action(event)
            }
            app.poll();
        }
    }
    Ok(())
}
impl App {
    fn get(&self, id: i32) -> windows_sys::Win32::Foundation::HWND {
        self.win.get(id)
    }
    fn status(&self, text: impl AsRef<OsStr>) {
        title(self.get(15), text)
    }
    fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }
    fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }
    fn init_places(&mut self) {
        self.places.clear();
        let mut labels = vec!["快速访问…".to_owned()];
        let mut drives = vec!["选择驱动器…".to_owned()];
        for (name, id) in [("桌面", 16), ("文档", 5)] {
            if let Some(dir) = shell::known_folder(id) {
                labels.push(name.into());
                self.places.push(dir);
            }
        }
        let mask = unsafe { GetLogicalDrives() };
        for i in 0..26 {
            if mask & (1 << i) != 0 {
                let p = format!("{}:\\", (b'A' + i) as char);
                labels.push(p.clone());
                drives.push(p.clone());
                self.places.push(p.into());
            }
        }
        combo_values(
            self.get(311),
            &drives.iter().map(String::as_str).collect::<Vec<_>>(),
        );
        combo_values(
            self.get(122),
            &labels.iter().map(String::as_str).collect::<Vec<_>>(),
        );
    }
    fn layout(&self) {
        let w = &self.win;
        let (width, height) = w.dims();
        let compact = width < 680;
        let nav_x = if compact { 65 } else { 190 };
        let brand = if compact {
            "Atlas"
        } else {
            "Atlas   /   文件工作台"
        };
        if value(w.get(14)) != OsStr::new(brand) {
            title(w.get(14), brand);
        }
        w.at(14, 14, 16, nav_x - 18, 26);
        let step = ((width - 148 - nav_x) / 3).min(104);
        for (i, id) in [10, 12, 13].into_iter().enumerate() {
            w.at(id, nav_x + i as i32 * step, 8, step - 5, 36);
        }
        w.at(11, width - 144, 10, 128, 31);
        w.at(15, 16, height - 31, width - 32, 25);
        match self.page {
            0 => {
                w.at(124, width - 201, height - 34, 185, 30);
                w.at(15, 16, height - 31, width - 230, 25);
                w.at(100, 14, 57, width - 194, 32);
                w.at(101, width - 174, 56, 74, 29);
                w.at(102, width - 95, 56, 80, 29);
                w.at(122, 14, 96, 112, 270);
                w.at(103, 132, 96, 72, 28);
                w.at(104, 209, 96, 72, 28);
                w.at(105, 286, 96, 72, 28);
                w.at(106, 363, 96, width - 501, 28);
                w.at(107, width - 134, 96, 56, 28);
                w.at(108, width - 73, 96, 58, 28);
                let mut x = 14;
                for (id, sz) in [
                    (111, 94),
                    (112, 74),
                    (113, 55),
                    (114, 55),
                    (115, 55),
                    (116, 55),
                    (117, 83),
                    (118, 88),
                    (123, 52),
                ] {
                    w.at(id, x, 136, sz, 29);
                    x += sz + 5;
                }
                w.at(109, x + 6, 136, width - x - 21, 29);
                for id in [119, 120, 121] {
                    unsafe {
                        ShowWindow(
                            w.get(id),
                            if self.name_action.is_some() {
                                SW_SHOWNA
                            } else {
                                SW_HIDE
                            },
                        );
                    }
                }
                let y = if self.name_action.is_some() {
                    w.at(119, 14, 177, width - 185, 30);
                    w.at(120, width - 162, 177, 70, 30);
                    w.at(121, width - 84, 177, 69, 30);
                    219
                } else {
                    178
                };
                w.at(110, 14, y, width - 29, height - y - 41);
            }
            1 if !self.advanced_copy => {
                w.at(212, 16, 57, 134, 32);
                w.at(208, width - 123, 57, 107, 32);
                let split = ((height - 128) * 2 / 3).max(70);
                w.at(209, 16, 98, width - 32, split);
                w.at(210, 16, 105 + split, width - 32, height - 147 - split);
            }
            1 => {
                w.at(200, 16, 58, width - 32, 41);
                w.at(201, 16, 104, width - 158, 30);
                w.at(202, width - 132, 104, 116, 30);
                w.at(203, 16, 146, 210, 130);
                w.at(204, 237, 146, 162, 140);
                if width >= 740 {
                    w.at(205, 415, 145, 192, 32);
                    w.at(206, 610, 145, 120, 32);
                } else {
                    w.at(205, 237, 239, 166, 32);
                    w.at(206, 408, 239, 105, 32);
                }
                w.at(211, 16, 190, width - 33, 44);
                w.at(207, 16, 239, 101, 33);
                w.at(208, 127, 239, 102, 33);
                w.at(209, 16, 286, width - 32, (height - 469).max(85));
                w.at(210, 16, (height - 175).max(380), width - 32, 132);
            }
            2 => {
                w.at(300, 16, 62, width - 171, 31);
                w.at(301, width - 144, 62, 128, 31);
                w.at(302, 16, 105, 226, 135);
                w.at(303, 252, 104, 92, 31);
                w.at(304, 354, 104, 91, 31);
                w.at(311, 457, 105, 145, 275);
                w.at(310, 16, 147, width - 32, 45);
                w.at(305, 16, 199, 94, 30);
                w.at(306, 120, 199, 160, 30);
                w.at(307, 290, 199, 170, 30);
                let avail = height - 286;
                let map_height = if self.top { 0 } else { (avail / 2).max(55) };
                unsafe {
                    ShowWindow(w.get(309), if self.top { SW_HIDE } else { SW_SHOWNA });
                }
                w.at(309, 16, 244, width - 32, map_height);
                w.at(
                    308,
                    16,
                    244 + map_height + 4,
                    width - 32,
                    avail - map_height - 4,
                );
            }
            3 => {
                w.at(403, 16, 62, width - 182, 29);
                w.at(400, width - 143, 56, 127, 33);
                w.at(401, 16, 105, width - 32, (height - 306).max(90));
                w.at(402, 16, (height - 188).max(209), width - 32, 145);
            }
            _ => (),
        }
    }
    fn page(&mut self, page: i32) {
        if self.page == 0 {
            self.remember_selection();
        }
        let returning_to_files = self.page == 1 && page == 0;
        self.page = page;
        for id in [10, 12, 13] {
            send(self.get(id), BM_SETCHECK, (id == page + 10) as usize, 0);
        }
        self.win.view(page);
        if page == 1 {
            if !self.advanced_copy {
                for id in (200..=207).chain([211]) {
                    unsafe { ShowWindow(self.get(id), SW_HIDE) };
                }
            }
            if self.advanced_copy || self.sources.is_empty() {
                unsafe { ShowWindow(self.get(212), SW_HIDE) };
            }
        }
        self.layout();
        match page {
            0 => {
                self.show_browser();
                if returning_to_files {
                    unsafe { SetFocus(self.get(110)) };
                }
            }
            1 => {
                self.queue_options(false);
                self.update_jobs();
            }
            2 => {
                if value(self.get(300)).is_empty() {
                    title(self.get(300), &self.tab().path)
                }
                self.scan_controls();
            }
            3 if self.volumes.is_empty() && !self.disk_busy => self.detect(),
            _ => (),
        }
    }
    fn sync_tabs(&self) {
        let h = self.get(100);
        send(h, TCM_DELETEALLITEMS, 0, 0);
        for (i, t) in self.tabs.iter().enumerate() {
            let name = t.path.file_name().unwrap_or(t.path.as_os_str());
            let text = if name.is_empty() {
                wide("新标签")
            } else {
                wide(name)
            };
            unsafe {
                let mut item: TCITEMW = std::mem::zeroed();
                item.mask = TCIF_TEXT;
                item.pszText = text.as_ptr() as _;
                send(h, TCM_INSERTITEMW, i, &item as *const _ as _);
            }
        }
        send(h, TCM_SETCURSEL, self.active, 0);
    }
    fn remember_selection(&mut self) {
        let names = selected(self.get(110))
            .into_iter()
            .filter_map(|i| {
                self.tab()
                    .selected_path(i)?
                    .file_name()
                    .map(OsStr::to_owned)
            })
            .collect();
        self.tab_mut().selection = names;
    }
    fn selected_paths(&self) -> Vec<PathBuf> {
        selected(self.get(110))
            .into_iter()
            .filter_map(|i| self.tab().selected_path(i))
            .collect()
    }
    fn show_browser(&self) {
        let t = self.tab();
        title(self.get(106), &t.path);
        if value(self.get(109)) != t.filter {
            title(self.get(109), &t.filter);
        }
        enabled(self.get(103), t.cursor > 0);
        enabled(self.get(104), t.cursor + 1 < t.history.len());
        enabled(self.get(111), !t.path.as_os_str().is_empty());
        send(self.get(124), BM_SETCHECK, t.show_hidden as _, 0);
        self.show_browser_results();
    }
    fn show_browser_results(&self) {
        let t = self.tab();
        self.show_file_rows(false, None);
        if t.message.is_empty() {
            let skipped = if t.skipped > 0 {
                format!("    ·    无法读取 {} 项", t.skipped)
            } else {
                String::new()
            };
            self.status(format!(
                "{} 个项目    ·    显示 {} 项{skipped}",
                t.entries.len(),
                t.visible.len()
            ))
        } else {
            self.status(&t.message)
        }
    }
    fn show_file_rows(&self, background: bool, focused: Option<&OsStr>) {
        let t = self.tab();
        let h = self.get(110);
        let ids = t.visible.clone();
        let data = t.entries.clone();
        select(h, usize::MAX, false);
        rows(h, ids.len(), move |row, col| {
            ids.get(row).map(|i| data[*i].cell(col)).unwrap_or_default()
        });
        let selection: std::collections::HashSet<_> = t.selection.iter().collect();
        let mut first = true;
        for (row, i) in t.visible.iter().enumerate() {
            let name = &t.entries[*i].name;
            if focused == Some(name.as_os_str()) {
                unsafe {
                    let mut item: LVITEMW = std::mem::zeroed();
                    item.stateMask = LVIS_FOCUSED;
                    item.state = LVIS_FOCUSED;
                    send(h, LVM_SETITEMSTATE, row, &item as *const _ as _);
                }
            }
            if selection.contains(name) {
                if first && !background {
                    focus_row(h, row);
                    first = false
                } else {
                    select(h, row, true)
                }
            }
        }
    }
    fn navigate(&mut self, path: PathBuf, cursor: Option<usize>, selection: Vec<OsString>) {
        let base = if self.tab().path.as_os_str().is_empty() {
            std::env::current_dir().unwrap_or_default()
        } else {
            self.tab().path.clone()
        };
        let path = base.join(path);
        let path = std::path::absolute(&path).unwrap_or(path);
        if self.page == 0 && self.name_action.is_some() && self.tab().path != path {
            self.name_action = None;
            self.layout();
        }
        self.load_directory(self.active, path, cursor, selection, false);
    }
    fn load_directory(
        &mut self,
        index: usize,
        path: PathBuf,
        cursor: Option<usize>,
        selection: Vec<OsString>,
        background: bool,
    ) {
        let tx = self.tx.clone();
        let t = &mut self.tabs[index];
        t.generation += 1;
        let generation = t.generation;
        let tab = t.id;
        let mut order = (t.filter.clone(), t.column, t.reverse);
        let show_hidden = t.show_hidden;
        let stop = Arc::new(AtomicBool::new(false));
        if let Some(old) = t.loading.replace(browser::BrowseRequest {
            cancel: stop.clone(),
            background,
        }) {
            old.cancel.store(true, Ordering::Relaxed);
        }
        if !background {
            t.message = "正在读取目录…".into();
            self.status("正在读取目录…");
        }
        std::thread::spawn(move || {
            let mut selection = selection;
            let file_input = !background && path.is_file();
            let location = if file_input {
                order.0.clear();
                // The address may use a different case than the stored filename.
                let name = unsafe {
                    let mut data: WIN32_FIND_DATAW = std::mem::zeroed();
                    let f = FindFirstFileW(wide(&path).as_ptr(), &mut data);
                    if f != windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE {
                        FindClose(f);
                        let end = data
                            .cFileName
                            .iter()
                            .position(|x| *x == 0)
                            .unwrap_or(data.cFileName.len());
                        OsString::from_wide(&data.cFileName[..end])
                    } else {
                        path.file_name().unwrap_or_default().to_owned()
                    }
                };
                selection = vec![name];
                path.parent().unwrap_or(&path).to_owned()
            } else {
                path
            };
            let data = browser::read(&location, show_hidden, &selection, &stop).map(|listing| {
                let sorted = browser::order(&listing.entries, &order.0, order.1, order.2);
                (listing, sorted)
            });
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let _ = tx.send(Event::Browse {
                tab,
                generation,
                path: location,
                cursor,
                selection,
                file_input,
                order,
                data,
            });
        });
    }
    fn refresh(&mut self) {
        self.remember_selection();
        self.navigate(
            self.tab().path.clone(),
            Some(self.tab().cursor),
            self.tab().selection.clone(),
        );
    }
    fn open_row(&mut self, i: i32) {
        if i < 0 {
            return;
        }
        if let Some(path) = self.tab().selected_path(i as usize) {
            if self.tab().entries[self.tab().visible[i as usize]].directory {
                self.navigate(path, None, vec![])
            } else if let Err(err) = shell::open(self.win.h, &path) {
                self.status(err)
            }
        }
    }
    fn switch_tab(&mut self, i: usize) {
        if i < self.tabs.len() {
            self.remember_selection();
            self.active = i;
            self.name_action = None;
            self.sync_tabs();
            self.show_browser();
            self.layout();
        }
    }
    fn new_tab(&mut self) {
        self.remember_selection();
        let path = self.tab().path.clone();
        self.tabs.push(Tab::new(self.next_id));
        self.next_id += 1;
        self.active = self.tabs.len() - 1;
        self.name_action = None;
        self.sync_tabs();
        self.show_browser();
        self.layout();
        self.navigate(path, None, vec![]);
    }
    fn names(&mut self, rename: bool) {
        let src = if rename {
            let selected = self.selected_paths();
            if selected.len() != 1 {
                self.status("请只选中一个要重命名的项目。");
                return;
            }
            Some(selected[0].clone())
        } else {
            None
        };
        let text = src
            .as_ref()
            .and_then(|p| p.file_name())
            .unwrap_or(OsStr::new(""));
        title(self.get(119), text);
        self.name_action = Some((src, self.tab().path.clone()));
        self.layout();
        unsafe {
            SetFocus(self.get(119));
        }
        send(self.get(119), EM_SETSEL, 0, -1);
    }
    fn submit_name(&mut self) {
        let Some((src, parent)) = self.name_action.clone() else {
            return;
        };
        let name = value(self.get(119));
        if !valid_file_name(&name) {
            self.status("请输入有效的单个文件或目录名称。");
            return;
        }
        let target = parent.join(&name);
        let result = if let Some(src) = src {
            if src == target {
                Ok(())
            } else if unsafe { MoveFileW(wide(src).as_ptr(), wide(&target).as_ptr()) } == 0 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(())
            }
        } else {
            std::fs::create_dir(&target)
        };
        match result {
            Ok(()) => {
                self.name_action = None;
                self.layout();
                self.navigate(parent, Some(self.tab().cursor), vec![name]);
            }
            Err(e) => self.status(e.to_string()),
        }
    }
    fn copy(&self, cut: bool) {
        match shell::copy(self.win.h, &self.selected_paths(), cut) {
            Ok(()) => self.status(if cut {
                "已剪切，可在目标目录中粘贴。"
            } else {
                "已复制选区，可在目标目录中粘贴。"
            }),
            Err(e) => self.status(e),
        }
    }
    fn shell(&mut self, paths: Vec<PathBuf>, dest: Option<(PathBuf, u32)>) {
        if paths.is_empty() {
            self.status("请先选择文件或目录。");
            return;
        }
        if self.shell_busy {
            self.status("请等待正在执行的文件操作。");
            return;
        }
        if dest.is_none()
            && !yes(
                self.win.h,
                &format!("将选中的 {} 个项目移入回收站？", paths.len()),
            )
        {
            return;
        }
        self.shell_busy = true;
        self.status("Windows 正在处理文件操作…");
        let tx = self.tx.clone();
        let h = self.win.h as usize;
        std::thread::spawn(move || {
            let result = shell::operate(h, &paths, dest.as_ref().map(|(p, _)| p.as_path()));
            let _ = tx.send(Event::Shell(result.map(|()| dest.map(|(_, seq)| seq))));
        });
    }
    fn action(&mut self, a: Action) {
        match a {
            Action::Command(id, code) => self.command(id, code),
            Action::Resize => self.layout(),
            Action::Close => self.close(),
            Action::Double(110, i) => self.open_row(i),
            Action::Double(308, i) if i >= 0 => {
                if let Some(&node) = self.scan_ids.get(i as usize) {
                    self.map_click(node);
                }
            }
            Action::Sort(col) => {
                self.remember_selection();
                let t = self.tab_mut();
                t.reverse = t.column == col && !t.reverse;
                t.column = col;
                t.reorder();
                self.show_browser_results();
            }
            Action::Tab => {
                let i = send(self.get(100), TCM_GETCURSEL, 0, 0);
                if i >= 0 {
                    self.switch_tab(i as _)
                }
            }
            Action::Map(id) => self.map_click(id),
            Action::Selection(401) => self.disk_detail(),
            Action::Selection(209) => self.job_detail(),
            _ => (),
        }
    }
    fn command(&mut self, id: i32, code: u32) {
        if id == 109 && code == EN_CHANGE && self.page == 0 {
            let filter = value(self.get(109));
            if self.tab().filter != filter {
                self.remember_selection();
                let t = self.tab_mut();
                t.filter = filter;
                t.reorder();
                self.show_browser_results();
            }
            return;
        }
        if id == 311 && code == CBN_SELCHANGE {
            if let Some(i) = combo_index(self.get(311)).checked_sub(1) {
                if let Some(p) = self.places.iter().filter(|p| p.parent().is_none()).nth(i) {
                    title(self.get(300), p);
                }
            }
            send(self.get(311), CB_SETCURSEL, 0, 0);
            return;
        }
        if [122, 203, 204].contains(&id) && code == CBN_SELCHANGE {
            if id == 122 {
                let i = combo_index(self.get(122));
                if i > 0 {
                    if let Some(p) = self.places.get(i - 1) {
                        self.navigate(p.clone(), None, vec![]);
                    }
                }
                send(self.get(122), CB_SETCURSEL, 0, 0);
            } else {
                self.queue_options(id == 203);
            }
            return;
        }
        if code != 0 {
            return;
        }
        if self.page == 0
            && ((111..=117).contains(&id) || id == 123)
            && (self.shell_busy
                || self
                    .tab()
                    .loading
                    .as_ref()
                    .is_some_and(|read| !read.background))
        {
            self.status("文件操作或目录更新尚在进行，请稍后重试。");
            return;
        }
        match id {
            11 => self.open_progress(),
            10 | 12 | 13 => self.page(id - 10),
            101 => self.new_tab(),
            102 if self.tabs.len() > 1 => {
                self.tabs.remove(self.active);
                self.active = self.active.min(self.tabs.len() - 1);
                self.name_action = None;
                self.sync_tabs();
                self.show_browser();
                self.layout();
            }
            103 | 104 => {
                let t = self.tab();
                let idx = if id == 103 {
                    t.cursor.checked_sub(1)
                } else {
                    Some(t.cursor + 1)
                };
                if let Some(i) = idx {
                    if let Some(p) = t.history.get(i) {
                        self.navigate(p.clone(), Some(i), vec![])
                    }
                }
            }
            105 => {
                if let Some(p) = self.tab().path.parent() {
                    self.navigate(p.to_owned(), None, vec![])
                }
            }
            107 => self.navigate(PathBuf::from(value(self.get(106))), None, vec![]),
            108 => self.refresh(),
            111 | 112 => self.names(id == 112),
            113 | 114 => self.copy(id == 113),
            115 => match shell::paste(self.win.h, self.completed_cut) {
                Ok(shell::Paste::Move(p, sequence)) => {
                    self.shell(p, Some((self.tab().path.clone(), sequence)))
                }
                Ok(shell::Paste::Copy(p)) => self.paste_files(p),
                Err(e) => self.status(e),
            },
            116 => self.shell(self.selected_paths(), None),
            117 => self.draft(self.selected_paths()),
            123 => select(self.get(110), usize::MAX, true),
            124 => {
                self.tab_mut().show_hidden = check(self.get(124));
                self.navigate(self.tab().path.clone(), Some(self.tab().cursor), vec![]);
            }
            118 => {
                let path = self.tab().path.clone();
                self.page(2);
                title(self.get(300), path);
                self.start_scan();
            }
            120 => self.submit_name(),
            121 => {
                self.name_action = None;
                self.layout();
            }
            202 | 301 => {
                if let Some(p) = shell::folder(self.win.h) {
                    title(self.get(if id == 202 { 201 } else { 300 }), p);
                }
            }
            207 => self.enqueue(),
            208 => self.cancel_job(),
            212 if !self.sources.is_empty() => {
                self.advanced_copy = true;
                self.page(1);
                unsafe { SetFocus(self.get(201)) };
                self.status("选择目标和复制选项，然后开始复制。");
            }
            303 => self.start_scan(),
            304 => {
                if let Some(stop) = &self.scan_stop {
                    stop.store(true, Ordering::Relaxed);
                    self.status("正在取消扫描…");
                }
            }
            305 => {
                if let Some(r) = &self.result {
                    self.node = r.nodes[self.node].parent;
                    self.top = false;
                    self.show_scan();
                }
            }
            306 => self.reveal(),
            307 if self.result.is_some() => {
                self.top = !self.top;
                self.show_scan();
            }
            400 => self.detect(),
            _ => (),
        }
    }
    fn key(&mut self, vk: u16, focus: windows_sys::Win32::Foundation::HWND) -> bool {
        let ctrl = unsafe { GetKeyState(VK_CONTROL as _) } < 0;
        let alt = unsafe { GetKeyState(VK_MENU as _) } < 0;
        if ctrl && (0x31..=0x34).contains(&vk) {
            self.command(10 + i32::from(vk - 0x31), 0);
            return true;
        }
        if self.page != 0 {
            if self.page == 2 && focus == self.get(300) && vk == VK_RETURN {
                self.start_scan();
                return true;
            }
            return false;
        }
        let edit = [106, 109, 119].iter().any(|id| focus == self.get(*id));
        let id = match vk {
            0x54 if ctrl => 101,
            0x57 if ctrl => 102,
            0x4c if ctrl => {
                unsafe {
                    SetFocus(self.get(106));
                }
                send(self.get(106), EM_SETSEL, 0, -1);
                return true;
            }
            VK_F5 => 108,
            VK_LEFT if alt => 103,
            VK_RIGHT if alt => 104,
            VK_UP if alt => 105,
            VK_RETURN if focus == self.get(119) => 120,
            VK_ESCAPE if self.name_action.is_some() => 121,
            VK_RETURN if focus == self.get(106) => 107,
            VK_F2 if !edit => 112,
            VK_DELETE if !edit => 116,
            0x58 if ctrl && !edit => 113,
            0x43 if ctrl && !edit => 114,
            0x56 if ctrl && !edit => 115,
            0x41 if ctrl && focus == self.get(110) => {
                select(self.get(110), usize::MAX, true);
                return true;
            }
            VK_RETURN if focus == self.get(110) => {
                if let Some(i) = selected(focus).first() {
                    self.open_row(*i as _);
                }
                return true;
            }
            _ => return false,
        };
        self.command(id, 0);
        true
    }
    fn close(&mut self) {
        if self.shell_busy {
            self.status("Windows 文件操作完成后可退出。");
            return;
        }
        if self.running.is_some() || self.scan_stop.is_some() {
            if !self.closing && yes(self.win.h, "正在传输或扫描。取消后台工作并退出 Atlas？")
            {
                self.closing = true;
                enabled(self.win.h, false);
                for j in &self.jobs {
                    j.cancel.store(true, Ordering::Relaxed);
                }
                if let Some(c) = &self.scan_stop {
                    c.store(true, Ordering::Relaxed);
                }
            }
            return;
        }
        unsafe {
            DestroyWindow(self.win.h);
        }
    }
}
