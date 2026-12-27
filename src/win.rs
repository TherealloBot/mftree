//! Drives, raw reads, folder listings and admin rights.
use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::{
        fs::{FileExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    ptr::null_mut,
};
use windows::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FILE_DIRECTORY_FILE, FILE_OPEN_FOR_BACKUP_INTENT, FILE_SYNCHRONOUS_IO_NONALERT, FileFullDirectoryInformation,
            NtOpenFile, NtQueryDirectoryFile,
        },
    },
    Win32::{
        Foundation::{ERROR_CANCELLED, ERROR_MORE_DATA, HANDLE, OBJ_CASE_INSENSITIVE, UNICODE_STRING},
        Storage::FileSystem::{
            FILE_FLAG_NO_BUFFERING, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE, GetDiskFreeSpaceExW, GetLogicalDrives, GetVolumeInformationW, SYNCHRONIZE,
        },
        System::IO::DeviceIoControl,
        UI::Shell::{
            IsUserAnAdmin, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
        },
    },
    core::{HSTRING, PCWSTR, PWSTR, w},
};

/// The raw volume, unbuffered: offsets, lengths and buffers must be aligned to its sectors.
pub fn open_volume(letter: char) -> io::Result<File> {
    OpenOptions::new().read(true).custom_flags(FILE_FLAG_NO_BUFFERING.0).open(format!(r"\\.\{letter}:"))
}

/// The MFT as a file. Windows only lets us ask about it, not read it.
pub fn open_mft(letter: char) -> io::Result<File> {
    OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES.0).open(format!(r"{letter}:\$MFT"))
}

pub fn read_at(file: &File, offset: u64, buf: &mut [u8]) -> io::Result<()> {
    let got = file.seek_read(buf, offset)?;
    if got == buf.len() { Ok(()) } else { Err(io::ErrorKind::UnexpectedEof.into()) }
}

/// Returns the bytes written to `out`, which may be only the first part of the answer.
pub fn ioctl(file: &File, code: u32, input: &[u8], out: &mut [u8]) -> io::Result<usize> {
    let mut got = 0;
    let result = unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            code,
            Some(input.as_ptr().cast()),
            input.len() as u32,
            Some(out.as_mut_ptr().cast()),
            out.len() as u32,
            Some(&mut got),
            None,
        )
    };
    match result {
        Err(e) if e.code() != ERROR_MORE_DATA.to_hresult() => Err(e.into()),
        _ => Ok(got as usize),
    }
}

/// Page-aligned memory for unbuffered reads.
pub struct PageBuf {
    data: Vec<u8>,
    start: usize,
    len: usize,
}

impl PageBuf {
    pub fn new(len: usize) -> Self {
        const PAGE: usize = 4096;
        let data = vec![0; len + PAGE];
        Self { start: data.as_ptr().align_offset(PAGE), data, len }
    }
}

impl std::ops::Deref for PageBuf {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.data[self.start..][..self.len]
    }
}

impl std::ops::DerefMut for PageBuf {
    fn deref_mut(&mut self) -> &mut [u8] {
        &mut self.data[self.start..][..self.len]
    }
}

/// An open folder.
pub struct Folder(OwnedHandle);

impl Folder {
    /// `name` is relative to `parent`, or a full NT path such as `\??\C:\` without one.
    pub fn open(parent: Option<&Folder>, name: &[u16]) -> Option<Self> {
        let bytes = u16::try_from(name.len() * 2).ok()?;
        let name = UNICODE_STRING { Length: bytes, MaximumLength: bytes, Buffer: PWSTR(name.as_ptr().cast_mut()) };
        let what = OBJECT_ATTRIBUTES {
            Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
            RootDirectory: HANDLE(parent.map_or(null_mut(), |p| p.0.as_raw_handle())),
            ObjectName: &name,
            Attributes: OBJ_CASE_INSENSITIVE,
            ..Default::default()
        };
        let mut handle = HANDLE::default();
        let status = unsafe {
            NtOpenFile(
                &mut handle,
                FILE_LIST_DIRECTORY.0 | SYNCHRONIZE.0,
                &what,
                &mut Default::default(),
                (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0,
                (FILE_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_FOR_BACKUP_INTENT).0,
            )
        };
        status.is_ok().then(|| Self(unsafe { OwnedHandle::from_raw_handle(handle.0) }))
    }

    /// Fills `buf` with the next FILE_FULL_DIR_INFORMATION entries. False when there are no more.
    pub fn list(&self, buf: &mut [u8]) -> bool {
        let status = unsafe {
            NtQueryDirectoryFile(
                HANDLE(self.0.as_raw_handle()),
                None,
                None,
                None,
                &mut Default::default(),
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                FileFullDirectoryInformation,
                false,
                None,
                false,
            )
        };
        status.is_ok()
    }
}

#[derive(Clone)]
pub struct Drive {
    pub letter: char,
    pub label: String,
    pub ntfs: bool,
    pub total: u64,
    pub free: u64,
}

impl Drive {
    pub fn all() -> Vec<Self> {
        let mask = unsafe { GetLogicalDrives() };
        ('A'..='Z').enumerate().filter(|(i, _)| mask >> i & 1 == 1).filter_map(|(_, letter)| Self::get(letter)).collect()
    }

    /// The drive that `path` is the whole of, as in `C:`.
    pub fn at(path: &str) -> Option<Self> {
        let mut c = path.chars();
        match (c.next(), c.next(), c.next()) {
            (Some(letter), Some(':'), None) => Self::get(letter.to_ascii_uppercase()),
            _ => None,
        }
    }

    fn get(letter: char) -> Option<Self> {
        let root = HSTRING::from(format!(r"{letter}:\"));
        let (mut total, mut free, mut label, mut system) = (0, 0, [0u16; 261], [0u16; 261]);
        unsafe {
            GetDiskFreeSpaceExW(&root, None, Some(&mut total), Some(&mut free)).ok()?;
            _ = GetVolumeInformationW(&root, Some(&mut label), None, None, None, Some(&mut system));
        }
        let text = |b: &[u16]| String::from_utf16_lossy(b.split(|c| *c == 0).next().unwrap_or_default());
        Some(Self { letter, label: text(&label), ntfs: text(&system) == "NTFS", total, free })
    }

    pub fn path(&self) -> String {
        format!("{}:", self.letter)
    }

    pub fn used(&self) -> u64 {
        self.total - self.free
    }
}

pub fn is_admin() -> bool {
    unsafe { IsUserAnAdmin() }.as_bool()
}

/// Starts this program elevated and returns its process. `None` if the prompt was declined.
pub fn start_as_admin(args: &[String], visible: bool) -> io::Result<Option<OwnedHandle>> {
    let exe = HSTRING::from(std::env::current_exe()?.as_os_str());
    let args = HSTRING::from(args.iter().map(|a| quoted(a)).collect::<Vec<_>>().join(" "));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: visible as i32,
        ..Default::default()
    };
    match unsafe { ShellExecuteExW(&mut info) } {
        Ok(()) => Ok(Some(unsafe { OwnedHandle::from_raw_handle(info.hProcess.0) })),
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Quotes an argument the way Windows programs split them: backslashes only count before a quote.
fn quoted(arg: &str) -> String {
    let mut out = String::from('"');
    let mut slashes = 0;
    for c in arg.chars() {
        if c == '"' {
            out.extend(std::iter::repeat_n('\\', slashes + 1));
        }
        slashes = if c == '\\' { slashes + 1 } else { 0 };
        out.push(c);
    }
    out.extend(std::iter::repeat_n('\\', slashes));
    out + "\""
}

#[cfg(test)]
mod tests {
    #[test]
    fn quoting_and_aligned_reads() {
        assert_eq!(
            ["a b", r"C:\x\", r#"q"q"#, r#"\"z"#].map(super::quoted),
            [r#""a b""#, r#""C:\x\\""#, r#""q\"q""#, r#""\\\"z""#]
        );
        let path = std::env::temp_dir().join(format!("mftree-read-{}", std::process::id()));
        let data: Vec<u8> = (0..16384u32).map(|i| (i / 7) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        use std::os::windows::fs::OpenOptionsExt;
        let f = std::fs::OpenOptions::new().read(true).custom_flags(0x2000_0000).open(&path).unwrap();
        let mut b = super::PageBuf::new(8192);
        super::read_at(&f, 4096, &mut b).unwrap();
        assert_eq!(b[..], data[4096..12288]);
        assert!(super::read_at(&f, 12288, &mut b).is_err());
        let mut out = [0u8; 4096];
        assert!(super::ioctl(&f, 0x90073, &0u64.to_le_bytes(), &mut out).unwrap() >= 32);
        drop(f);
        std::fs::remove_file(path).unwrap();
    }
}
