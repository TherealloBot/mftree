#![windows_subsystem = "windows"]
mod ui;

/// Usage: `mftree [--no-uac] [drive or folder]`. A path is scanned right away.
fn main() {
    log_crashes();
    let (flags, paths): (Vec<_>, Vec<_>) = std::env::args().skip(1).partition(|a| a.starts_with("--"));
    let path = paths.first().map(|p| mftree::absolute(p));
    // Declining the prompt is fine: carry on with the slower folder scan.
    if !flags.iter().any(|f| f == "--no-uac") && !mftree::win::is_admin() && ui::restart_as_admin(path.as_deref()) {
        return;
    }
    ui::run(path);
}

/// There is no console to print to, so crashes go to `%LOCALAPPDATA%\mftree\crash.log`.
fn log_crashes() {
    std::panic::set_hook(Box::new(|info| {
        let Some(dir) = std::env::var_os("LOCALAPPDATA").map(|d| std::path::Path::new(&d).join("mftree")) else { return };
        _ = std::fs::create_dir_all(&dir);
        let trace = std::backtrace::Backtrace::force_capture();
        _ = std::fs::write(dir.join("crash.log"), format!("mftree {}\n{info}\n{trace}\n", env!("CARGO_PKG_VERSION")));
    }));
}
