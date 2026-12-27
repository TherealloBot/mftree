#![windows_subsystem = "windows"]
mod ui;

/// Usage: `mftree [--no-uac] [drive or folder]`. A path is scanned right away.
fn main() {
    let (flags, paths): (Vec<_>, Vec<_>) = std::env::args().skip(1).partition(|a| a.starts_with("--"));
    let path = paths.first().map(|p| mftree::absolute(p));
    // Declining the prompt is fine: carry on with the slower folder scan.
    if !flags.iter().any(|f| f == "--no-uac") && !mftree::win::is_admin() && ui::restart_as_admin(path.as_deref()) {
        return;
    }
    ui::run(path);
}
