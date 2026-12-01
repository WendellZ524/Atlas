//! NTFS 3.x FILE records. Unknown attributes are skipped after validating their envelope.
use std::{ffi::OsString, os::windows::ffi::OsStringExt};

pub(super) const SLOT_MASK: u64 = (1u64 << 48) - 1;
pub(super) type R<T> = Result<T, String>;
pub(super) fn word(b: &[u8], p: usize) -> R<u16> {
    Ok(u16::from_le_bytes(
        b.get(p..p + 2).ok_or("truncated u16")?.try_into().unwrap(),
    ))
}
pub(super) fn dword(b: &[u8], p: usize) -> R<u32> {
    Ok(u32::from_le_bytes(
        b.get(p..p + 4).ok_or("truncated u32")?.try_into().unwrap(),
    ))
}
pub(super) fn quad(b: &[u8], p: usize) -> R<u64> {
    Ok(u64::from_le_bytes(
        b.get(p..p + 8).ok_or("truncated u64")?.try_into().unwrap(),
    ))
}
#[derive(Debug, PartialEq, Eq, Clone)]
pub(super) struct Run {
    pub vcn: u64,
    pub lcn: u64,
    pub count: u64,
}
#[derive(Debug)]
pub(super) struct Name {
    pub parent: u64,
    pub text: OsString,
}
#[derive(Debug)]
pub(super) struct Record {
    pub id: u64,
    pub base: u64,
    pub directory: bool,
    pub reparse: bool,
    pub size: Option<u64>,
    pub has_dos_name: bool,
    pub names: Vec<Name>,
}
fn variable(b: &[u8], signed: bool) -> i128 {
    let mut v = if signed && b.last().is_some_and(|x| x & 128 != 0) {
        -1i128
    } else {
        0
    };
    for c in b.iter().rev() {
        v = (v << 8) | i128::from(*c)
    }
    v
}
fn runs(attr: &[u8], clusters: u64, out: &mut Vec<Run>) -> R<()> {
    let mut v = quad(attr, 16)?;
    let end = quad(attr, 24)?.checked_add(1).ok_or("invalid VCN")?;
    let mut p = word(attr, 32)? as usize;
    let mut phys = 0i128;
    if p < 64 || v >= end || end > clusters || word(attr, 12)? != 0 {
        return Err("invalid MFT extent header".into());
    }
    loop {
        let h = *attr.get(p).ok_or("missing runlist terminator")?;
        p += 1;
        if h == 0 {
            if v != end {
                return Err("incomplete runlist".into());
            }
            return Ok(());
        }
        let n = (h & 15) as usize;
        let m = (h >> 4) as usize;
        if !(1..=8).contains(&n) || !(1..=8).contains(&m) {
            return Err("unsupported MFT run".into());
        }
        let count = u64::try_from(variable(
            attr.get(p..p + n).ok_or("truncated run length")?,
            false,
        ))
        .map_err(|_| "invalid length")?;
        p += n;
        phys += variable(attr.get(p..p + m).ok_or("truncated run offset")?, true);
        p += m;
        let lcn = u64::try_from(phys).map_err(|_| "negative physical extent")?;
        if count == 0 || count > end - v || lcn > clusters || count > clusters - lcn {
            return Err("out of volume MFT run".into());
        }
        out.push(Run { vcn: v, lcn, count });
        v += count;
    }
}
pub(super) fn parse(
    buf: &mut [u8],
    slot: u64,
    sector: usize,
    minor: u16,
    clusters: u64,
    table: Option<u64>,
    extents: &mut Vec<Run>,
) -> R<Option<Record>> {
    if buf.get(..4) != Some(b"FILE") {
        return if buf.iter().all(|b| *b == 0) {
            Ok(None)
        } else {
            Err("invalid FILE signature".into())
        };
    }
    let flags = word(buf, 22)?;
    if flags & 1 == 0 {
        return Ok(None);
    }
    let usa = word(buf, 4)? as usize;
    let n = word(buf, 6)? as usize;
    let stride = if n == buf.len() / 512 + 1 {
        512
    } else {
        sector
    };
    if stride < 512
        || n < 2
        || n != buf.len() / stride + 1
        || usa < 42
        || usa % 2 != 0
        || usa + 2 * n > stride - 2
    {
        return Err("invalid update sequence array".into());
    }
    let marker = word(buf, usa)?;
    for i in 1..n {
        let end = i * stride - 2;
        if word(buf, end)? != marker {
            return Err("torn FILE record".into());
        }
        let restored = word(buf, usa + i * 2)?.to_le_bytes();
        buf[end..end + 2].copy_from_slice(&restored)
    }
    if minor == 1 && dword(buf, 44)? != slot as u32 {
        return Err("wrong FILE slot".into());
    }
    let base = quad(buf, 32)?;
    let id = (u64::from(word(buf, 16)?) << 48) | slot;
    let mut rec = Record {
        id,
        base,
        directory: flags & 2 != 0,
        reparse: false,
        size: None,
        has_dos_name: false,
        names: Vec::new(),
    };
    let table_stream = slot == 0 || table == Some(base);
    let used = dword(buf, 24)? as usize;
    let mut p = word(buf, 20)? as usize;
    if used > buf.len() || p < usa + 2 * n || p % 8 != 0 || dword(buf, 28)? as usize != buf.len() {
        return Err("invalid FILE bounds".into());
    }
    loop {
        let a = buf.get(p..used).ok_or("missing attribute terminator")?;
        let ty = dword(a, 0)?;
        if ty == u32::MAX {
            return Ok(Some(rec));
        }
        let len = dword(a, 4)? as usize;
        let a = a.get(..len).ok_or("truncated attribute")?;
        let nonresident = *a.get(8).ok_or("missing attribute header")?;
        let header = if nonresident == 0 { 24 } else { 64 };
        if nonresident > 1 || len < header || len % 8 != 0 {
            return Err("invalid attribute header".into());
        }
        let named = a[9] != 0;
        let name_at = word(a, 10)? as usize;
        if named && (name_at < header || name_at + 2 * a[9] as usize > len) {
            return Err("invalid attribute name".into());
        }
        if nonresident == 0 {
            let at = word(a, 20)? as usize;
            let size = dword(a, 16)? as usize;
            if at < header {
                return Err("invalid resident offset".into());
            }
            let data = a
                .get(at..at + size)
                .ok_or("invalid resident attribute bounds")?;
            match ty {
                0x10 => rec.reparse |= dword(data, 32)? & 0x400 != 0,
                0x30 => {
                    let chars = *data.get(64).ok_or("missing filename length")? as usize;
                    let ns = *data.get(65).ok_or("missing filename namespace")?;
                    if chars == 0 || ns > 3 {
                        return Err("invalid filename namespace or length".into());
                    }
                    let raw = data.get(66..66 + 2 * chars).ok_or("truncated filename")?;
                    let wide: Vec<_> = raw
                        .chunks_exact(2)
                        .map(|x| u16::from_le_bytes([x[0], x[1]]))
                        .collect();
                    if wide.iter().any(|x| matches!(x, 0 | 47 | 92)) {
                        return Err("invalid filename".into());
                    }
                    rec.has_dos_name |= ns == 2;
                    if ns != 2 {
                        rec.names.push(Name {
                            parent: quad(data, 0)?,
                            text: OsString::from_wide(&wide),
                        })
                    }
                }
                0x80 if !named => {
                    if table_stream || rec.size.replace(size as u64).is_some() {
                        return Err("conflicting resident data".into());
                    }
                }
                _ => {}
            }
        } else if ty == 0x10 || ty == 0x30 {
            return Err("nonresident filename or standard information".into());
        } else if ty == 0x80 && !named {
            if quad(a, 16)? == 0 {
                let size = quad(a, 48)?;
                if size > i64::MAX as u64 || rec.size.replace(size).is_some() {
                    return Err("invalid logical length".into());
                }
            }
            if table_stream {
                runs(a, clusters, extents)?
            }
        }
        rec.reparse |= ty == 0xc0;
        p += len;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resident_record() -> [u8; 1024] {
        let mut buf = [0; 1024];
        buf[..4].copy_from_slice(b"FILE");
        buf[4..6].copy_from_slice(&48u16.to_le_bytes());
        buf[6..8].copy_from_slice(&3u16.to_le_bytes());
        buf[16..18].copy_from_slice(&2u16.to_le_bytes());
        buf[20..22].copy_from_slice(&56u16.to_le_bytes());
        buf[22..24].copy_from_slice(&1u16.to_le_bytes());
        buf[24..28].copy_from_slice(&92u32.to_le_bytes());
        buf[28..32].copy_from_slice(&1024u32.to_le_bytes());
        buf[44..48].copy_from_slice(&42u32.to_le_bytes());
        for offset in [48, 510, 1022] {
            buf[offset..offset + 2].copy_from_slice(&0xcafeu16.to_le_bytes());
        }
        let data = &mut buf[56..88];
        data[..4].copy_from_slice(&0x80u32.to_le_bytes());
        data[4..8].copy_from_slice(&32u32.to_le_bytes());
        data[16..20].copy_from_slice(&3u32.to_le_bytes());
        data[20..22].copy_from_slice(&24u16.to_le_bytes());
        data[24..27].copy_from_slice(b"abc");
        buf[88..92].copy_from_slice(&u32::MAX.to_le_bytes());
        buf
    }

    #[test]
    fn reads_resident_logical_size_after_validating_each_sector() {
        let parse_fixture = |b: &mut [u8]| parse(b, 42, 512, 1, 1000, None, &mut Vec::new());
        let rec = parse_fixture(&mut resident_record()).unwrap().unwrap();
        assert_eq!(rec.id, (2u64 << 48) | 42);
        assert_eq!(rec.size, Some(3));
        let mut torn = resident_record();
        torn[1022] = 0;
        assert!(parse_fixture(&mut torn).unwrap_err().contains("torn"));
        let mut truncated = resident_record();
        truncated[72..76].copy_from_slice(&9u32.to_le_bytes());
        assert!(parse_fixture(&mut truncated).is_err());
    }

    #[test]
    fn sparse_and_out_of_volume_mft_extents_are_rejected() {
        let mut a = [0u8; 72];
        a[32] = 64;
        a[64..68].copy_from_slice(&[0x11, 1, 9, 0]);
        let mut r = Vec::new();
        runs(&a, 10, &mut r).unwrap();
        assert_eq!(
            r,
            [Run {
                vcn: 0,
                lcn: 9,
                count: 1
            }]
        );
        a[66] = 10;
        assert!(runs(&a, 10, &mut Vec::new()).is_err());
        a[64] = 1;
        assert!(runs(&a, 10, &mut Vec::new()).is_err());
    }
}
