//! A scan belongs to a single analysis page, independently of the file list and shell.
pub(super) mod map;

use super::{Action, Browser, scrollbar};
use atlas_rust::{
    mft,
    scan::{self, ScanResult},
};
use gpui::{prelude::*, *};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub(super) struct Space {
    pub root: PathBuf,
    pub data: Option<Arc<ScanResult>>,
    pub elapsed: Option<Duration>,
    pub method: &'static str,
    pub error: Option<String>,
    pub fallback: Option<String>,
    pub level: usize,
    pub children: Vec<usize>,
    pub top: bool,
    pub selected: Option<usize>,
    pub scroll: UniformListScrollHandle,
    pub bar: scrollbar::Bar,
    pub started: Instant,
    cancel: Arc<AtomicBool>,
    // Dropping the handles revokes delivery, even for a new scan of the same path.
    job: Option<Task<()>>,
    tick: Option<Task<()>>,
    sort: Option<Task<()>>,
}

impl Drop for Space {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Space {
    fn new(root: PathBuf) -> Self {
        let scroll = UniformListScrollHandle::new();
        Self {
            root,
            data: None,
            elapsed: None,
            method: "准备扫描",
            error: None,
            fallback: None,
            level: 0,
            children: Vec::new(),
            top: false,
            selected: None,
            bar: scrollbar::Bar::new(scroll.clone()),
            scroll,
            started: Instant::now(),
            cancel: Arc::default(),
            job: None,
            tick: None,
            sort: None,
        }
    }

    pub fn rows(&self) -> &[usize] {
        match &self.data {
            Some(data) if self.top => &data.largest,
            _ => &self.children,
        }
    }

    pub fn set_top(&mut self, top: bool) {
        self.top = top;
        self.selected = None;
        self.scroll = UniformListScrollHandle::new();
        self.bar = scrollbar::Bar::new(self.scroll.clone());
    }

    pub fn sorting(&self) -> bool {
        self.sort.as_ref().is_some_and(|job| !job.is_ready())
    }

    pub fn report(&self) -> String {
        match &self.data {
            Some(data) => format!(
                "Atlas GPUI | analysis=ready | bytes={} | files={} | dirs={} | root={} | rows={} | largest={} | selected={} | method={}",
                data.bytes,
                data.files,
                data.directories,
                self.level == 0,
                self.rows().len(),
                self.top,
                self.selected.is_some(),
                self.method
            ),
            None => format!(
                "Atlas GPUI | analysis={}",
                self.error.as_deref().unwrap_or("scanning")
            ),
        }
    }
}

fn should_retry<T>(result: &Result<T, String>, cancel: &AtomicBool) -> bool {
    result.is_err() && !cancel.load(Ordering::Relaxed)
}

impl Browser {
    pub(super) fn close_space(&mut self, cx: &mut Context<Self>) {
        if let Some(mut page) = self.space.take() {
            // Releasing a whole volume can free millions of names.
            let snapshot = page.data.take();
            drop(page);
            cx.background_spawn(async move { drop(snapshot) }).detach();
            cx.notify();
        }
    }

    pub(super) fn analyze(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .space
            .as_ref()
            .is_some_and(|s| s.root == root && s.elapsed.is_none())
        {
            return;
        }
        self.editor = None;
        self.close_space(cx);
        window.focus(&self.focus, cx);
        let mut page = Space::new(root.clone());
        let cancel = page.cancel.clone();
        let executor = cx.background_executor().clone();
        page.tick = Some(cx.spawn(async move |this, cx| {
            loop {
                executor.timer(Duration::from_millis(500)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        }));
        // UI automation may verify drive routing, but must never request elevation
        // or enumerate a user's entire volume.
        let probe_drive = self.probe && root.parent().is_none();
        page.job = Some(cx.spawn(async move |this, cx| {
            // Even checking the file system type can block on a slow device.
            let path = root.clone();
            let mut use_mft = cx
                .background_spawn(async move { mft::eligible(&path) })
                .await;
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let method = if use_mft {
                    "NTFS · MFT"
                } else {
                    "目录扫描"
                };
                if this
                    .update(cx, |this, cx| {
                        if let Some(page) = &mut this.space {
                            page.method = method;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
                if probe_drive {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(page) = &mut this.space {
                            page.tick = None;
                            page.elapsed = Some(page.started.elapsed());
                            page.error = Some(format!(
                                "probe stopped before {method} at {}",
                                root.display()
                            ));
                            cx.notify();
                        }
                    });
                    return;
                }
                let path = root.clone();
                let stop = cancel.clone();
                let result = cx
                    .background_spawn(async move {
                        let data = if use_mft {
                            mft::scan(&path, &stop)
                        } else {
                            scan::scan(&path, &stop)
                        }?;
                        let children = data.children(0);
                        Ok((Arc::new(data), children))
                    })
                    .await;
                if use_mft && should_retry(&result, &cancel) {
                    let _ = this.update(cx, |this, _| {
                        if let Some(page) = &mut this.space {
                            page.fallback = result.err();
                        }
                    });
                    use_mft = false;
                    continue;
                }
                let _ = this.update(cx, |this, cx| {
                    let Some(page) = &mut this.space else { return };
                    page.tick = None;
                    page.elapsed = Some(page.started.elapsed());
                    match result {
                        Ok((data, children)) => {
                            page.data = Some(data);
                            page.children = children;
                        }
                        Err(reason) => page.error = Some(reason),
                    }
                    cx.notify();
                });
                break;
            }
        }));
        self.space = Some(page);
        cx.notify();
    }

    pub(super) fn rescan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(root) = self.space.as_ref().map(|page| page.root.clone()) {
            self.refresh_drives(cx);
            self.analyze(root, window, cx);
        }
    }

    pub(super) fn drill(&mut self, id: usize, cx: &mut Context<Self>) {
        let Some(page) = &mut self.space else { return };
        let Some(data) = page.data.clone() else {
            return;
        };
        if !data.nodes[id].is_dir || page.sorting() {
            return;
        }
        let work = cx.background_spawn(async move { data.children(id) });
        page.sort = Some(cx.spawn(async move |this, cx| {
            let children = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(page) = &mut this.space {
                    page.level = id;
                    page.children = children;
                    page.set_top(false);
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(super) fn parent_level(&mut self, cx: &mut Context<Self>) {
        if let Some(page) = &self.space
            && let Some(data) = &page.data
            && page.level != 0
        {
            self.drill(data.nodes[page.level].parent, cx);
        }
    }

    pub(super) fn reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = &self.space
            && let Some(data) = &page.data
            && let Some(id) = page.selected
        {
            let path = data.full_path(id);
            self.close_space(cx);
            self.act(Action::Reveal(path), window, cx);
        }
    }

    pub(super) fn space_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = &mut self.space else { return };
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => self.close_space(cx),
            "f5" if !event.is_held => self.rescan(window, cx),
            "up" if event.keystroke.modifiers.alt => self.parent_level(cx),
            "backspace" => self.parent_level(cx),
            "up" | "down" if !page.rows().is_empty() => {
                let i = page
                    .selected
                    .and_then(|id| page.rows().iter().position(|&r| r == id))
                    .map(|i| {
                        if key == "up" {
                            i.saturating_sub(1)
                        } else {
                            (i + 1).min(page.rows().len() - 1)
                        }
                    })
                    .unwrap_or(0);
                page.selected = Some(page.rows()[i]);
                page.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
                cx.notify();
            }
            "enter"
                if let Some(data) = &page.data
                    && let Some(id) = page.selected =>
            {
                if data.nodes[id].is_dir {
                    self.drill(id, cx)
                } else {
                    self.reveal(window, cx)
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

#[cfg(test)]
mod tests {
    use super::{PathBuf, Space, should_retry};

    #[test]
    fn failed_mft_falls_back_unless_the_scan_was_stopped() {
        let page = Space::new(PathBuf::from(r"C:\"));
        let stop = page.cancel.clone();
        let failure = Err::<(), _>("管理员授权未完成".to_owned());
        assert!(!should_retry(&Ok(()), &stop));
        assert!(should_retry(&failure, &stop));
        drop(page);
        assert!(!should_retry(&failure, &stop));
    }
}
