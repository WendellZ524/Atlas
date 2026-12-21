//! Import only explicit local file lists. Never interpret text, virtual items
//! or foreign cuts as file operations.
use super::{Batch, CLIPBOARD, Clipboard, Selection, pin_directory, sequence};
use atlas_rust::desktop;
use std::{
    fs,
    path::{Component, PathBuf},
    sync::Arc,
};
use windows_sys::Win32::System::DataExchange::GetClipboardOwner;

const CHANGED: &str = "剪贴板已更改，请重新复制。";

fn current(hwnd: isize, private: bool) -> Result<(isize, u32), String> {
    if hwnd == 0 {
        return Err("没有可用的文件窗口。".into());
    }
    let owner = if private {
        hwnd
    } else {
        unsafe { GetClipboardOwner() as isize }
    };
    let revision = sequence(owner, private).map_err(|_| "剪贴板中没有可粘贴的文件。")?;
    Ok((owner, revision))
}

fn cached(
    c: &Clipboard,
    hwnd: isize,
    owner: isize,
    revision: u32,
) -> Result<Option<Arc<Batch>>, String> {
    if c.blocked_sequence == Some(revision) {
        return Err(CHANGED.into());
    }
    if let Some(s) = &c.selected
        && (s.owner, s.sequence) == (owner, revision)
    {
        if s.cut {
            return Err("此选区已剪切，请用 Ctrl+V 确认移动。".into());
        }
        return Ok(Some(s.batch.clone()));
    }
    if c.private || owner == hwnd {
        // Never resurrect a failed or invalidated in-window selection by
        // reading our own previously published file list back from Windows.
        return Err(CHANGED.into());
    }
    Ok(None)
}

fn capture(paths: Vec<PathBuf>) -> Result<Batch, String> {
    let parent = paths
        .first()
        .and_then(|p| p.parent())
        .ok_or("请选择文件或子目录。")?;
    if paths.iter().any(|path| path.parent() != Some(parent)) {
        return Err("来源分布在不同目录，请按目录分批复制。".into());
    }
    if parent
        .components()
        .any(|part| matches!(part, Component::Normal(name) if !desktop::valid_file_name(name)))
        || paths
            .iter()
            .any(|path| !path.file_name().is_some_and(desktop::valid_file_name))
    {
        return Err("剪贴板中有无效或保留的文件名。".into());
    }
    // Pin and validate every ancestor before querying even the first item's
    // type. A junction in a local path may otherwise reach a network share.
    let (_guard, _) = pin_directory(parent)?;
    let entries = paths
        .into_iter()
        .map(|path| {
            let meta =
                fs::symlink_metadata(&path).map_err(|e| format!("{} · {e}", path.display()))?;
            Ok((path, meta.is_dir()))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Batch::capture(entries).map(|(batch, _)| batch)
}

pub(super) fn clipboard_batch(hwnd: isize) -> Result<Arc<Batch>, String> {
    let private = CLIPBOARD.with_borrow(|c| c.private);
    let (owner, revision) = current(hwnd, private)?;
    if let Some(batch) = CLIPBOARD.with_borrow(|c| cached(c, hwnd, owner, revision))? {
        return Ok(batch);
    }
    // Keep neither a RefCell borrow nor the Windows clipboard open during
    // filesystem access. Delayed rendering may re-enter the message loop.
    let (paths, revision) = desktop::copied_files(hwnd, owner, revision)?;
    let batch = Arc::new(capture(paths)?);
    if current(hwnd, false)? != (owner, revision) {
        return Err(CHANGED.into());
    }
    CLIPBOARD.with_borrow_mut(|c| {
        if c.private || c.blocked_sequence == Some(revision) {
            return Err(CHANGED.into());
        }
        c.selected = Some(Selection {
            cut: false,
            owner,
            sequence: revision,
            batch: batch.clone(),
        });
        Ok(batch)
    })
}

/// Confirmation must not read a newly copied set of external paths.
pub(super) fn still_selected(hwnd: isize, batch: &Arc<Batch>) -> bool {
    CLIPBOARD.with_borrow(|c| {
        current(hwnd, c.private)
            .and_then(|(owner, revision)| cached(c, hwnd, owner, revision))
            .is_ok_and(|cached| cached.is_some_and(|old| Arc::ptr_eq(batch, &old)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn external_files_and_folders_keep_their_identity_across_confirmation() {
        let root = crate::test_directory();
        let file = root.join("文档 📂.txt");
        let folder = root.join("目录");
        fs::write(&file, b"original").unwrap();
        fs::create_dir(&folder).unwrap();
        let batch = Arc::new(capture(vec![file.clone(), folder.clone()]).unwrap());
        assert!(!batch.stamps[0].directory && batch.stamps[1].directory);
        assert!(batch.lock(&AtomicBool::new(false)).unwrap().is_some());
        let mut c = Clipboard {
            selected: Some(Selection {
                owner: 9,
                sequence: 33,
                cut: false,
                batch: batch.clone(),
            }),
            ..Default::default()
        };
        assert!(Arc::ptr_eq(&cached(&c, 1, 9, 33).unwrap().unwrap(), &batch));
        assert!(cached(&c, 1, 8, 33).unwrap().is_none());
        assert!(cached(&c, 1, 9, 34).unwrap().is_none());
        c.blocked_sequence = Some(33);
        assert!(cached(&c, 1, 9, 33).is_err());
        fs::rename(&file, root.join("old")).unwrap();
        fs::write(&file, b"new").unwrap();
        assert!(batch.lock(&AtomicBool::new(false)).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn invalid_or_mixed_external_sources_reject_the_entire_list() {
        for path in [
            r"\\server\share\a",
            r"\\?\GLOBALROOT\Device\HarddiskVolume1\a",
            r"C:\work\..\file",
            r"C:\work\a:stream",
            r"C:\NUL.txt",
            r"C:\bad.\x",
            r"C:\",
            r"relative.txt",
        ] {
            assert!(capture(vec![path.into()]).is_err(), "{path}");
        }
        let root = crate::test_directory();
        let file = root.join("file");
        fs::write(&file, b"test").unwrap();
        assert!(
            capture(vec![file.clone(), root.join("another/file")])
                .err()
                .unwrap()
                .contains("分批")
        );
        assert!(capture(vec![file, root.join("missing")]).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
