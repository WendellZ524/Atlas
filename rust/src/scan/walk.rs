use super::{Node, ScanResult, cancelled, from_nodes, native, path_to};
use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, atomic::AtomicBool};

struct Guard {
    directory: File,
    ancestor: Option<Arc<Guard>>,
}

// On a long single-child chain the final reader can own every ancestor.
impl Drop for Guard {
    fn drop(&mut self) {
        let mut ancestor = self.ancestor.take();
        while let Some(guard) = ancestor {
            match Arc::try_unwrap(guard) {
                Ok(mut guard) => ancestor = guard.ancestor.take(),
                Err(_) => break,
            }
        }
    }
}

struct Child {
    id: usize,
    name: Box<[u16]>,
}

struct Batch {
    parent: Arc<Guard>,
    children: Vec<Child>,
}

#[derive(Default)]
struct Output {
    nodes: Vec<Node>,
    batches: Vec<Batch>,
    errors: Vec<(usize, u32)>,
}

impl Output {
    fn read(
        &mut self,
        id: usize,
        directory: File,
        ancestor: Option<Arc<Guard>>,
        buffer: &mut native::Buffer,
        cancel: &AtomicBool,
        workers: usize,
    ) {
        let mut children = Vec::new();
        let status = native::enumerate(&directory, buffer, cancel, |name, flags, length| {
            let is_dir = flags & native::DIRECTORY != 0;
            let skipped = flags & native::REPARSE != 0;
            if is_dir && !skipped {
                children.push(Child {
                    id: self.nodes.len(),
                    name: name.into(),
                });
            }
            self.nodes.push(Node {
                parent: id,
                name: OsString::from_wide(name),
                is_dir,
                bytes: if skipped || is_dir { 0 } else { length },
                skipped,
                read_error: false,
            });
        });
        if let Err(code) = status {
            self.errors.push((id, code));
        }
        if children.is_empty() {
            return;
        }
        let guard = Arc::new(Guard {
            directory,
            ancestor,
        });
        // Wide, sparse sibling sets share their parent handle and one queue acquisition.
        let chunk = children.len().div_ceil(workers).clamp(1, 192);
        let mut children = children.into_iter();
        while children.len() != 0 {
            let batch = children.by_ref().take(chunk).collect();
            self.batches.push(Batch {
                parent: guard.clone(),
                children: batch,
            });
        }
    }
}

struct State {
    nodes: Vec<Node>,
    first_error: Option<String>,
    jobs: Vec<Batch>,
    active: usize,
}

impl State {
    fn commit(&mut self, output: &mut Output, root: &Path) {
        let base = self.nodes.len();
        self.nodes.append(&mut output.nodes);
        for (id, code) in output.errors.drain(..) {
            self.nodes[id].read_error = true;
            if self.first_error.is_none() {
                let path = path_to(root, &self.nodes, id);
                let error = io::Error::from_raw_os_error(code as i32);
                self.first_error = Some(format!("{} · {error}", path.display()));
            }
        }
        for mut batch in output.batches.drain(..).rev() {
            for child in &mut batch.children {
                child.id += base;
            }
            self.jobs.push(batch);
        }
    }
}

struct Work<'a> {
    queue: Mutex<State>,
    changed: Condvar,
    root: &'a Path,
    cancel: &'a AtomicBool,
    local_ntfs: bool,
    workers: usize,
}

impl Work<'_> {
    fn run(&self) {
        let mut buffer: Box<native::Buffer> = Box::new([0; 8192]);
        let mut output = Output::default();
        loop {
            let batch = {
                let mut state = self.queue.lock().unwrap();
                loop {
                    if self.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        return;
                    }
                    if let Some(batch) = state.jobs.pop() {
                        state.active += 1;
                        break batch;
                    }
                    if state.active == 0 {
                        return;
                    }
                    state = self.changed.wait(state).unwrap();
                }
            };
            for child in batch.children {
                if self.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                match native::open_child(&batch.parent.directory, &child.name, self.local_ntfs) {
                    Ok(dir) => output.read(
                        child.id,
                        dir,
                        Some(batch.parent.clone()),
                        &mut buffer,
                        self.cancel,
                        self.workers,
                    ),
                    Err(code) => output.errors.push((child.id, code)),
                }
            }
            let mut state = self.queue.lock().unwrap();
            let published = !output.batches.is_empty();
            state.commit(&mut output, self.root);
            state.active -= 1;
            if published || state.active == 0 {
                self.changed.notify_all();
            }
        }
    }
}

pub(super) fn scan(path: &Path, cancel: &AtomicBool) -> Result<ScanResult, String> {
    cancelled(cancel)?;
    let root: PathBuf = std::path::absolute(path).map_err(|e| e.to_string())?;
    let mut state = State {
        nodes: vec![Node {
            name: root.as_os_str().to_owned(),
            parent: 0,
            is_dir: true,
            bytes: 0,
            skipped: false,
            read_error: false,
        }],
        first_error: None,
        jobs: vec![],
        active: 0,
    };
    let directory = match native::open_root(&root) {
        Ok(dir) => dir,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(e.to_string()),
        Err(e) => {
            state.nodes[0].read_error = true;
            return from_nodes(
                root.clone(),
                state.nodes,
                Some(format!("{} · {e}", root.display())),
                cancel,
            );
        }
    };
    if let Err(code) = native::check_directory(&directory) {
        match code {
            native::REPARSE_ENCOUNTERED => state.nodes[0].skipped = true,
            267 => return Err("请选择文件夹或驱动器".into()),
            _ => {
                state.nodes[0].read_error = true;
                state.first_error = Some(format!(
                    "{} · {}",
                    root.display(),
                    io::Error::from_raw_os_error(code as i32)
                ));
            }
        }
        return from_nodes(root, state.nodes, state.first_error, cancel);
    }
    let local_ntfs = native::local_ntfs(&directory);
    let workers = native::worker_count(&root);
    let mut output = Output::default();
    output.read(0, directory, None, &mut [0; 8192], cancel, workers);
    state.commit(&mut output, &root);
    drop(output);
    cancelled(cancel)?;
    if !state.jobs.is_empty() {
        let work = Work {
            queue: Mutex::new(state),
            changed: Condvar::new(),
            root: &root,
            cancel,
            local_ntfs,
            workers,
        };
        std::thread::scope(|scope| {
            for _ in 1..workers {
                scope.spawn(|| work.run());
            }
            work.run();
        });
        state = work.queue.into_inner().unwrap();
    }
    from_nodes(root, state.nodes, state.first_error, cancel)
}
