use super::*;
use transfer::{Engine, Existing};

impl App {
    pub(super) fn draft(&mut self, sources: Vec<PathBuf>) {
        if sources.is_empty() {
            self.status("请先选择要复制的项目。");
            return;
        }
        self.sources = sources;
        title(
            self.get(200),
            format!(
                "来源（{} 项）   {}",
                self.sources.len(),
                self.sources
                    .iter()
                    .take(4)
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join("    ·    ")
            ),
        );
        self.advanced_copy = true;
        self.page(1);
        self.status("选择目标和复制选项，然后开始复制。");
    }
    pub(super) fn open_progress(&mut self) {
        self.advanced_copy = false;
        self.page(1);
        if let Some(i) = self.running.or_else(|| self.jobs.len().checked_sub(1)) {
            select(self.get(209), usize::MAX, false);
            focus_row(self.get(209), i);
            self.job_detail();
            self.status("选中一次复制可查看详情。");
        } else {
            self.status("还没有复制记录。");
        }
        unsafe { SetFocus(self.get(209)) };
    }
    pub(super) fn paste_files(&mut self, sources: Vec<PathBuf>) {
        let destination = self.tab().path.clone();
        if sources.is_empty() || destination.as_os_str().is_empty() {
            self.status("需要已复制的文件和已打开的目标目录。");
            return;
        }
        let count = sources.len();
        self.add_job(
            sources,
            destination,
            transfer::TransferOptions::default(),
            false,
        );
        self.status(format!("已提交 {count} 项，可继续浏览或查看复制进度。"));
    }
    pub(super) fn queue_options(&self, reset: bool) {
        let engine = combo_index(self.get(203));
        let robo = engine == 1;
        #[cfg(feature = "sibling-copy-lab")]
        if reset && engine == 2 {
            crate::storage::prepare_copy_media();
        }
        if reset {
            combo_values(
                self.get(204),
                if robo {
                    &["跳过同名文件", "差异更新"]
                } else {
                    &["跳过同名文件", "覆盖同名文件"]
                },
            );
        }
        let can_resume = robo && combo_index(self.get(204)) == 1;
        enabled(self.get(205), !robo);
        enabled(self.get(206), can_resume);
        if !can_resume {
            send(self.get(206), BM_SETCHECK, 0, 0);
        }
        title(
            self.get(211),
            if robo {
                "Windows Robocopy 直接写入目标。取消可能保留部分文件；差异更新可启用 /Z 并用相同选项再次入队续传。"
            } else if engine == 2 {
                "可识别的本地同卷 NTFS SSD 新文件可使用同目录暂存。其他文件使用原生安全复制，任务详情显示实际路径与原因。"
            } else {
                "Atlas 在目标目录暂存每个文件，按需校验后提交。取消会清理在途文件，已完成的文件保留。"
            },
        );
    }
    pub(super) fn enqueue(&mut self) {
        let dest = PathBuf::from(value(self.get(201)));
        if self.sources.is_empty() || !dest.is_absolute() || !dest.is_dir() {
            self.status("请选择来源项目和已有目标目录的完整路径。");
            return;
        }
        let robo = combo_index(self.get(203)) == 1;
        let update = combo_index(self.get(204)) == 1;
        let options = transfer::TransferOptions {
            engine: if robo { Engine::Robocopy } else { Engine::Safe },
            existing: if !update {
                Existing::Skip
            } else if robo {
                Existing::Update
            } else {
                Existing::Overwrite
            },
            workers: if robo { 8 } else { 4 },
            verify: !robo && check(self.get(205)),
            restartable: robo && update && check(self.get(206)),
            ..Default::default()
        };
        let sibling_requested = combo_index(self.get(203)) == 2;
        self.add_job(self.sources.clone(), dest, options, sibling_requested);
        focus_row(self.get(209), self.jobs.len() - 1);
        self.job_detail();
        self.status("已提交复制。");
    }
    fn add_job(
        &mut self,
        sources: Vec<PathBuf>,
        destination: PathBuf,
        options: transfer::TransferOptions,
        sibling_requested: bool,
    ) {
        self.jobs.push(Job {
            sources,
            destination,
            options,
            sibling_requested,
            cancel: Arc::new(AtomicBool::new(false)),
            progress: Arc::new(Mutex::new(None)),
            status: "等待中".into(),
            detail: String::new(),
            done: false,
        });
        self.start_next();
        self.update_jobs();
        self.progress_caption();
    }
    fn start_next(&mut self) {
        if self.running.is_some() || self.closing {
            return;
        }
        let Some(i) = self.jobs.iter().position(|j| !j.done) else {
            return;
        };
        self.running = Some(i);
        let j = &mut self.jobs[i];
        j.status = "运行中".into();
        let (src, dest, opt, stop, progress, tx) = (
            j.sources.clone(),
            j.destination.clone(),
            j.options.clone(),
            j.cancel.clone(),
            j.progress.clone(),
            self.tx.clone(),
        );
        #[cfg(feature = "sibling-copy-lab")]
        let runner = if j.sibling_requested {
            transfer::run_with_sibling
        } else {
            transfer::run
        };
        #[cfg(not(feature = "sibling-copy-lab"))]
        let runner = transfer::run;
        std::thread::spawn(move || {
            let report = runner(&src, &dest, &opt, &stop, move |p| {
                *progress.lock().unwrap() = Some(p);
            });
            let _ = tx.send(Event::Transfer(i, report));
        });
    }
    pub(super) fn cancel_job(&mut self) {
        let Some(&i) = selected(self.get(209)).first() else {
            self.status("请在队列中选中一个任务。");
            return;
        };
        if let Some(j) = self.jobs.get_mut(i) {
            if !j.done {
                j.cancel.store(true, Ordering::Relaxed);
                if self.running == Some(i) {
                    j.status = "正在取消".into()
                } else {
                    j.status = "已取消".into();
                    j.done = true
                }
            }
        }
        self.update_jobs();
        self.progress_caption();
    }
    fn progress_caption(&self) {
        let pending = self.jobs.iter().filter(|job| !job.done).count();
        let caption = if pending > 0 {
            format!("复制进度 ({pending})")
        } else if let Some(last) = self.jobs.last() {
            let outcome = if last.status == "完成（含跳过）" {
                "含跳过"
            } else {
                &last.status
            };
            format!("复制进度 · {outcome}")
        } else {
            "复制进度".into()
        };
        title(self.get(11), caption);
    }
    pub(super) fn update_jobs(&self) {
        let data = self
            .jobs
            .iter()
            .map(|j| {
                [
                    OsString::from(&j.status),
                    j.sources
                        .first()
                        .map(|p| {
                            if j.sources.len() == 1 {
                                p.as_os_str().to_owned()
                            } else {
                                OsString::from(format!("{} 等 {} 项", p.display(), j.sources.len()))
                            }
                        })
                        .unwrap_or_default(),
                    j.destination.as_os_str().to_owned(),
                    j.detail.lines().next().unwrap_or("").into(),
                ]
            })
            .collect::<Vec<_>>();
        rows(self.get(209), data.len(), move |r, c| {
            data.get(r)
                .and_then(|v| v.get(c as usize))
                .cloned()
                .unwrap_or_default()
        });
        self.job_detail();
    }
    pub(super) fn job_detail(&self) {
        let job = selected(self.get(209))
            .first()
            .and_then(|i| self.jobs.get(*i));
        enabled(
            self.get(208),
            job.is_some_and(|j| !j.done && !j.cancel.load(Ordering::Relaxed)),
        );
        let text = job
            .map(|j| {
                format!(
                    "{}    ·    {}\r\n{}\r\n{}\r\n{}",
                    j.status,
                    if j.sibling_requested {
                        "同目录安全复制（实验）"
                    } else if j.options.engine == Engine::Robocopy {
                        "Windows Robocopy"
                    } else {
                        "Atlas 安全复制"
                    },
                    j.detail.replace('\n', "\r\n"),
                    j.sources
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join("\r\n"),
                    j.destination.display()
                )
            })
            .unwrap_or_default();
        if value(self.get(210)) != OsStr::new(&text) {
            title(self.get(210), text);
        }
    }
    pub(super) fn scan_controls(&self) {
        enabled(self.get(303), self.scan_stop.is_none());
        enabled(self.get(304), self.scan_stop.is_some());
        enabled(
            self.get(305),
            self.result.is_some() && (self.node != 0 || self.top),
        );
        enabled(self.get(306), self.result.is_some());
        enabled(self.get(307), self.result.is_some());
    }
    pub(super) fn start_scan(&mut self) {
        if self.scan_stop.is_some() {
            self.status("已有扫描正在运行。");
            return;
        }
        let path = PathBuf::from(value(self.get(300)));
        self.result = None;
        self.scan_ids = Arc::default();
        self.scan_source.clear();
        self.node = 0;
        self.top = false;
        select(self.get(308), usize::MAX, false);
        rows(self.get(308), 0, |_, _| OsString::new());
        map::set(self.get(309), vec![]);
        title(self.get(307), "最大文件 · 前 100");
        self.scan_controls();
        self.layout();
        if !path.is_absolute() {
            title(self.get(310), "请输入要扫描的完整目录路径。");
            self.status("请输入要扫描的完整目录路径。");
            return;
        }
        let mode = combo_index(self.get(302));
        let stop = Arc::new(AtomicBool::new(false));
        self.scan_stop = Some(stop.clone());
        self.scan_controls();
        title(self.get(310), format!("正在扫描   {}", path.display()));
        self.status("正在扫描，可切换到其他页面。");
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let directory = |source: String| scan::scan(&path, &stop).map(|r| (r, source));
            let data = if mode == 1 {
                directory("普通目录扫描".into())
            } else if mft::eligible(&path) {
                match mft::scan(&path, &stop) {
                    Ok(r) => Ok((r, "NTFS MFT".into())),
                    Err(err) if mode == 0 && !stop.load(Ordering::Relaxed) => {
                        directory(format!("普通目录扫描（MFT 回退：{err}）"))
                    }
                    Err(err) => Err(err),
                }
            } else if mode == 0 {
                directory("普通目录扫描".into())
            } else {
                Err("MFT 扫描需要本地 NTFS 驱动器的卷根。".into())
            };
            let _ = tx.send(Event::Scan(
                data.map_err(|e| format!("{}    ·    {e}", path.display())),
            ));
        });
    }
    pub(super) fn show_scan(&mut self) {
        let Some(r) = self.result.clone() else { return };
        let ids = Arc::new(if self.top {
            r.largest.clone()
        } else {
            r.children(self.node)
        });
        self.scan_ids = ids.clone();
        let current = r.full_path(self.node);
        let text = format!(
            "{}    ·    {}    ·    {} 个文件    ·    {} 个目录    ·    错误 {}    ·    跳过 {}\r\n{}{}",
            self.scan_source,
            size(r.bytes),
            r.files,
            r.directories,
            r.errors,
            r.skipped,
            current.display(),
            r.first_error
                .as_ref()
                .map(|e| format!("    ·    {e}"))
                .unwrap_or_default()
        );
        title(self.get(310), text);
        title(
            self.get(307),
            if self.top {
                "返回当前目录"
            } else {
                "最大文件 · 前 100"
            },
        );
        let h = self.get(308);
        select(h, usize::MAX, false);
        let model = r.clone();
        let shown = ids.clone();
        rows(h, ids.len(), move |i, col| {
            let Some(&id) = shown.get(i) else {
                return OsString::new();
            };
            let n = &model.nodes[id];
            match col {
                0 => n.name.clone(),
                1 => size(n.bytes).into(),
                2 => if n.read_error {
                    "读取错误"
                } else if n.skipped {
                    "已跳过"
                } else if n.is_dir {
                    "文件夹"
                } else {
                    "文件"
                }
                .into(),
                3 => model.full_path(id).into_os_string(),
                _ => OsString::new(),
            }
        });
        let mut tiles = vec![];
        if !self.top {
            let mut weighted = ids
                .iter()
                .copied()
                .filter(|i| r.nodes[*i].bytes > 0)
                .collect::<Vec<_>>();
            weighted.sort_unstable_by_key(|i| std::cmp::Reverse(r.nodes[*i].bytes));
            for &id in weighted.iter().take(127) {
                tiles.push(map::Tile {
                    id: Some(id),
                    label: r.nodes[id].name.clone(),
                    size: r.nodes[id].bytes,
                });
            }
            if weighted.len() > 127 {
                tiles.push(map::Tile {
                    id: None,
                    label: format!("其他 {} 项", weighted.len() - 127).into(),
                    size: weighted[127..].iter().map(|i| r.nodes[*i].bytes).sum(),
                });
            }
        }
        map::set(self.get(309), tiles);
        self.scan_controls();
        if self.page == 2 {
            self.layout();
        }
    }
    pub(super) fn map_click(&mut self, id: usize) {
        let Some(r) = &self.result else { return };
        if r.nodes[id].is_dir {
            self.node = id;
            self.top = false;
            self.show_scan();
        } else if let Some(i) = self.scan_ids.iter().position(|x| *x == id) {
            select(self.get(308), usize::MAX, false);
            focus_row(self.get(308), i);
            self.status(r.full_path(id));
        }
    }
    pub(super) fn reveal(&mut self) {
        let Some(r) = &self.result else { return };
        let id = selected(self.get(308))
            .first()
            .and_then(|i| self.scan_ids.get(*i))
            .copied()
            .unwrap_or(self.node);
        let path = r.full_path(id);
        self.page(0);
        let (p, sel) = match (path.parent(), path.file_name()) {
            (Some(p), Some(name)) => (p.to_owned(), vec![name.to_owned()]),
            _ => (path, vec![]),
        };
        self.tab_mut().filter = OsString::new();
        self.navigate(p, None, sel);
    }
    pub(super) fn detect(&mut self) {
        if self.disk_busy {
            return;
        }
        self.disk_busy = true;
        enabled(self.get(400), false);
        title(self.get(403), "正在识别卷与物理设备…");
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Event::Storage(storage::volumes()));
        });
    }
    pub(super) fn disk_detail(&self) {
        let d = selected(self.get(401))
            .first()
            .and_then(|i| self.volumes.get(*i))
            .map(|v| {
                format!(
                    "{}    {}    {}\r\n{}",
                    v.letter,
                    v.model,
                    v.medium,
                    v.details.replace('\n', "\r\n")
                )
            })
            .unwrap_or_default();
        title(self.get(402), d);
    }
    fn affects_folder(&self, change: Option<usize>, folder: &Path) -> bool {
        let Some(job) = change.map(|i| &self.jobs[i]) else {
            return true; // The Shell can change several locations during a move or recycle.
        };
        let mut parts = folder.components();
        for parent in job.destination.components() {
            if !parts
                .next()
                .is_some_and(|p| equal_name(p.as_os_str(), parent.as_os_str()))
            {
                return false;
            }
        }
        match parts.next() {
            None => true,
            Some(child) => job.sources.iter().any(|p| {
                p.file_name()
                    .is_some_and(|name| equal_name(name, child.as_os_str()))
            }),
        }
    }
    fn reload_tab(&mut self, i: usize) {
        if self.page == 0 && i == self.active {
            self.remember_selection();
        }
        let t = &self.tabs[i];
        self.load_directory(i, t.path.clone(), Some(t.cursor), t.selection.clone(), true);
    }
    fn refresh_tabs(&mut self, change: Option<usize>) {
        for i in 0..self.tabs.len() {
            if self.tabs[i].loading.is_some() {
                self.tabs[i].refresh_pending.push(change);
            } else if !self.tabs[i].path.as_os_str().is_empty()
                && self.affects_folder(change, &self.tabs[i].path)
            {
                self.reload_tab(i);
            }
        }
    }
    pub(super) fn poll(&mut self) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Browse {
                    tab,
                    generation,
                    path,
                    cursor,
                    selection,
                    file_input,
                    order,
                    data,
                } => {
                    let Some(i) = self
                        .tabs
                        .iter()
                        .position(|t| t.id == tab && t.generation == generation)
                    else {
                        continue;
                    };
                    let background = self.tabs[i]
                        .loading
                        .take()
                        .is_some_and(|read| read.background);
                    let visible = i == self.active && self.page == 0;
                    let focused = if background && visible {
                        self.remember_selection();
                        let row = send(
                            self.get(110),
                            LVM_GETNEXTITEM,
                            usize::MAX,
                            LVNI_FOCUSED as _,
                        );
                        usize::try_from(row)
                            .ok()
                            .and_then(|row| self.tab().selected_path(row))
                    } else {
                        None
                    };
                    let t = &mut self.tabs[i];
                    let refresh_pending = std::mem::take(&mut t.refresh_pending);
                    match data {
                        Ok((listing, sorted)) => {
                            if file_input {
                                t.filter.clear();
                            }
                            if let Some(pos) = cursor {
                                if pos < t.history.len() {
                                    t.cursor = pos;
                                }
                            } else if t.history.get(t.cursor) != Some(&path) {
                                t.history.truncate(t.cursor + 1);
                                t.history.push(path.clone());
                                t.cursor = t.history.len() - 1;
                            }
                            t.path = path;
                            if !background {
                                t.selection = selection;
                            }
                            t.skipped = listing.skipped;
                            t.entries = Arc::new(listing.entries);
                            if order.0 == t.filter && order.1 == t.column && order.2 == t.reverse {
                                t.visible = Arc::new(sorted);
                            } else {
                                t.reorder();
                            }
                            t.message.clear();
                        }
                        Err(e) => t.message = format!("无法打开 {}    ·    {e}", path.display()),
                    }
                    if background {
                        if visible {
                            self.show_file_rows(true, focused.as_deref().and_then(Path::file_name));
                            if !self.tab().message.is_empty() {
                                self.status(&self.tab().message);
                            }
                        }
                    } else {
                        self.sync_tabs();
                        if visible {
                            self.show_browser();
                        }
                    }
                    let folder = &self.tabs[i].path;
                    if !folder.as_os_str().is_empty()
                        && refresh_pending
                            .into_iter()
                            .any(|change| self.affects_folder(change, folder))
                    {
                        self.reload_tab(i);
                    }
                }
                Event::Scan(data) => {
                    self.scan_stop = None;
                    match data {
                        Ok((r, s)) => {
                            self.result = Some(Arc::new(r));
                            self.node = 0;
                            self.top = false;
                            self.scan_source = s;
                            self.show_scan();
                            self.status("扫描完成。");
                        }
                        Err(e) => {
                            title(self.get(310), &e);
                            self.status(e);
                        }
                    }
                    self.scan_controls();
                }
                Event::Transfer(i, r) => {
                    let j = &mut self.jobs[i];
                    j.done = true;
                    j.status = if r.canceled {
                        "已取消"
                    } else if r.errors > 0 {
                        "部分失败"
                    } else if r.skipped > 0 || r.no_copy_batches > 0 {
                        "完成（含跳过）"
                    } else {
                        "完成"
                    }
                    .into();
                    let summary = match j.options.engine {
                        Engine::Safe => format!(
                            "{} 个文件    ·    {}    ·    跳过 {}    ·    错误 {}",
                            r.files,
                            size(r.bytes),
                            r.skipped,
                            r.errors
                        ),
                        Engine::Robocopy => format!(
                            "Robocopy 批次 {}/{}    ·    无复制 {} 批    ·    错误 {}",
                            r.completed_batches, r.total_batches, r.no_copy_batches, r.errors
                        ),
                    };
                    let notice = format!("复制{}    ·    {summary}", j.status);
                    let mut details = vec![summary];
                    if j.options.engine == Engine::Safe {
                        details.push(format!(
                            "已提交文件    ·    同目录 {}    ·    原生 {}",
                            r.sibling_files, r.native_files
                        ));
                        for (reason, count) in &r.routing_reasons {
                            details.push(format!("{reason}    ·    {count} 个文件"));
                        }
                    }
                    details.extend(r.notes);
                    j.detail = details.join("\n");
                    self.running = None;
                    self.start_next();
                    self.update_jobs();
                    self.progress_caption();
                    if r.changed {
                        self.refresh_tabs(Some(i));
                    }
                    self.status(notice);
                }
                Event::Shell(res) => {
                    self.shell_busy = false;
                    if let Ok(Some(sequence)) = &res {
                        self.completed_cut = Some(*sequence);
                    }
                    self.refresh_tabs(None);
                    self.status(match res {
                        Ok(_) => "文件操作完成。".into(),
                        Err(e) => e,
                    });
                }
                Event::Storage(res) => {
                    self.disk_busy = false;
                    enabled(self.get(400), true);
                    match res {
                        Ok(v) => {
                            self.init_places();
                            self.volumes = v;
                            let data = self
                                .volumes
                                .iter()
                                .map(|v| {
                                    [
                                        v.letter.clone(),
                                        v.label.clone(),
                                        v.file_system.clone(),
                                        v.medium.clone(),
                                        v.bus.clone(),
                                        v.model.clone(),
                                        size(v.size),
                                        size(v.free),
                                    ]
                                })
                                .collect::<Vec<_>>();
                            rows(self.get(401), data.len(), move |i, c| {
                                data.get(i)
                                    .and_then(|r| r.get(c as usize))
                                    .map(OsString::from)
                                    .unwrap_or_default()
                            });
                            if !self.volumes.is_empty() {
                                focus_row(self.get(401), 0);
                            }
                            self.disk_detail();
                            title(self.get(403), format!("{} 个卷", self.volumes.len()));
                        }
                        Err(err) => {
                            title(self.get(403), &err);
                            self.status(err);
                        }
                    }
                }
            }
        }
        if let Some(sequence) = self.completed_cut
            && shell::clear_completed_cut(self.win.h, sequence)
        {
            self.completed_cut = None;
        }
        if let Some(i) = self.running {
            let j = &mut self.jobs[i];
            let progress = j.progress.lock().unwrap().take();
            if let Some(p) = progress {
                let amount = match j.options.engine {
                    Engine::Robocopy => format!("{}/{} 批", p.completed_batches, p.total_batches),
                    Engine::Safe => {
                        let percent = if p.total_bytes > 0 {
                            format!(
                                "{}%    ·    ",
                                (p.accounted_bytes as f64 / p.total_bytes as f64 * 100.).min(100.)
                                    as u32
                            )
                        } else {
                            String::new()
                        };
                        format!(
                            "{percent}{}    ·    {} 个文件    ·    跳过 {}",
                            size(p.bytes),
                            p.files,
                            p.skipped
                        )
                    }
                };
                j.detail = format!(
                    "{}    {amount}    ·    错误 {}\n{}",
                    p.phase,
                    p.errors,
                    p.path.display()
                );
                if self.page == 1 {
                    self.update_jobs();
                }
            }
        }
        if self.closing && self.running.is_none() && self.scan_stop.is_none() {
            self.close();
        }
    }
}
