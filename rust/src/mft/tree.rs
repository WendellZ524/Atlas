use super::{record::*, volume::canceled};
use crate::scan::{self, Node, ScanResult};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ffi::OsString,
    os::windows::ffi::OsStrExt,
    path::PathBuf,
    sync::atomic::AtomicBool,
};
pub(super) struct Builder {
    records: HashMap<u64, Record>,
    extensions: Vec<Record>,
}
impl Builder {
    pub fn new() -> Self {
        Self {
            records: HashMap::new(),
            extensions: Vec::new(),
        }
    }
    pub fn add(&mut self, r: Record) -> R<()> {
        if r.base != 0 {
            self.extensions.push(r)
        } else if self.records.insert(r.id, r).is_some() {
            return Err("重复 MFT 记录".into());
        }
        Ok(())
    }
    pub fn finish(mut self, root: PathBuf, c: &AtomicBool) -> R<ScanResult> {
        let mut omitted = 0;
        for ext in self.extensions {
            canceled(c)?;
            if ext.base & SLOT_MASK < 16 {
                continue;
            }
            let Some(base) = self.records.get_mut(&ext.base) else {
                omitted += 1;
                continue;
            };
            base.has_dos_name |= ext.has_dos_name;
            base.names.extend(ext.names);
            base.reparse |= ext.reparse;
            if let Some(n) = ext.size {
                if base.size.replace(n).is_some_and(|v| v != n) {
                    return Err("主数据流长度冲突".into());
                }
            }
        }
        struct Link {
            r: u64,
            n: OsString,
            dir: bool,
            skip: bool,
            size: u64,
        }
        let mut links: HashMap<u64, Vec<Link>> = HashMap::new();
        let mut suppressed = Vec::new();
        let root_id = self
            .records
            .values()
            .find(|r| r.id & SLOT_MASK == 5 && r.directory && !r.reparse)
            .ok_or("缺少有效的 NTFS 根目录")?
            .id;
        let dir_refs: HashSet<u64> = self
            .records
            .values()
            .filter(|r| r.directory)
            .map(|r| r.id)
            .collect();
        for (_, mut r) in self.records {
            canceled(c)?;
            if r.id & SLOT_MASK < 16 {
                if r.id != root_id {
                    suppressed.push(r.id)
                }
                continue;
            }
            if r.names.len() > 1 {
                r.names
                    .sort_unstable_by(|a, b| (a.parent, &a.text).cmp(&(b.parent, &b.text)));
                r.names
                    .dedup_by(|a, b| a.parent == b.parent && a.text == b.text)
            }
            if r.names.is_empty() && !r.has_dos_name {
                omitted += 1;
                continue;
            }
            if r.directory && r.reparse {
                suppressed.push(r.id)
            }
            for name in r.names {
                if name.text == "." || name.text == ".." || name.text.encode_wide().any(|x| x == 58)
                {
                    omitted += 1;
                    continue;
                }
                if name.parent & SLOT_MASK < 16 && name.parent != root_id {
                    suppressed.push(name.parent)
                } else if !dir_refs.contains(&name.parent) {
                    omitted += 1;
                    continue;
                }
                links.entry(name.parent).or_default().push(Link {
                    r: r.id,
                    n: name.text,
                    dir: r.directory,
                    skip: r.reparse,
                    size: r.size.unwrap_or(0),
                });
            }
        }
        drop(dir_refs);
        let mut nodes = vec![Node {
            name: root.as_os_str().to_owned(),
            parent: 0,
            is_dir: true,
            bytes: 0,
            skipped: false,
            read_error: false,
        }];
        let mut todo = VecDeque::from([(root_id, 0usize)]);
        let mut visited = HashSet::from([root_id]);
        while let Some((id, p)) = todo.pop_front() {
            canceled(c)?;
            if let Some(mut children) = links.remove(&id) {
                children.sort_unstable_by(|a, b| a.n.cmp(&b.n));
                let mut it = children.into_iter().peekable();
                while let Some(entry) = it.next() {
                    if it.peek().is_some_and(|v| v.n == entry.n) {
                        omitted += 1;
                        while it.peek().is_some_and(|v| v.n == entry.n) {
                            it.next();
                            omitted += 1
                        }
                        continue;
                    }
                    if entry.dir && !visited.insert(entry.r) {
                        omitted += 1;
                        continue;
                    }
                    if entry.dir && !entry.skip {
                        todo.push_back((entry.r, nodes.len()))
                    }
                    nodes.push(Node {
                        name: entry.n,
                        parent: p,
                        is_dir: entry.dir,
                        bytes: if entry.skip || entry.dir {
                            0
                        } else {
                            entry.size
                        },
                        skipped: entry.skip,
                        read_error: false,
                    });
                }
            }
        }
        while let Some(x) = suppressed.pop() {
            if let Some(rows) = links.remove(&x) {
                suppressed.extend(rows.into_iter().filter(|l| l.dir).map(|l| l.r))
            }
        }
        omitted += links.values().map(Vec::len).sum::<usize>();
        nodes[0].read_error = omitted != 0;
        let mut result = scan::from_nodes(
            root,
            nodes,
            (omitted > 0).then(|| format!("未能关联 {omitted} 条 MFT 名称记录")),
            c,
        )?;
        result.errors = omitted as u64;
        Ok(result)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn indexes_hard_links_and_extension_lengths() {
        let id = |n| 1u64 << 48 | n;
        let mut b = Builder::new();
        let rec = |n, dir| Record {
            id: id(n),
            base: 0,
            directory: dir,
            reparse: false,
            size: None,
            has_dos_name: false,
            names: vec![],
        };
        b.add(rec(5, true)).unwrap();
        let mut f = rec(42, false);
        f.names.push(Name {
            parent: id(5),
            text: "first".into(),
        });
        b.add(f).unwrap();
        let mut ext = rec(70, false);
        ext.base = id(42);
        ext.size = Some(91);
        ext.names.push(Name {
            parent: id(5),
            text: "other".into(),
        });
        b.add(ext).unwrap();
        let res = b
            .finish(PathBuf::from("D:\\"), &AtomicBool::new(false))
            .unwrap();
        assert_eq!((res.files, res.bytes, res.errors), (2, 182, 0));
    }
}
