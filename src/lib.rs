//! Fast disk usage scanning for Windows.
pub mod elevate;
pub mod export;
pub mod filter;
pub mod fmt;
pub mod mft;
pub mod shellmenu;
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

#[cfg(test)]
mod tests {
    #[test]
    fn absolute_paths() {
        assert_eq!(super::absolute("C:"), "C:");
        assert_eq!(super::absolute("C:/"), "C:");
        assert_eq!(super::absolute(r"C:\Users\"), r"C:\Users");
        assert!(super::absolute("src").ends_with(r"\src"));
    }
}
