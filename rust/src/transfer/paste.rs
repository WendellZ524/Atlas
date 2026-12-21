//! Assign sibling names only after checking the complete, unmodified source graph.
use super::{Job, Key, Root, existing, invalid, native};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

fn copy_name(path: &Path, directory: bool, number: u32) -> io::Result<OsString> {
    let mut suffix = OsString::from(" - 副本");
    if number > 1 {
        suffix.push(format!(" ({number})"));
    }
    let stem = if directory {
        path.file_name()
    } else {
        if let Some(extension) = path.extension() {
            suffix.push(".");
            suffix.push(extension);
        }
        path.file_stem()
    }
    .ok_or_else(|| invalid("来源没有文件名"))?;
    // The NTFS component limit counts UTF-16 code units, not Rust bytes.
    // Keep the extension and avoid splitting a surrogate pair at the boundary.
    let room = 255usize.saturating_sub(suffix.encode_wide().count());
    let mut wide = stem.encode_wide();
    let mut units: Vec<_> = wide.by_ref().take(room).collect();
    if units.last().is_some_and(|c| (0xd800..=0xdbff).contains(c))
        && wide.next().is_some_and(|c| (0xdc00..=0xdfff).contains(&c))
    {
        units.pop();
    }
    if units.is_empty() {
        return Err(invalid("扩展名过长，无法创建副本，请先缩短文件名。"));
    }
    let mut name = OsString::from_wide(&units);
    name.push(suffix);
    Ok(name)
}

pub(super) fn allocate(
    job: &Job<'_>,
    roots: &mut [(Root, PathBuf)],
    mut reserved: BTreeMap<Key, usize>,
    keep_both: bool,
) -> io::Result<()> {
    for (index, (root, target)) in roots.iter_mut().enumerate() {
        job.check()?;
        if root.source != *target {
            if !keep_both || (root.create_only && reserved[&Key::new(target.as_os_str())] == index)
            {
                continue;
            }
            // Distinct paths to the same underlying file are not a self-paste.
            if !root.create_only
                && native::same(
                    &native::entry_handle(&root.source, 7)?,
                    &native::entry_handle(target, 7)?,
                )?
            {
                return Err(invalid("来源与目标指向同一文件"));
            }
        }
        let mut number = 1u32;
        loop {
            job.check()?;
            let name = copy_name(&root.target, root.directory, number)?;
            let candidate = root.target.with_file_name(name);
            let key = Key::new(candidate.as_os_str());
            if !reserved.contains_key(&key) && existing(&candidate)?.is_none() {
                reserved.insert(key, index);
                root.target = candidate;
                root.create_only = true;
                job.note(
                    &root.source,
                    format!("副本名称 → {}", root.target.display()),
                    false,
                    false,
                );
                break;
            }
            number = number
                .checked_add(1)
                .ok_or_else(|| invalid("没有可用的副本名称"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn long_names_keep_the_extension_and_never_split_a_surrogate_pair() {
    let stem = "a".repeat(245);
    let file = format!("{stem}📂.txt");
    let result = copy_name(Path::new(&file), false, 1).unwrap();
    assert_eq!(result, OsString::from(format!("{stem} - 副本.txt")));
}
