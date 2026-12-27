#![windows_subsystem = "windows"]
mod ui;

/// Optional argument: a drive (`C:`) or folder to scan right away.
fn main() {
    ui::run(std::env::args().nth(1));
}
