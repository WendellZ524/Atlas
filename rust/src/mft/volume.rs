use super::record::*;
use std::{
    alloc::{Layout, alloc_zeroed, dealloc},
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    ptr::NonNull,
    sync::atomic::{AtomicBool, Ordering},
};
const BLOCK: usize = 2 * 1024 * 1024;
pub(super) fn canceled(c: &AtomicBool) -> R<()> {
    if c.load(Ordering::Relaxed) {
        Err("已取消".into())
    } else {
        Ok(())
    }
}
#[derive(Debug, PartialEq, Eq)]
struct Geometry {
    sector: usize,
    cluster: u64,
    record: usize,
    clusters: u64,
    table: u64,
    lcn: u64,
    minor: u16,
}
fn geometry(f: &File) -> R<Geometry> {
    use windows_sys::Win32::System::IO::DeviceIoControl;
    let mut b = [0u8; 256];
    let mut n = 0;
    if unsafe {
        DeviceIoControl(
            f.as_raw_handle(),
            0x90064,
            std::ptr::null(),
            0,
            b.as_mut_ptr().cast(),
            256,
            &mut n,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().to_string());
    }
    if n < 104 || word(&b, 100)? != 3 {
        return Err("需要 NTFS 3.0 或 3.1".into());
    }
    let g = Geometry {
        sector: dword(&b, 40)? as usize,
        cluster: dword(&b, 44)? as u64,
        record: dword(&b, 48)? as usize,
        clusters: quad(&b, 16)?,
        table: quad(&b, 56)?,
        lcn: quad(&b, 64)?,
        minor: word(&b, 102)?,
    };
    if !(512..=65536).contains(&g.sector)
        || !g.sector.is_power_of_two()
        || !(g.sector as u64..=2 * 1024 * 1024).contains(&g.cluster)
        || !g.cluster.is_power_of_two()
        || !(512..=65536).contains(&g.record)
        || !g.record.is_power_of_two()
        || g.lcn >= g.clusters
        || g.clusters
            .checked_mul(g.cluster)
            .is_none_or(|v| v > i64::MAX as u64 || g.table > v)
        || g.table < 6 * g.record as u64
        || g.table % g.record as u64 != 0
        || g.table / g.record as u64 > SLOT_MASK
        || g.minor > 1
    {
        return Err("NTFS 卷参数超出支持范围".into());
    }
    Ok(g)
}
struct Aligned {
    pointer: NonNull<u8>,
    layout: Layout,
}
impl Aligned {
    fn new() -> R<Self> {
        let layout = Layout::from_size_align(BLOCK + 2 * 65536, 65536).unwrap();
        let pointer = NonNull::new(unsafe { alloc_zeroed(layout) }).ok_or("无法分配卷缓冲区")?;
        Ok(Self { pointer, layout })
    }
    fn read(&mut self, f: &mut File, offset: u64, out: &mut [u8], sector: usize) -> R<()> {
        let prefix = (offset % sector as u64) as usize;
        let total = (prefix + out.len()).next_multiple_of(sector);
        if total > self.layout.size() {
            return Err("volume read too large".into());
        }
        // The allocation is sector-aligned and initialized once for all volume reads.
        let scratch = unsafe { std::slice::from_raw_parts_mut(self.pointer.as_ptr(), total) };
        f.seek(SeekFrom::Start(offset - prefix as u64))
            .and_then(|_| f.read_exact(scratch))
            .map_err(|e| e.to_string())?;
        out.copy_from_slice(&scratch[prefix..prefix + out.len()]);
        Ok(())
    }
}
impl Drop for Aligned {
    fn drop(&mut self) {
        unsafe { dealloc(self.pointer.as_ptr(), self.layout) }
    }
}
type Map = BTreeMap<u64, Run>;
fn extend(map: &mut Map, runs: &mut Vec<Run>) -> R<()> {
    for r in runs.drain(..) {
        if let Some(e) = map.get(&r.vcn) {
            if e != &r {
                return Err("MFT 区段映射发生变化".into());
            }
            continue;
        }
        if map
            .range(..r.vcn)
            .next_back()
            .is_some_and(|(_, e)| e.vcn + e.count > r.vcn)
            || map
                .range(r.vcn..)
                .next()
                .is_some_and(|(_, e)| e.vcn < r.vcn + r.count)
        {
            return Err("MFT 区段重叠".into());
        }
        map.insert(r.vcn, r);
    }
    Ok(())
}
fn read_at(
    f: &mut File,
    aligned: &mut Aligned,
    g: &Geometry,
    map: &Map,
    offset: u64,
    dst: &mut [u8],
) -> R<usize> {
    let mut done = 0;
    while done < dst.len() {
        let pos = offset + done as u64;
        let v = pos / g.cluster;
        let Some((_, r)) = map.range(..=v).next_back() else {
            break;
        };
        if v - r.vcn >= r.count {
            break;
        }
        let delta = pos - r.vcn * g.cluster;
        let len = ((dst.len() - done) as u64).min(r.count * g.cluster - delta) as usize;
        aligned.read(
            f,
            r.lcn * g.cluster + delta,
            &mut dst[done..done + len],
            g.sector,
        )?;
        done += len;
    }
    Ok(done)
}
pub(super) fn records(drive: char, c: &AtomicBool, mut emit: impl FnMut(Record) -> R<()>) -> R<()> {
    let mut f = OpenOptions::new()
        .read(true)
        .share_mode(3)
        .open(format!(r"\\.\{drive}:"))
        .map_err(|e| format!("打开只读卷 {drive}: {e}"))?;
    let g = geometry(&f)?;
    let mut aligned = Aligned::new()?;
    let mut first = vec![0u8; g.record];
    aligned.read(&mut f, g.lcn * g.cluster, &mut first, g.sector)?;
    let mut runs = Vec::new();
    let table = parse(
        &mut first, 0, g.sector, g.minor, g.clusters, None, &mut runs,
    )?
    .ok_or("缺少 MFT 主记录")?;
    if table.base != 0
        || table.id == 0
        || table.directory
        || table.reparse
        || table.size.unwrap_or(0) < g.table
        || !table
            .names
            .iter()
            .any(|x| x.parent & SLOT_MASK == 5 && x.text == "$MFT")
    {
        return Err("MFT 主记录校验失败".into());
    }
    let mut map = Map::new();
    extend(&mut map, &mut runs)?;
    if map.get(&0).map(|r| r.lcn) != Some(g.lcn) {
        return Err("MFT 首段与卷参数不一致".into());
    }
    let mut blocks = vec![0; BLOCK];
    let mut pos = 0;
    let mut segments = vec![];
    while pos < g.table {
        canceled(c)?;
        let want = (g.table - pos).min(BLOCK as u64) as usize;
        let n = read_at(&mut f, &mut aligned, &g, &map, pos, &mut blocks[..want])? / g.record
            * g.record;
        if n == 0 {
            return Err("未能定位后续 MFT 区段".into());
        }
        for bytes in blocks[..n].chunks_exact_mut(g.record) {
            canceled(c)?;
            let slot = pos / g.record as u64;
            if let Some(r) = parse(
                bytes,
                slot,
                g.sector,
                g.minor,
                g.clusters,
                Some(table.id),
                &mut runs,
            )
            .map_err(|e| format!("MFT slot {slot}: {e}"))?
            {
                if slot == 0 && (r.id != table.id || r.size != table.size) {
                    return Err("MFT 主记录发生变化".into());
                }
                if slot == 0 || r.base == table.id {
                    segments.push(slot);
                    extend(&mut map, &mut runs)?
                }
                emit(r)?;
            }
            pos += g.record as u64;
        }
    }
    let mut check = Map::new();
    for slot in segments {
        canceled(c)?;
        if read_at(
            &mut f,
            &mut aligned,
            &g,
            &map,
            slot * g.record as u64,
            &mut first,
        )? != g.record
        {
            return Err("短 MFT 记录".into());
        }
        let r = parse(
            &mut first,
            slot,
            g.sector,
            g.minor,
            g.clusters,
            Some(table.id),
            &mut runs,
        )?
        .ok_or("MFT 区段已消失")?;
        if (slot == 0 && (r.id != table.id || r.size != table.size))
            || (slot != 0 && r.base != table.id)
        {
            return Err("MFT 记录在扫描期间发生变化".into());
        }
        extend(&mut check, &mut runs)?;
    }
    if map != check || g != geometry(&f)? {
        return Err("扫描期间 MFT 卷映射发生变化".into());
    }
    Ok(())
}
