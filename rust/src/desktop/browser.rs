use std::cmp::Ordering;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering as AtomicOrdering},
};
use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows_sys::Win32::UI::Shell::StrCmpLogicalW;

pub(super) struct Entry {
    pub name: OsString,
    wide: Vec<u16>,
    pub directory: bool,
    pub bytes: u64,
    modified: u64,
    kind: String,
}

impl Entry {
    pub fn cell(&self, col: i32) -> OsString {
        match col {
            0 => self.name.clone(),
            1 => self.kind.as_str().into(),
            2 if !self.directory => super::size(self.bytes).into(),
            3 => local_date(self.modified).into(),
            _ => OsString::new(),
        }
    }
}

fn local_date(ticks: u64) -> String {
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    unsafe {
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut local: SYSTEMTIME = std::mem::zeroed();
        if FileTimeToSystemTime(&file, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0
        {
            return String::new();
        }
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute
        )
    }
}

pub(super) struct Listing {
    pub entries: Vec<Entry>,
    pub skipped: usize,
}

pub(super) fn read(
    path: &Path,
    show_hidden: bool,
    reveal: &[OsString],
    stop: &AtomicBool,
) -> Result<Listing, String> {
    let mut result = Vec::new();
    let mut skipped = 0;
    for entry in fs::read_dir(path).map_err(|e| e.to_string())? {
        if stop.load(AtomicOrdering::Relaxed) {
            return Err("导航已取消。".into());
        }
        let Ok(entry) = entry else {
            skipped += 1;
            continue;
        };
        let Ok(meta) = entry.metadata() else {
            skipped += 1;
            continue;
        };
        let attributes = meta.file_attributes();
        let directory = attributes & 16 != 0;
        let name = entry.file_name();
        if !show_hidden && attributes & 6 != 0 && !reveal.contains(&name) {
            continue;
        }
        let kind = if directory {
            "文件夹".into()
        } else {
            Path::new(&name)
                .extension()
                .filter(|e| !e.is_empty())
                .map(|e| format!("{} 文件", e.to_string_lossy().to_uppercase()))
                .unwrap_or_else(|| "文件".into())
        };
        let wide = name.encode_wide().chain([0]).collect();
        result.push(Entry {
            name,
            wide,
            directory,
            bytes: meta.file_size(),
            modified: meta.last_write_time(),
            kind,
        });
    }
    Ok(Listing {
        entries: result,
        skipped,
    })
}

pub(super) fn order(entries: &[Entry], filter: &OsStr, column: i32, reverse: bool) -> Vec<usize> {
    let query = filter.to_string_lossy().to_lowercase();
    let mut ids: Vec<_> = (0..entries.len())
        .filter(|i| {
            query.is_empty()
                || entries[*i]
                    .name
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(&query)
        })
        .collect();
    ids.sort_unstable_by(|a, b| {
        let (a, b) = (&entries[*a], &entries[*b]);
        let by_name = || {
            unsafe { StrCmpLogicalW(a.wide.as_ptr(), b.wide.as_ptr()) }
                .cmp(&0)
                .then_with(|| a.name.cmp(&b.name))
        };
        let field = match column {
            1 => a.kind.cmp(&b.kind),
            2 => a.bytes.cmp(&b.bytes),
            3 => a.modified.cmp(&b.modified),
            _ => Ordering::Equal,
        }
        .then_with(by_name);
        b.directory
            .cmp(&a.directory)
            .then(if reverse { field.reverse() } else { field })
    });
    ids
}

pub(super) struct BrowseRequest {
    pub cancel: Arc<AtomicBool>,
    pub background: bool,
}

pub(super) struct Tab {
    pub id: u64,
    pub generation: u64,
    pub path: PathBuf,
    pub history: Vec<PathBuf>,
    pub cursor: usize,
    pub entries: Arc<Vec<Entry>>,
    pub visible: Arc<Vec<usize>>,
    pub filter: OsString,
    pub selection: Vec<OsString>,
    pub column: i32,
    pub reverse: bool,
    pub skipped: usize,
    pub show_hidden: bool,
    pub loading: Option<BrowseRequest>,
    // Job indices that changed files during enumeration. Shell operations have no job index.
    pub refresh_pending: Vec<Option<usize>>,
    pub message: String,
}
impl Tab {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            generation: 0,
            path: PathBuf::new(),
            history: vec![],
            cursor: 0,
            entries: Arc::default(),
            visible: Arc::default(),
            filter: OsString::new(),
            selection: vec![],
            column: 0,
            reverse: false,
            skipped: 0,
            show_hidden: false,
            loading: None,
            refresh_pending: vec![],
            message: String::new(),
        }
    }
    pub fn reorder(&mut self) {
        self.visible = Arc::new(order(
            &self.entries,
            &self.filter,
            self.column,
            self.reverse,
        ));
    }
    pub fn selected_path(&self, row: usize) -> Option<PathBuf> {
        self.visible
            .get(row)
            .map(|i| self.path.join(&self.entries[*i].name))
    }
}
impl Drop for Tab {
    fn drop(&mut self) {
        if let Some(read) = &self.loading {
            read.cancel.store(true, AtomicOrdering::Relaxed);
        }
    }
}

pub fn browse_metrics(path: &Path) -> Result<(usize, usize, u64), String> {
    let entries = read(path, true, &[], &AtomicBool::new(false))?.entries;
    let ids = order(&entries, OsStr::new(""), 0, false);
    Ok(ids.into_iter().fold((0, 0, 0), |(f, d, b), i| {
        let e = &entries[i];
        if e.directory {
            (f, d + 1, b)
        } else {
            (f + 1, d, b + e.bytes)
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStringExt;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn directory_worker_preserves_native_names_and_honors_cancellation() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let folder =
            std::env::temp_dir().join(format!("atlas-browser-{}-{nonce}", std::process::id()));
        fs::create_dir(&folder).unwrap();
        let native = OsString::from_wide(&[0x41, 0xd800, 0x42]);
        let file = folder.join(&native);
        fs::write(&file, b"Atlas").unwrap();
        let stop = AtomicBool::new(false);
        let listing = read(&folder, true, &[], &stop).unwrap();
        assert_eq!(listing.entries[0].name, native);
        assert_eq!(browse_metrics(&folder).unwrap(), (1, 0, 5));
        stop.store(true, AtomicOrdering::Relaxed);
        assert!(read(&folder, true, &[], &stop).is_err());
        fs::remove_file(&file).unwrap();
        fs::remove_dir(&folder).unwrap();
    }
}
