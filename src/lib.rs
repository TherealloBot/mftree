//! Fast disk usage scanning for Windows.
pub mod mft;
pub mod tree;
pub mod treemap;
pub mod walk;
pub mod win;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

/// Shared between a running scan and whoever is watching it.
#[derive(Default)]
pub struct Progress {
    /// Bytes read (MFT) or entries found (folder walk).
    pub done: AtomicU64,
    /// Zero while unknown.
    pub total: AtomicU64,
    pub cancel: AtomicBool,
}

impl Progress {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Relaxed)
    }
}

/// How a scan was done.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Method {
    Mft,
    Walk,
}

/// Scans a drive (`C:`) or folder, through the MFT when possible.
pub fn scan(path: &str, progress: &Progress) -> std::io::Result<(tree::Tree, Method)> {
    let mut c = path.trim_end_matches('\\').chars();
    if let (Some(letter), Some(':'), None) = (c.next(), c.next(), c.next())
        && win::is_admin()
        && win::drive(letter).is_some_and(|d| d.ntfs)
    {
        return mft::scan(letter.to_ascii_uppercase(), progress).map(|t| (t, Method::Mft));
    }
    walk::scan(path, progress).map(|t| (t, Method::Walk))
}
