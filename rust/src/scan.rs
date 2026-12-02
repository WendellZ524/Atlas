use std::cmp::Ordering;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

#[cfg(windows)]
#[path = "scan/native.rs"]
mod native;
#[cfg(all(windows, feature = "sibling-copy-lab"))]
pub(crate) use native::local_ntfs;
#[cfg(windows)]
#[path = "scan/walk.rs"]
mod walk;

/// Index zero is the selected directory. Other nodes follow their parent in the arena.
#[derive(Debug)]
pub struct Node {
    pub name: OsString,
    pub parent: usize,
    pub is_dir: bool,
    pub bytes: u64,
    pub skipped: bool,
    pub read_error: bool,
}

#[derive(Debug)]
pub struct ScanResult {
    pub root: PathBuf,
    pub nodes: Vec<Node>,
    pub largest: Vec<usize>,
    pub files: u64,
    pub directories: u64,
    pub bytes: u64,
    pub errors: u64,
    pub skipped: u64,
    pub first_error: Option<String>,
    // One edge per entry. Empty directories cost a single offset, no heap allocation.
    offsets: Vec<u32>,
    edges: Vec<u32>,
}

impl ScanResult {
    pub fn full_path(&self, id: usize) -> PathBuf {
        path_to(&self.root, &self.nodes, id)
    }

    pub fn children(&self, id: usize) -> Vec<usize> {
        let range = self.offsets[id] as usize..self.offsets[id + 1] as usize;
        let mut result: Vec<_> = self.edges[range].iter().map(|&i| i as usize).collect();
        result.sort_unstable_by(|&a, &b| by_size(&self.nodes[a], &self.nodes[b]));
        result
    }
}

fn path_to(root: &Path, nodes: &[Node], mut id: usize) -> PathBuf {
    let mut parts = Vec::new();
    while id != 0 {
        parts.push(&nodes[id].name);
        id = nodes[id].parent;
    }
    let mut path = root.to_owned();
    for part in parts.into_iter().rev() {
        path.push(part);
    }
    path
}

fn cancelled(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(AtomicOrdering::Relaxed) {
        Err("扫描已取消".into())
    } else {
        Ok(())
    }
}

#[cfg(windows)]
fn ordinal(a: &OsStr, b: &OsStr, ignore_case: bool) -> Ordering {
    use std::os::windows::ffi::OsStrExt;
    let (ab, bb) = (a.as_encoded_bytes(), b.as_encoded_bytes());
    if ab.is_ascii() && bb.is_ascii() {
        return if ignore_case {
            ab.iter()
                .map(u8::to_ascii_uppercase)
                .cmp(bb.iter().map(u8::to_ascii_uppercase))
        } else {
            ab.cmp(bb)
        };
    }
    if ignore_case {
        let (aw, bw): (Vec<_>, Vec<_>) = (a.encode_wide().collect(), b.encode_wide().collect());
        native::compare_folded(&aw, &bw)
    } else {
        a.encode_wide().cmp(b.encode_wide())
    }
}

#[cfg(not(windows))]
fn ordinal(a: &OsStr, b: &OsStr, ignore_case: bool) -> Ordering {
    if ignore_case {
        a.to_ascii_uppercase().cmp(&b.to_ascii_uppercase())
    } else {
        a.cmp(b)
    }
}

fn by_size(a: &Node, b: &Node) -> Ordering {
    b.bytes
        .cmp(&a.bytes)
        .then_with(|| ordinal(&a.name, &b.name, true))
        .then_with(|| ordinal(&a.name, &b.name, false))
}

fn by_rank(nodes: &[Node], a: usize, b: usize) -> Ordering {
    let mut order = by_size(&nodes[a], &nodes[b]);
    let (mut a, mut b) = (nodes[a].parent, nodes[b].parent);
    while order == Ordering::Equal && a != b {
        order = ordinal(&nodes[a].name, &nodes[b].name, false);
        if a == 0 || b == 0 {
            return order.then_with(|| (a != 0).cmp(&(b != 0)));
        }
        (a, b) = (nodes[a].parent, nodes[b].parent);
    }
    order
}

/// Build the same checked tree and ranking for directory enumeration and MFT input.
/// Each directory's raw bytes are ignored. Its total is derived from its descendants.
pub fn from_nodes(
    root: PathBuf,
    mut nodes: Vec<Node>,
    first_error: Option<String>,
    cancel: &AtomicBool,
) -> Result<ScanResult, String> {
    cancelled(cancel)?;
    if nodes.is_empty() || !nodes[0].is_dir || nodes[0].parent != 0 {
        return Err("无效的扫描根目录".into());
    }
    if nodes.len() > u32::MAX as usize {
        return Err("扫描条目数超出索引范围".into());
    }
    let mut offsets = vec![0u32; nodes.len() + 1];
    let (mut files, mut directories, mut errors, mut skipped) = (0, 0, 0, 0);
    let mut largest = Vec::with_capacity(101);
    for i in 0..nodes.len() {
        if i % 1024 == 0 {
            cancelled(cancel)?;
        }
        if i != 0 {
            let parent = nodes[i].parent;
            if parent >= i || !nodes[parent].is_dir || nodes[parent].skipped {
                return Err("无效的扫描树父项".into());
            }
            offsets[parent + 1] += 1;
        }
        let node = &mut nodes[i];
        errors += u64::from(node.read_error);
        skipped += u64::from(node.skipped);
        directories += u64::from(i != 0 && node.is_dir);
        if node.is_dir || node.skipped {
            node.bytes = 0;
        } else {
            files += 1;
            if largest.len() == 100 && by_rank(&nodes, i, largest[99]) != Ordering::Less {
                continue;
            }
            let at =
                largest.partition_point(|&other| by_rank(&nodes, other, i) != Ordering::Greater);
            largest.insert(at, i);
            largest.truncate(100);
        }
    }
    for i in 1..offsets.len() {
        offsets[i] += offsets[i - 1];
    }
    let mut edges = vec![0; nodes.len() - 1];
    // Fill by decrementing end offsets, restoring them to start offsets without a cursor copy.
    for i in (1..nodes.len()).rev() {
        if i % 1024 == 0 {
            cancelled(cancel)?;
        }
        let p = nodes[i].parent;
        nodes[p].bytes = nodes[p]
            .bytes
            .checked_add(nodes[i].bytes)
            .ok_or("逻辑大小溢出")?;
        offsets[p + 1] -= 1;
        edges[offsets[p + 1] as usize] = i as u32;
    }
    offsets.copy_within(1.., 0);
    *offsets.last_mut().unwrap() = edges.len() as u32;
    let bytes = nodes[0].bytes;
    cancelled(cancel)?;
    Ok(ScanResult {
        root,
        nodes,
        largest,
        files,
        directories,
        bytes,
        errors,
        skipped,
        first_error,
        offsets,
        edges,
    })
}

#[cfg(windows)]
pub fn scan(path: &Path, cancel: &AtomicBool) -> Result<ScanResult, String> {
    walk::scan(path, cancel)
}

#[cfg(not(windows))]
pub fn scan(_path: &Path, cancel: &AtomicBool) -> Result<ScanResult, String> {
    cancelled(cancel)?;
    Err("普通目录扫描需要 Windows".into())
}

#[cfg(all(test, windows))]
#[path = "scan/tests.rs"]
mod tests;
