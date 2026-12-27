//! Runs this program elevated and streams its output back over a private pipe.
//! The elevated side only ever writes to that pipe, never to files.
use crate::win::{self, Raw, wide};
use std::{
    fs::{File, OpenOptions},
    hash::{BuildHasher, RandomState},
    io::{self, Read, Write},
    os::windows::{fs::OpenOptionsExt, io::FromRawHandle},
    ptr::null_mut,
    sync::atomic::{AtomicBool, Ordering::SeqCst},
};

const PREFIX: &str = r"\\.\pipe\mftree-";

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateNamedPipeW(name: *const u16, open: u32, mode: u32, max: u32, out: u32, inp: u32, timeout: u32, sa: Raw) -> Raw;
    fn ConnectNamedPipe(h: Raw, ov: Raw) -> i32;
    fn GetNamedPipeClientProcessId(h: Raw, pid: *mut u32) -> i32;
    fn GetProcessId(h: Raw) -> u32;
    fn WaitForSingleObject(h: Raw, ms: u32) -> u32;
    fn CloseHandle(h: Raw) -> i32;
}

/// Reruns this program elevated with `args` plus `--pipe <name>`.
/// `read` gets whether the command succeeded, and its output.
/// Returns `None` if the UAC prompt was declined.
pub fn run<T>(args: &[String], read: impl FnOnce(bool, &mut dyn Read) -> io::Result<T>) -> io::Result<Option<T>> {
    let token = |i: u32| RandomState::new().hash_one(i);
    let name = format!("{PREFIX}{:016x}{:016x}", token(1), token(2));
    // Inbound, first instance only; byte mode, local clients only.
    let pipe = unsafe { CreateNamedPipeW(wide(&name).as_ptr(), 0x8_0001, 8, 1, 0, 1 << 16, 0, null_mut()) };
    if pipe as isize == -1 {
        return Err(io::Error::last_os_error());
    }
    let mut stream = unsafe { File::from_raw_handle(pipe) };
    let args: Vec<String> = args.iter().cloned().chain(["--pipe".into(), name.clone()]).collect();
    let Some(process) = win::start_as_admin(&win::join_args(&args), false)? else { return Ok(None) };

    let (connected, child) = (AtomicBool::new(false), process as usize);
    let result = std::thread::scope(|s| {
        s.spawn(|| {
            unsafe { WaitForSingleObject(child as Raw, u32::MAX) };
            // If it died before connecting, connect ourselves to release the wait below.
            if !connected.load(SeqCst) {
                _ = OpenOptions::new().write(true).open(&name);
            }
        });
        let ok = unsafe { ConnectNamedPipe(pipe, null_mut()) } != 0;
        let already = !ok && io::Error::last_os_error().raw_os_error() == Some(535);
        connected.store(true, SeqCst);
        let mut pid = 0;
        unsafe { GetNamedPipeClientProcessId(pipe, &mut pid) };
        if !(ok || already) || pid != unsafe { GetProcessId(child as Raw) } {
            return Err(io::Error::other("the elevated process stopped before returning anything"));
        }
        let mut status = [0];
        stream.read_exact(&mut status)?;
        let result = read(status[0] == b'0', &mut stream);
        drop(stream); // unblocks the child if we stopped early
        result
    });
    unsafe { CloseHandle(process) };
    result.map(Some)
}

/// The elevated side's end of the pipe.
pub fn connect(name: &str, ok: bool) -> io::Result<File> {
    if !name.starts_with(PREFIX) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // SECURITY_ANONYMOUS: whoever holds the other end cannot borrow our rights.
    let mut f = OpenOptions::new().write(true).security_qos_flags(0).open(name)?;
    f.write_all(if ok { b"0" } else { b"1" })?;
    Ok(f)
}
