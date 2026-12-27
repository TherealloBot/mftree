//! Runs this program elevated and streams its output back over a private pipe.
//! The elevated side only ever writes to that pipe, never to files.
use crate::win;
use std::{
    fs::{File, OpenOptions},
    hash::{BuildHasher, RandomState},
    io::{self, Read, Write},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    sync::atomic::{AtomicBool, Ordering::SeqCst},
};
use windows::{
    Win32::{
        Foundation::{ERROR_PIPE_CONNECTED, HANDLE},
        Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND},
        System::{
            Pipes::{ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_REJECT_REMOTE_CLIENTS},
            Threading::{GetProcessId, INFINITE, WaitForSingleObject},
        },
    },
    core::HSTRING,
};

const PREFIX: &str = r"\\.\pipe\mftree-";

/// Reruns this program elevated with `args` plus `--pipe=<name>`.
/// `read` gets whether the command succeeded, and its output.
/// Returns `None` if the UAC prompt was declined.
pub fn run<T>(mut args: Vec<String>, read: impl FnOnce(bool, &mut dyn Read) -> io::Result<T>) -> io::Result<Option<T>> {
    let token = |i: u32| RandomState::new().hash_one(i);
    let name = format!("{PREFIX}{:016x}{:016x}", token(1), token(2));
    let open = PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE;
    let pipe = unsafe { CreateNamedPipeW(&HSTRING::from(&name), open, PIPE_REJECT_REMOTE_CLIENTS, 1, 0, 1 << 16, 0, None) };
    if pipe.is_invalid() {
        return Err(io::Error::last_os_error());
    }
    let mut stream = unsafe { File::from_raw_handle(pipe.0) };
    args.push(format!("--pipe={name}"));
    let Some(process) = win::start_as_admin(&args, false)? else { return Ok(None) };

    let connected = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle()), INFINITE) };
            // It died before connecting, so connect ourselves to release the wait below.
            if !connected.load(SeqCst) {
                _ = OpenOptions::new().write(true).open(&name);
            }
        });
        let result = unsafe { ConnectNamedPipe(HANDLE(stream.as_raw_handle()), None) };
        connected.store(true, SeqCst);
        let ok = result.map_or_else(|e| e.code() == ERROR_PIPE_CONNECTED.to_hresult(), |()| true);
        let mut client = 0;
        _ = unsafe { GetNamedPipeClientProcessId(HANDLE(stream.as_raw_handle()), &mut client) };
        if !ok || client != unsafe { GetProcessId(HANDLE(process.as_raw_handle())) } {
            return Err(io::Error::other("the elevated process stopped before returning anything"));
        }
        let mut status = [0];
        stream.read_exact(&mut status)?;
        let result = read(status[0] == b'0', &mut stream);
        // The other side may still be writing. Closing our end lets it finish, and the scope with it.
        drop(stream);
        result
    })
    .map(Some)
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
