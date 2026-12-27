//! `cargo run --release --example bench -- C:`
use mftree::Progress;
use std::time::Instant;

fn main() {
    std::env::args().skip(1).for_each(|path| bench(&path));
}

/// Scans without a window and prints the totals.
fn bench(path: &str) {
    let start = Instant::now();
    match mftree::scan(path, &Progress::default()) {
        Ok((t, method)) => {
            let r = t.root();
            println!(
                "{path} {method:?} {} ms: size={} alloc={} files={} folders={} skipped={}",
                start.elapsed().as_millis(),
                t.size(r),
                t.alloc(r),
                t.files(r),
                t.folders(r),
                t.skipped
            );
        }
        Err(e) => eprintln!("{path}: {e}"),
    }
}
