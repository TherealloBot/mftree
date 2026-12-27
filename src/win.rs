//! The few Win32 calls we need.
use std::{ffi::c_void, io, ptr::null_mut};

pub type Raw = *mut c_void;

#[repr(C)]
#[derive(Default)]
struct Overlapped {
    internal: [usize; 2],
    offset: u32,
    offset_high: u32,
    event: usize,
}

#[repr(C)]
struct UnicodeString {
    len: u16,
    max: u16,
    buf: *const u16,
}

#[repr(C)]
struct ObjectAttributes {
    len: u32,
    root: Raw,
    name: *const UnicodeString,
    attributes: u32,
    security: Raw,
    qos: Raw,
}

#[repr(C)]
struct ShellExecuteInfo {
    size: u32,
    mask: u32,
    hwnd: Raw,
    verb: *const u16,
    file: *const u16,
    args: *const u16,
    dir: *const u16,
    show: i32,
    instance: Raw,
    id_list: Raw,
    class: *const u16,
    class_key: Raw,
    hot_key: u32,
    icon: Raw,
    process: Raw,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileW(name: *const u16, access: u32, share: u32, sa: Raw, disp: u32, flags: u32, template: Raw) -> Raw;
    fn ReadFile(h: Raw, buf: *mut u8, len: u32, read: *mut u32, ov: *mut Overlapped) -> i32;
    fn DeviceIoControl(h: Raw, code: u32, inp: *const u8, inl: u32, out: *mut u8, outl: u32, ret: *mut u32, ov: Raw) -> i32;
    fn CloseHandle(h: Raw) -> i32;
    fn VirtualAlloc(addr: Raw, len: usize, kind: u32, protect: u32) -> *mut u8;
    fn VirtualFree(addr: *mut u8, len: usize, kind: u32) -> i32;
    fn FileTimeToLocalFileTime(utc: *const u64, local: *mut u64) -> i32;
    fn GetLogicalDrives() -> u32;
    fn GetSystemTimeAsFileTime(out: *mut u64);
    fn GetDiskFreeSpaceExW(dir: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    fn GetVolumeInformationW(
        root: *const u16,
        name: *mut u16,
        nl: u32,
        serial: *mut u32,
        max: *mut u32,
        flags: *mut u32,
        fs: *mut u16,
        fl: u32,
    ) -> i32;
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtOpenFile(h: *mut Raw, access: u32, oa: *const ObjectAttributes, io: *mut [usize; 2], share: u32, opts: u32) -> i32;
    fn NtQueryDirectoryFile(
        h: Raw,
        ev: Raw,
        apc: Raw,
        ctx: Raw,
        io: *mut [usize; 2],
        buf: *mut u8,
        len: u32,
        class: u32,
        single: u8,
        name: Raw,
        restart: u8,
    ) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn IsUserAnAdmin() -> i32;
    fn ShellExecuteExW(info: *mut ShellExecuteInfo) -> i32;
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub struct Handle(usize);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0 as Raw) };
    }
}

impl Handle {
    fn open(path: &str, access: u32, flags: u32) -> io::Result<Self> {
        let h = unsafe { CreateFileW(wide(path).as_ptr(), access, 7, null_mut(), 3, flags, null_mut()) };
        if h as isize == -1 { Err(io::Error::last_os_error()) } else { Ok(Self(h as usize)) }
    }

    /// Raw volume, read-only and unbuffered.
    pub fn volume(letter: char) -> io::Result<Self> {
        Self::open(&format!(r"\\.\{letter}:"), 0x8000_0000, 0x2000_0000)
    }

    /// Metadata-only handle to the MFT itself.
    pub fn mft(letter: char) -> io::Result<Self> {
        Self::open(&format!(r"{letter}:\$MFT"), 0x80, 0x80)
    }

    /// Opens a directory for listing. `parent` makes `name` relative to it.
    pub fn dir(parent: Option<&Handle>, name: &[u16]) -> Option<Self> {
        let len = u16::try_from(name.len() * 2).ok()?;
        let us = UnicodeString { len, max: len, buf: name.as_ptr() };
        let oa = ObjectAttributes {
            len: size_of::<ObjectAttributes>() as u32,
            root: parent.map_or(null_mut(), |p| p.0 as Raw),
            name: &us,
            attributes: 0x40,
            security: null_mut(),
            qos: null_mut(),
        };
        let (mut h, mut io) = (null_mut(), [0; 2]);
        // LIST_DIRECTORY | SYNCHRONIZE; DIRECTORY_FILE | SYNC_IO | OPEN_FOR_BACKUP
        let st = unsafe { NtOpenFile(&mut h, 0x10_0001, &oa, &mut io, 7, 0x4021) };
        (st == 0).then(|| Self(h as usize))
    }

    /// Fills `buf` with FILE_FULL_DIR_INFORMATION entries; false when done.
    pub fn list(&self, buf: &mut [u8]) -> bool {
        let (n, mut io) = (null_mut(), [0; 2]);
        unsafe { NtQueryDirectoryFile(self.0 as Raw, n, n, n, &mut io, buf.as_mut_ptr(), buf.len() as u32, 2, 0, n, 0) == 0 }
    }

    pub fn read_at(&self, off: u64, buf: &mut [u8]) -> io::Result<()> {
        let mut ov = Overlapped { offset: off as u32, offset_high: (off >> 32) as u32, ..Default::default() };
        let mut got = 0;
        if unsafe { ReadFile(self.0 as Raw, buf.as_mut_ptr(), buf.len() as u32, &mut got, &mut ov) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if got as usize != buf.len() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(())
    }

    /// Returns the bytes written. ERROR_MORE_DATA counts as success.
    pub fn ioctl(&self, code: u32, input: &[u8], out: &mut [u8]) -> io::Result<usize> {
        let mut got = 0;
        let ok = unsafe {
            DeviceIoControl(
                self.0 as Raw,
                code,
                input.as_ptr(),
                input.len() as u32,
                out.as_mut_ptr(),
                out.len() as u32,
                &mut got,
                null_mut(),
            )
        };
        if ok == 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(234) {
                return Err(e);
            }
        }
        Ok(got as usize)
    }
}

/// Page-aligned buffer, required for unbuffered reads.
pub struct PageBuf(*mut u8, usize);

impl PageBuf {
    pub fn new(len: usize) -> Self {
        let p = unsafe { VirtualAlloc(null_mut(), len, 0x3000, 4) };
        assert!(!p.is_null(), "out of memory");
        Self(p, len)
    }
}

impl Drop for PageBuf {
    fn drop(&mut self) {
        unsafe { VirtualFree(self.0, 0, 0x8000) };
    }
}

impl std::ops::Deref for PageBuf {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.0, self.1) }
    }
}

impl std::ops::DerefMut for PageBuf {
    fn deref_mut(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.0, self.1) }
    }
}

#[derive(Clone, Debug)]
pub struct Drive {
    pub letter: char,
    pub label: String,
    pub ntfs: bool,
    pub total: u64,
    pub free: u64,
}

pub fn drives() -> Vec<Drive> {
    let mask = unsafe { GetLogicalDrives() };
    ('A'..='Z').enumerate().filter(|(i, _)| mask >> i & 1 == 1).filter_map(|(_, l)| drive(l)).collect()
}

pub fn drive(letter: char) -> Option<Drive> {
    let root = wide(&format!(r"{letter}:\"));
    let (mut avail, mut total, mut free) = (0, 0, 0);
    if unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut avail, &mut total, &mut free) } == 0 {
        return None;
    }
    let (mut name, mut fs, n) = ([0u16; 261], [0u16; 261], null_mut());
    unsafe { GetVolumeInformationW(root.as_ptr(), name.as_mut_ptr(), 261, n as _, n as _, n as _, fs.as_mut_ptr(), 261) };
    let text = |b: &[u16]| String::from_utf16_lossy(b.split(|c| *c == 0).next().unwrap_or_default());
    Some(Drive { letter, label: text(&name), ntfs: text(&fs) == "NTFS", total, free })
}

pub fn is_admin() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

/// Starts this program elevated and returns its process handle. `None` if the prompt was declined.
pub fn start_as_admin(args: &str, visible: bool) -> io::Result<Option<Raw>> {
    let exe = wide(&std::env::current_exe()?.to_string_lossy());
    let (verb, args) = (wide("runas"), wide(args));
    let mut info = ShellExecuteInfo {
        size: size_of::<ShellExecuteInfo>() as u32,
        mask: 0x540, // keep the process handle, finish before returning, no error boxes
        hwnd: null_mut(),
        verb: verb.as_ptr(),
        file: exe.as_ptr(),
        args: args.as_ptr(),
        dir: std::ptr::null(),
        show: visible as i32,
        instance: null_mut(),
        id_list: null_mut(),
        class: std::ptr::null(),
        class_key: null_mut(),
        hot_key: 0,
        icon: null_mut(),
        process: null_mut(),
    };
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        let e = io::Error::last_os_error();
        return if e.raw_os_error() == Some(1223) { Ok(None) } else { Err(e) };
    }
    Ok(Some(info.process))
}

/// Joins arguments so Windows programs split them back the same way.
pub fn join_args(args: &[String]) -> String {
    let mut out = String::new();
    for a in args {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push('"');
        let mut slashes = 0;
        for c in a.chars() {
            // Backslashes are only special in front of a quote.
            if c == '"' {
                out.extend(std::iter::repeat_n('\\', slashes + 1));
            }
            slashes = if c == '\\' { slashes + 1 } else { 0 };
            out.push(c);
        }
        out.extend(std::iter::repeat_n('\\', slashes));
        out.push('"');
    }
    out
}

/// The current time as a UTC FILETIME.
pub fn now() -> u64 {
    let mut t = 0;
    unsafe { GetSystemTimeAsFileTime(&mut t) };
    t
}

/// Converts a UTC FILETIME to local time.
pub fn local_time(utc: u64) -> u64 {
    if utc == 0 {
        return 0;
    }
    let mut local = 0;
    unsafe { FileTimeToLocalFileTime(&utc, &mut local) };
    local
}

#[cfg(test)]
mod tests {
    #[test]
    fn joined_args_keep_quotes_and_backslashes() {
        let args = ["a b", r"C:\x\", r#"q"q"#, r#"\"z"#].map(String::from);
        assert_eq!(super::join_args(&args), r#""a b" "C:\x\\" "q\"q" "\\\"z""#);
    }
}
