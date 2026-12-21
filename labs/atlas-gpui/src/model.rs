//! Immutable browser snapshot shared by the GPUI render and search workers.
use atlas_rust::desktop::browser::{self, Entry};
use std::ffi::OsStr;
use std::path::Path;
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub struct Listing {
    entries: Vec<Entry>,
    by_name: Vec<usize>,
    pub skipped: usize,
    search_names: OnceLock<String>,
}

#[derive(Default, Clone, Copy)]
pub struct ViewOptions {
    pub column: i32,
    pub reverse: bool,
    pub hidden: bool,
}

#[cfg(test)]
pub fn load(path: &Path) -> Result<Listing, String> {
    load_cancellable(path, &AtomicBool::new(false), ViewOptions::default())
}

pub fn load_cancellable(
    path: &Path,
    stop: &AtomicBool,
    view: ViewOptions,
) -> Result<Listing, String> {
    let check = || {
        if stop.load(Ordering::Relaxed) {
            Err("导航已取消。".to_owned())
        } else {
            Ok(())
        }
    };
    check()?;
    let browser::Listing { entries, skipped } = browser::read(path, view.hidden, &[], stop)?;
    check()?;
    let by_name = browser::order(&entries, OsStr::new(""), view.column, view.reverse);
    check()?;
    Ok(Listing {
        entries,
        by_name,
        skipped,
        search_names: OnceLock::new(),
    })
}

impl Listing {
    pub fn len(&self) -> usize {
        self.by_name.len()
    }

    /// All indices refer to the sorted snapshot, including filter hits.
    pub fn entry(&self, index: usize) -> &Entry {
        &self.entries[self.by_name[index]]
    }

    pub fn filter(&self, query: &str) -> Vec<usize> {
        if query.is_empty() {
            return (0..self.len()).collect();
        }

        // NUL cannot occur in Windows file names. Store one folded string in
        // display order rather than keeping a String and allocation per row.
        // File operations always use the original native name.
        let names = self.search_names.get_or_init(|| {
            let capacity = self.entries.iter().map(|entry| entry.name.len() + 1).sum();
            let mut names = String::with_capacity(capacity);
            for &i in &self.by_name {
                names.push_str(&self.entries[i].name.to_string_lossy().to_lowercase());
                names.push('\0');
            }
            names
        });
        let needle = query.to_lowercase();
        names
            .split_terminator('\0')
            .enumerate()
            .filter_map(|(i, name)| name.contains(&needle).then_some(i))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::fs;
    use std::os::windows::ffi::OsStringExt;

    #[test]
    fn filters_preserve_folder_first_natural_order_and_stable_indices() {
        let path = crate::test_directory();
        fs::create_dir(path.join("z")).unwrap();
        fs::write(path.join("测试10.txt"), b"abcdefgh").unwrap();
        fs::write(path.join("测试2.TxT"), b"abc").unwrap();
        let files = load(&path).unwrap();
        assert_eq!(files.skipped, 0);
        assert_eq!(files.len(), 3);
        assert!(files.entry(0).directory);
        assert_eq!(files.entry(1).name, "测试2.TxT");
        assert_eq!(files.entry(1).bytes, 3);
        assert_eq!(files.entry(2).name, "测试10.txt");
        assert_eq!(files.filter(""), [0, 1, 2]);
        assert!(files.search_names.get().is_none());
        assert_eq!(files.filter(".TXT"), [1, 2]);
        assert_eq!(files.filter("测试1"), [2]);
        assert_eq!(files.filter("txt"), [1, 2]);
        assert!(files.filter("txt测试").is_empty());
        assert!(files.filter("txt\0测试").is_empty());
        assert!(files.filter("missing").is_empty());
        assert_eq!(files.filter(""), [0, 1, 2]);
        let reverse = load_cancellable(
            &path,
            &AtomicBool::new(false),
            ViewOptions {
                column: 2,
                reverse: true,
                hidden: false,
            },
        )
        .unwrap();
        assert!(reverse.entry(0).directory);
        assert_eq!(reverse.entry(1).bytes, 8);
        assert_eq!(reverse.filter("2."), [2]);
        fs::remove_file(path.join("测试10.txt")).unwrap();
        fs::remove_file(path.join("测试2.TxT")).unwrap();
        fs::remove_dir(path.join("z")).unwrap();
        fs::remove_dir(path).unwrap();
    }

    #[test]
    fn keeps_native_names_and_distinguishes_missing_cancelled_and_empty() {
        let path = crate::test_directory();
        assert!(load_cancellable(&path, &AtomicBool::new(true), ViewOptions::default()).is_err());
        assert_eq!(load(&path).unwrap().len(), 0);
        assert!(load(&path).unwrap().filter("a").is_empty());
        let native = OsString::from_wide(&[0x41, 0xd800, 0x42]);
        fs::write(path.join(&native), b"Atlas").unwrap();
        let files = load(&path).unwrap();
        let hit = files.entry(files.filter("a")[0]);
        assert_eq!(hit.name, native);
        assert_eq!(fs::read(path.join(&hit.name)).unwrap(), b"Atlas");
        fs::remove_file(path.join(&native)).unwrap();
        fs::remove_dir(&path).unwrap();
        assert!(load(&path).is_err());
    }
}
