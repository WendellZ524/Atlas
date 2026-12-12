use super::{Member, storage_volumes};
use std::collections::HashMap;
use std::io;
use std::sync::{
    Condvar, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CopyMedium {
    Ssd,
    SsdSpaces,
    HardDisk,
    Unknown,
    UnsupportedBus,
}

impl CopyMedium {
    pub(super) fn from_members(bus: &str, members: &[Member]) -> Self {
        if members.iter().any(Member::rotates) {
            return Self::HardDisk;
        }
        if members.is_empty() || members.iter().any(|m| m.media != "SSD") {
            return Self::Unknown;
        }
        let direct = |b: &str| matches!(b, "SATA" | "NVMe");
        if bus == "Spaces" && members.iter().all(|m| direct(&m.bus)) {
            Self::SsdSpaces
        } else if direct(bus) && members.len() == 1 && members[0].bus == bus {
            Self::Ssd
        } else {
            Self::UnsupportedBus
        }
    }
}

struct Snapshot {
    taken: Instant,
    volumes: HashMap<String, CopyMedium>,
}

struct Inventory {
    snapshot: Option<Snapshot>,
    loading: bool,
    generation: u64,
}

static INVENTORY: Mutex<Inventory> = Mutex::new(Inventory {
    snapshot: None,
    loading: false,
    generation: 0,
});
static UPDATED: Condvar = Condvar::new();

fn current(state: &Inventory) -> Option<&Snapshot> {
    state
        .snapshot
        .as_ref()
        .filter(|s| s.taken.elapsed() < Duration::from_secs(60))
}

fn start_refresh(state: &mut Inventory) -> bool {
    if state.loading {
        return true;
    }
    let generation = state.generation;
    state.loading = std::thread::Builder::new()
        .name("atlas-copy-media".into())
        .spawn(move || {
            let volumes = storage_volumes()
                .unwrap_or_default()
                .into_iter()
                .filter(|v| !v.volume_path.is_empty())
                .map(|v| (v.volume_path.to_ascii_lowercase(), v.copy_medium))
                .collect();
            let mut state = INVENTORY.lock().unwrap();
            if state.generation == generation {
                state.snapshot = Some(Snapshot {
                    taken: Instant::now(),
                    volumes,
                });
            }
            state.loading = false;
            UPDATED.notify_all();
        })
        .is_ok();
    state.loading
}

pub(crate) fn prepare_copy_media() {
    let mut state = INVENTORY.lock().unwrap();
    if current(&state).is_none() {
        start_refresh(&mut state);
    }
}

pub(crate) fn invalidate_copy_media() {
    let mut state = INVENTORY.lock().unwrap();
    state.snapshot = None;
    state.generation = state.generation.wrapping_add(1);
    UPDATED.notify_all();
}

/// Match the GUID of the opened volume, never a cached drive letter. One bounded
/// storage-provider query serves concurrent jobs; a canceled job can leave immediately.
pub(crate) fn copy_medium(volume_guid: &str, cancel: &AtomicBool) -> io::Result<CopyMedium> {
    let mut state = INVENTORY.lock().unwrap();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if let Some(snapshot) = current(&state) {
            return Ok(snapshot
                .volumes
                .get(volume_guid)
                .copied()
                .unwrap_or(CopyMedium::Unknown));
        }
        if !start_refresh(&mut state) {
            return Ok(CopyMedium::Unknown);
        }
        state = UPDATED
            .wait_timeout(state, Duration::from_millis(50))
            .unwrap()
            .0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(bus: &str, media: &str, rpm: u64) -> Member {
        Member {
            bus: bus.into(),
            media: media.into(),
            model: String::new(),
            rpm,
        }
    }

    #[test]
    fn qualifies_only_supported_ssds_and_all_ssd_spaces() {
        use CopyMedium::*;
        assert_eq!(
            CopyMedium::from_members("SATA", &[member("SATA", "SSD", 0)]),
            Ssd
        );
        assert_eq!(
            CopyMedium::from_members("NVMe", &[member("NVMe", "Unspecified", 0)]),
            Unknown
        );
        assert_eq!(
            CopyMedium::from_members(
                "Spaces",
                &[member("NVMe", "SSD", 0), member("SATA", "SSD", 0)]
            ),
            SsdSpaces
        );
        assert_eq!(
            CopyMedium::from_members(
                "Spaces",
                &[member("NVMe", "SSD", 0), member("SATA", "HDD", 7200)]
            ),
            HardDisk
        );
        assert_eq!(CopyMedium::from_members("Spaces", &[]), Unknown);
        assert_eq!(
            CopyMedium::from_members("Spaces", &[member("SATA", "SSD", 0), member("SATA", "", 0)]),
            Unknown
        );
        assert_eq!(
            CopyMedium::from_members("USB", &[member("USB", "SSD", 0)]),
            UnsupportedBus
        );
        assert_eq!(
            CopyMedium::from_members("USB", &[member("USB", "", 5400)]),
            HardDisk
        );
        assert_eq!(
            CopyMedium::from_members("SATA", &[member("SATA", "SSD", u32::MAX.into())]),
            HardDisk
        );
    }
}
