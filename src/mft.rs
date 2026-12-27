//! Reads the NTFS Master File Table straight from the volume.
use crate::{
    Progress,
    bytes::{push_utf16, u16_at, u32_at, u64_at, utf16},
    tree::{EXISTS, FOLDER, Link, Raw},
    win::{self, Drive, PageBuf},
};
use std::{
    io,
    sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed},
};

const FSCTL_GET_NTFS_VOLUME_DATA: u32 = 0x90064;
const FSCTL_GET_RETRIEVAL_POINTERS: u32 = 0x90073;
const ROOT_RECORD: u32 = 5;

const CHUNK: u64 = 1 << 20;
const GRAIN: u64 = 64 << 10;
/// Holes shorter than this many grains are read through; a seek costs more.
const MAX_GAP: u64 = 4;
const THREADS: usize = 8;
const REF_MASK: u64 = 0xFFFF_FFFF_FFFF;

/// Undoes NTFS update-sequence protection. False if the record is torn or malformed.
fn fixup(r: &mut [u8]) -> bool {
    let (off, count) = (u16_at(r, 4), u16_at(r, 6));
    if count == 0 || off + count * 2 > r.len() || (count - 1) * 512 > r.len() {
        return false;
    }
    let stamp = [r[off], r[off + 1]];
    for i in 1..count {
        let end = i * 512 - 2;
        if [r[end], r[end + 1]] != stamp {
            return false;
        }
        r[end] = r[off + 2 * i];
        r[end + 1] = r[off + 2 * i + 1];
    }
    true
}

/// Attributes of a fixed-up record as `(type, bytes)`, ignoring malformed tails.
fn attributes(r: &[u8]) -> impl Iterator<Item = (usize, &[u8])> {
    let mut p = u16_at(r, 20);
    std::iter::from_fn(move || {
        if p + 24 > r.len() {
            return None;
        }
        let (kind, len) = (u32_at(r, p), u32_at(r, p + 4));
        if kind == 0xFFFF_FFFF || len < 24 || p + len > r.len() {
            return None;
        }
        let a = &r[p..p + len];
        p += len;
        Some((kind, a))
    })
}

/// Content of a resident attribute.
fn resident(a: &[u8]) -> Option<&[u8]> {
    let (len, off) = (u32_at(a, 16), u16_at(a, 20));
    a.get(off..off.checked_add(len)?)
}

/// Mapping pairs of a non-resident attribute as `(lcn, clusters)`; `None` is a sparse hole.
fn runs(a: &[u8]) -> impl Iterator<Item = (Option<u64>, u64)> {
    let mut p = if a.len() >= 64 { u16_at(a, 32) } else { a.len() };
    let mut lcn = 0i64;
    std::iter::from_fn(move || {
        let head = *a.get(p)?;
        let (nl, no) = ((head & 15) as usize, (head >> 4) as usize);
        if head == 0 || nl > 8 || no > 8 {
            return None;
        }
        let body = a.get(p + 1..p + 1 + nl + no)?;
        p += 1 + nl + no;
        let int = |b: &[u8]| b.iter().rev().fold(0u64, |v, x| v << 8 | *x as u64);
        let len = int(&body[..nl]);
        if no == 0 {
            return Some((None, len));
        }
        let shift = 64 - 8 * no as u32;
        lcn = lcn.wrapping_add((int(&body[nl..]) << shift) as i64 >> shift);
        Some((Some(lcn as u64), len))
    })
}

/// Per-record facts. Extension records write to their base record, possibly from another thread.
struct Records {
    size: Vec<AtomicU64>,
    clusters: Vec<AtomicU64>,
    mtime: Vec<AtomicU64>,
    flags: Vec<AtomicU32>,
}

impl Records {
    fn new(n: usize) -> Self {
        let z = || (0..n).map(|_| AtomicU64::new(0)).collect();
        Self { size: z(), clusters: z(), mtime: z(), flags: (0..n).map(|_| AtomicU32::new(0)).collect() }
    }
}

#[derive(Default)]
struct Local {
    links: Vec<Link>,
    names: String,
    torn: u32,
}

/// Decodes consecutive records starting at record `first`.
fn decode(buf: &mut [u8], record: usize, first: usize, all: &Records, out: &mut Local) {
    for (i, r) in buf.chunks_exact_mut(record).enumerate() {
        if &r[..4] != b"FILE" || r[22] & 1 == 0 {
            continue;
        }
        if !fixup(r) {
            out.torn += 1;
            continue;
        }
        let base = (u64_at(r, 32) & REF_MASK) as usize;
        let id = if base == 0 { first + i } else { base };
        let Some(flags) = all.flags.get(id) else { continue };
        if base == 0 {
            flags.store(EXISTS | (r[22] as u32 & FOLDER), Relaxed)
        }
        for (kind, a) in attributes(r) {
            match (kind, a[8]) {
                (0x10, 0) => {
                    if let Some(c) = resident(a).filter(|c| c.len() >= 16) {
                        all.mtime[id].store(u64_at(c, 8), Relaxed)
                    }
                }
                (0x30, 0) => {
                    let Some(c) = resident(a).filter(|c| c.len() >= 66) else { continue };
                    let Some(name) = c.get(66..66 + 2 * c[64] as usize) else { continue };
                    let is_short_alias = c[65] == 2;
                    if is_short_alias {
                        continue;
                    }
                    let name = Link {
                        id: id as u32,
                        parent: u64_at(c, 0) as u32,
                        name: out.names.len() as u32,
                        len: push_utf16(&mut out.names, utf16(name)),
                    };
                    out.links.push(name);
                }
                (0x80, 0) if a[9] == 0 => all.size[id].store(u32_at(a, 16) as u64, Relaxed),
                (0x80, 1) if a.len() >= 64 => {
                    // Sizes are only valid in a stream's first extent.
                    if a[9] == 0 && u64_at(a, 16) == 0 {
                        all.size[id].store(u64_at(a, 48), Relaxed)
                    }
                    // Count real clusters: header sizes include holes, e.g. $BadClus spans the volume.
                    let used: u64 = runs(a).filter(|r| r.0.is_some()).map(|r| r.1).sum();
                    all.clusters[id].fetch_add(used, Relaxed);
                }
                // Attributes are sorted by type.
                (k, _) if k > 0x80 => break,
                _ => {}
            }
        }
    }
}

struct Job {
    offset: u64,
    len: u64,
    first: usize,
}

/// Splits the MFT into reads, leaving out long stretches the bitmap marks unused.
fn plan(extents: &[(u64, u64)], cluster: u64, record: u64, valid: u64, bits: &[u8]) -> Vec<Job> {
    let used = |r: u64| bits.get(r as usize / 8).is_none_or(|b| b >> (r % 8) & 1 == 1);
    let (mut jobs, mut at) = (vec![], 0);
    for &(lcn, clusters) in extents {
        let len = (clusters * cluster).min(valid.saturating_sub(at));
        let mut emit = |from: u64, to: u64| {
            let (mut o, to) = (from * GRAIN, (to * GRAIN).min(len));
            while o < to {
                let n = CHUNK.min(to - o);
                jobs.push(Job { offset: lcn * cluster + o, len: n, first: ((at + o) / record) as usize });
                o += n;
            }
        };
        let mut open: Option<(u64, u64)> = None;
        for g in 0..len.div_ceil(GRAIN) {
            let from = (at + g * GRAIN) / record;
            if !(from..from + GRAIN / record).any(used) {
                continue;
            }
            open = Some(match open {
                Some((s, last)) if g - last <= MAX_GAP => (s, g),
                Some((s, last)) => {
                    emit(s, last + 1);
                    (g, g)
                }
                None => (g, g),
            });
        }
        if let Some((s, last)) = open {
            emit(s, last + 1)
        }
        at += clusters * cluster;
    }
    jobs
}

/// Extents from the filesystem driver, for MFTs too fragmented for record 0 to list them all.
fn extents_from_driver(letter: char) -> io::Result<Vec<(u64, u64)>> {
    let mft = win::open_mft(letter)?;
    let (mut out, mut vcn, mut buf) = (vec![], 0u64, vec![0u8; 64 << 10]);
    loop {
        let got = win::ioctl(&mft, FSCTL_GET_RETRIEVAL_POINTERS, &vcn.to_le_bytes(), &mut buf)?;
        let n = u32_at(&buf, 0);
        if got < 16 || n == 0 {
            break;
        }
        let start = vcn;
        for e in buf[16..got].as_chunks::<16>().0.iter().take(n) {
            let next = u64_at(e, 0);
            out.push((u64_at(e, 8), next - vcn));
            vcn = next;
        }
        if vcn == start || got < buf.len() - 16 {
            break;
        }
    }
    Ok(out)
}

/// Also returns how many records changed while being read.
pub fn scan(drive: &Drive, progress: &Progress) -> io::Result<(Raw, u32)> {
    let letter = drive.letter;
    let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_string());
    let vol = win::open_volume(letter)?;
    let mut vd = [0u8; 128];
    win::ioctl(&vol, FSCTL_GET_NTFS_VOLUME_DATA, &[], &mut vd)?;
    let (cluster, record) = (u32_at(&vd, 44) as u64, u32_at(&vd, 48));
    let (valid, start) = (u64_at(&vd, 56), u64_at(&vd, 64));
    if cluster == 0 || !(512..=GRAIN as usize).contains(&record) {
        return Err(bad("unsupported NTFS layout"));
    }

    let mut head = PageBuf::new(64 << 10);
    win::read_at(&vol, start * cluster, &mut head)?;
    let r0 = &mut head[..record];
    if &r0[..4] != b"FILE" || !fixup(r0) {
        return Err(bad("could not read the first MFT record"));
    }
    let (mut extents, mut bits) = (vec![], vec![]);
    for (kind, a) in attributes(r0) {
        match (kind, a[8]) {
            (0x80, 1) => extents = runs(a).filter_map(|(l, n)| Some((l?, n))).collect(),
            (0xB0, 0) => bits = resident(a).unwrap_or_default().to_vec(),
            (0xB0, 1) => {
                for (lcn, n) in runs(a) {
                    let mut b = PageBuf::new((n * cluster) as usize);
                    if let Some(lcn) = lcn {
                        win::read_at(&vol, lcn * cluster, &mut b)?
                    }
                    bits.extend_from_slice(&b);
                }
            }
            _ => {}
        }
    }
    let covers = |e: &[(u64, u64)]| e.iter().map(|e| e.1).sum::<u64>() * cluster >= valid;
    if !covers(&extents) {
        extents = extents_from_driver(letter)?
    }
    if !covers(&extents) {
        return Err(bad("could not locate the whole MFT"));
    }

    let jobs = plan(&extents, cluster, record as u64, valid, &bits);
    progress.total.store(jobs.iter().map(|j| j.len).sum(), Relaxed);
    let all = Records::new((valid / record as u64) as usize);
    let next = AtomicUsize::new(0);
    let parts = std::thread::scope(|s| {
        let workers: Vec<_> = (0..THREADS)
            .map(|_| {
                s.spawn(|| -> io::Result<Local> {
                    let vol = win::open_volume(letter)?;
                    let (mut buf, mut out) = (PageBuf::new(CHUNK as usize), Local::default());
                    while let Some(j) = jobs.get(next.fetch_add(1, Relaxed)) {
                        if progress.cancelled() {
                            return Err(io::ErrorKind::Interrupted.into());
                        }
                        win::read_at(&vol, j.offset, &mut buf[..j.len.next_multiple_of(4096) as usize])?;
                        decode(&mut buf[..j.len as usize], record, j.first, &all, &mut out);
                        progress.done.fetch_add(j.len, Relaxed);
                    }
                    Ok(out)
                })
            })
            .collect();
        workers.into_iter().map(|w| w.join().expect("scan thread panicked")).collect::<io::Result<Vec<_>>>()
    })?;
    Ok(finish(parts, all, cluster, drive.path()))
}

fn finish(parts: Vec<Local>, all: Records, cluster: u64, root: String) -> (Raw, u32) {
    let plain = |v: Vec<AtomicU64>| v.into_iter().map(AtomicU64::into_inner).collect::<Vec<_>>();
    let torn = parts.iter().map(|p| p.torn).sum();
    let mut alloc = plain(all.clusters);
    alloc.iter_mut().for_each(|c| *c *= cluster);
    let raw = Raw {
        parts: parts.into_iter().map(|p| (p.links, p.names)).collect(),
        size: plain(all.size),
        alloc,
        mtime: plain(all.mtime),
        flags: all.flags.into_iter().map(AtomicU32::into_inner).collect(),
        root_id: ROOT_RECORD,
        root_name: root,
    };
    (raw, torn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Tree;

    fn attr(kind: u32, nonres: bool, body: &[u8]) -> Vec<u8> {
        let head = if nonres { 16 } else { 24 };
        let len = (head + body.len()).next_multiple_of(8);
        let mut a = vec![0u8; len];
        a[..4].copy_from_slice(&kind.to_le_bytes());
        a[4..8].copy_from_slice(&(len as u32).to_le_bytes());
        a[8] = nonres as u8;
        if !nonres {
            a[16..20].copy_from_slice(&(body.len() as u32).to_le_bytes());
            a[20] = 24;
        }
        a[head..head + body.len()].copy_from_slice(body);
        a
    }

    fn name(parent: u32, ns: u8, s: &str) -> Vec<u8> {
        let mut b = vec![0u8; 66];
        b[..4].copy_from_slice(&parent.to_le_bytes());
        b[6] = 1;
        b[64] = s.encode_utf16().count() as u8;
        b[65] = ns;
        b.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
        attr(0x30, false, &b)
    }

    fn data(first_vcn: u64, size: u64, runs: &[u8]) -> Vec<u8> {
        let mut b = vec![0u8; 48];
        b[..8].copy_from_slice(&first_vcn.to_le_bytes());
        b[16] = 64;
        b[32..40].copy_from_slice(&size.to_le_bytes());
        b.extend(runs);
        attr(0x80, true, &b)
    }

    fn record(flags: u8, base: u32, attrs: &[Vec<u8>]) -> Vec<u8> {
        let mut r = vec![0u8; 1024];
        r[..4].copy_from_slice(b"FILE");
        (r[4], r[6], r[20], r[22]) = (48, 3, 56, flags);
        r[32..36].copy_from_slice(&base.to_le_bytes());
        let body: Vec<u8> = attrs.iter().flatten().copied().chain([255; 4]).collect();
        r[56..56 + body.len()].copy_from_slice(&body);
        r[48..50].copy_from_slice(&[7, 7]);
        for k in 1..3 {
            let e = k * 512 - 2;
            (r[48 + 2 * k], r[49 + 2 * k]) = (r[e], r[e + 1]);
            r[e..e + 2].copy_from_slice(&[7, 7]);
        }
        r
    }

    fn tree(records: Vec<Vec<u8>>) -> Tree {
        let all = Records::new(records.len());
        let (mut buf, mut out) = (records.concat(), Local::default());
        decode(&mut buf, 1024, 0, &all, &mut out);
        Tree::build(finish(vec![out], all, 4096, "T:".into()).0)
    }

    #[test]
    fn decodes_links_sizes_and_extension_records() {
        let empty = || vec![0u8; 1024];
        let long = "long name that crosses the first sector boundary ".repeat(4);
        let t = tree(vec![
            empty(),
            empty(),
            empty(),
            empty(),
            empty(),
            record(3, 0, &[name(5, 3, ".")]),
            record(3, 0, &[name(5, 1, "dir")]),
            // hard-linked file with an 8.3 alias, 2 clusters + a hole, continued in record 8
            record(
                1,
                0,
                &[name(6, 1, &long), name(6, 2, "LONG~1"), name(5, 1, "other.TXT"), data(0, 9000, &[0x11, 2, 40, 0x01, 100, 0])],
            ),
            record(1, 7, &[data(102, 0, &[0x11, 1, 80, 0])]),
            record(1, 0, &[name(6, 1, "small.txt"), attr(0x80, false, &[1; 10])]),
            record(0, 0, &[name(6, 1, "deleted"), attr(0x80, false, &[1; 10])]),
        ]);
        let root = 0;
        assert_eq!((t.files(root), t.folders(root)), (3, 1));
        assert_eq!(t.size(root), 9000 * 2 + 10);
        assert_eq!(t.alloc(root), 3 * 4096, "shared clusters count once, holes never");
        let dir = t.children(root).iter().copied().find(|n| t.is_dir(*n)).unwrap();
        assert_eq!((t.name(dir), t.size(dir)), ("dir", 9010));
        assert!(t.children(dir).iter().any(|n| t.name(*n) == long));
        let txt = t.ext_stats().iter().find(|e| e.name == "txt").unwrap();
        assert_eq!(txt.files, 2, "extensions ignore case");
    }

    #[test]
    fn torn_and_malformed_records_are_skipped() {
        let mut torn = record(1, 0, &[name(5, 1, "x")]);
        torn[510] = 0;
        let mut wild = record(1, 0, &[name(5, 1, "y")]);
        wild[56 + 16] = 0xFF; // resident length past the end
        let mut recs = vec![vec![0u8; 1024]; 5];
        recs.extend([record(3, 0, &[name(5, 3, ".")]), torn, wild]);
        let t = tree(recs);
        assert_eq!(t.files(0), 0);
    }

    #[test]
    fn plan_skips_unused_stretches() {
        let mut bits = vec![0u8; 1024]; // 8192 records, 8 MB
        bits[0] = 1;
        bits[1023] = 0x80;
        let jobs = plan(&[(100, 1024), (9000, 1024)], 4096, 1024, 8 << 20, &bits);
        let got: Vec<_> = jobs.iter().map(|j| (j.offset, j.len, j.first)).collect();
        assert_eq!(got, [(100 * 4096, GRAIN, 0), (9000 * 4096 + (4 << 20) - GRAIN, GRAIN, 8192 - 64)]);
        assert_eq!(plan(&[(100, 1024)], 4096, 1024, 4 << 20, &[]).len(), 4, "no bitmap reads everything");
    }

    #[test]
    fn negative_run_offsets() {
        let a = data(0, 1, &[0x21, 5, 0, 1, 0x11, 3, 0xF0, 0]);
        assert_eq!(runs(&a).collect::<Vec<_>>(), [(Some(256), 5), (Some(240), 3)]);
    }
}
