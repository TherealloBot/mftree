//! Fast disk usage scanning for Windows.
mod bytes;
pub mod elevate;
pub mod export;
pub mod filter;
pub mod fmt;
mod mft;
pub mod shellmenu;
pub mod tree;
pub mod treemap;
mod walk;
pub mod win;

use std::{
    io,
    sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    time::{Duration, Instant},
};

/// Shared between a running scan and whoever is watching it.
#[derive(Default)]
pub struct Progress {
    /// Bytes read (MFT) or entries found (folders).
    pub done: AtomicU64,
    /// Zero while unknown.
    pub total: AtomicU64,
    pub cancel: AtomicBool,
}

impl Progress {
    fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Method {
    Mft,
    Folders,
}

pub struct Scan {
    pub tree: tree::Tree,
    pub method: Method,
    /// MFT records that changed while being read, or folders that could not be opened.
    pub skipped: u32,
    pub took: Duration,
}

/// Scans a drive (`C:`) or folder, through the MFT when possible.
pub fn scan(path: &str, progress: &Progress) -> io::Result<Scan> {
    let start = Instant::now();
    let (method, (raw, skipped)) = match win::Drive::at(path) {
        Some(drive) if drive.ntfs && win::is_admin() => (Method::Mft, mft::scan(&drive, progress)?),
        _ => (Method::Folders, walk::scan(path, progress)?),
    };
    Ok(Scan { tree: tree::Tree::build(raw), method, skipped, took: start.elapsed() })
}

/// A full path without a trailing backslash; drives become `C:`.
pub fn absolute(path: &str) -> String {
    let mut s = path.trim().replace('/', "\\");
    // `C:` alone would mean the current folder on that drive.
    if s.len() != 2 || !s.ends_with(':') {
        s = std::path::absolute(&s).map_or(s, |p| p.to_string_lossy().into_owned());
    }
    s.truncate(s.trim_end_matches('\\').len());
    s
}
