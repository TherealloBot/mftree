//! Folder-by-folder scan, for when the MFT is out of reach: no admin rights, a non-NTFS drive or a single folder.
use crate::{
    Progress,
    tree::{Link, Raw, Tree},
    win::Handle,
};
use std::{
    io,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
};

struct Job {
    parent: Option<Arc<Handle>>,
    name: Vec<u16>,
    id: u32,
}

#[derive(Default)]
struct Queue {
    jobs: Vec<Job>,
    busy: usize,
}

struct Entry {
    size: u64,
    alloc: u64,
    mtime: u64,
    dir: bool,
}

#[derive(Default)]
struct Local {
    links: Vec<Link>,
    entries: Vec<Entry>,
    names: String,
    failed: u32,
}

pub fn scan(path: &str, progress: &Progress) -> io::Result<Tree> {
    let path = path.trim_end_matches('\\');
    let native: Vec<u16> = match path.strip_prefix(r"\\") {
        Some(unc) => format!(r"\??\UNC\{unc}"),
        None if path.ends_with(':') => format!(r"\??\{path}\"),
        None => format!(r"\??\{path}"),
    }
    .encode_utf16()
    .collect();
    if Handle::dir(None, &native).is_none() {
        return Err(io::Error::new(io::ErrorKind::NotFound, format!("Could not open {path}")));
    }
    let queue = Mutex::new(Queue { jobs: vec![Job { parent: None, name: native, id: 0 }], busy: 0 });
    let (wake, ids) = (Condvar::new(), AtomicU32::new(1));
    let threads = std::thread::available_parallelism().map_or(8, |n| n.get()).clamp(4, 16);
    let parts: Vec<Local> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads).map(|_| s.spawn(|| work(&queue, &wake, &ids, progress))).collect();
        workers.into_iter().map(|w| w.join().expect("scan thread panicked")).collect()
    });
    if progress.cancelled() {
        return Err(io::ErrorKind::Interrupted.into());
    }

    let n = ids.into_inner() as usize;
    let (mut size, mut alloc, mut mtime, mut flags) = (vec![0; n], vec![0; n], vec![0; n], vec![0; n]);
    flags[0] = 3;
    let mut skipped = 0;
    let parts = parts
        .into_iter()
        .map(|p| {
            for (l, e) in p.links.iter().zip(&p.entries) {
                let i = l.id as usize;
                (size[i], alloc[i], mtime[i], flags[i]) = (e.size, e.alloc, e.mtime, 1 | (e.dir as u32) << 1);
            }
            skipped += p.failed;
            (p.links, p.names)
        })
        .collect();
    Ok(Tree::build(Raw { parts, size, alloc, mtime, flags, root_id: 0, root_name: path.into(), skipped }))
}

fn work(queue: &Mutex<Queue>, wake: &Condvar, ids: &AtomicU32, progress: &Progress) -> Local {
    let (mut out, mut buf, mut found) = (Local::default(), vec![0u8; 64 << 10], vec![]);
    loop {
        let job = {
            let mut q = queue.lock().unwrap();
            loop {
                if progress.cancelled() {
                    wake.notify_all();
                    return out;
                }
                if let Some(j) = q.jobs.pop() {
                    q.busy += 1;
                    break j;
                }
                if q.busy == 0 {
                    wake.notify_all();
                    return out;
                }
                q = wake.wait(q).unwrap();
            }
        };
        let before = out.links.len();
        match Handle::dir(job.parent.as_deref(), &job.name) {
            Some(h) => {
                let h = Arc::new(h);
                while h.list(&mut buf) {
                    entries(&buf, &h, job.id, ids, &mut out, &mut found)
                }
            }
            None => out.failed += 1,
        }
        progress.done.fetch_add((out.links.len() - before) as u64, Relaxed);
        let mut q = queue.lock().unwrap();
        q.busy -= 1;
        q.jobs.append(&mut found);
        drop(q);
        wake.notify_all();
    }
}

fn entries(buf: &[u8], dir: &Arc<Handle>, parent: u32, ids: &AtomicU32, out: &mut Local, found: &mut Vec<Job>) {
    let u32a = |b: &[u8], o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let u64a = |b: &[u8], o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
    let mut p = 0;
    loop {
        let e = &buf[p..];
        let attrs = u32a(e, 56);
        let name = e[68..68 + u32a(e, 60) as usize].as_chunks().0.iter().map(|u| u16::from_le_bytes(*u));
        let is_dots = matches!(name.len(), 1 | 2) && name.clone().all(|c| c == b'.' as u16);
        if !is_dots {
            let (id, at) = (ids.fetch_add(1, Relaxed), out.names.len());
            out.names.extend(char::decode_utf16(name.clone()).map(|c| c.unwrap_or('\u{FFFD}')));
            out.links.push(Link { id, parent, name: at as u32, len: (out.names.len() - at) as u16 });
            let is_dir = attrs & 0x10 != 0;
            out.entries.push(Entry { size: u64a(e, 40), alloc: u64a(e, 48), mtime: u64a(e, 24), dir: is_dir });
            // Junctions and symlinks point elsewhere; following them would count things twice.
            if is_dir && attrs & 0x400 == 0 {
                found.push(Job { parent: Some(dir.clone()), name: name.collect(), id })
            }
        }
        match u32a(e, 0) as usize {
            0 => break,
            next => p += next,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::Filter;

    #[test]
    fn walks_a_real_folder() {
        let dir = std::env::temp_dir().join(format!("mftree-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::write(dir.join("a/b/x.bin"), vec![0; 5000]).unwrap();
        std::fs::write(dir.join("ünï.txt"), "hi").unwrap();
        let t = scan(dir.to_str().unwrap(), &Progress::default());
        std::fs::remove_dir_all(&dir).unwrap();
        let t = t.unwrap();
        assert_eq!((t.size(0), t.files(0), t.folders(0)), (5002, 2, 2));
        let x = t.search(&Filter::new("X.B").unwrap(), 10);
        assert_eq!(x.len(), 1);
        assert!(t.path(x[0]).ends_with(r"\a\b\x.bin"));
        assert_eq!(t.search(&Filter::new("ünï").unwrap(), 10).len(), 1);
    }

    #[test]
    fn missing_folder_is_an_error() {
        assert!(scan(r"C:\no such folder here", &Progress::default()).is_err());
    }
}
