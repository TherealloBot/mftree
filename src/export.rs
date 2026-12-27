//! CSV export.
use crate::{
    fmt,
    tree::{Node, Tree},
};
use std::io::{self, Write};

pub const HEADER: &str = "Path,Type,Size,Allocated,Modified,Files,Folders";

/// Writes `root` and everything below it that `keep` accepts, largest first within each folder.
/// Folders it rejects are still searched, down to `max_depth` levels.
/// Returns the number of rows.
pub fn write_csv(tree: &Tree, root: Node, max_depth: u32, keep: impl Fn(Node) -> bool, out: &mut dyn Write) -> io::Result<u64> {
    let mut out = io::BufWriter::with_capacity(1 << 20, out);
    write!(out, "{HEADER}\r\n")?;
    let mut path = tree.path(root);
    let mut todo: Vec<(Node, usize, u32)> = vec![(root, path.len(), 0)];
    let mut rows = 0;
    while let Some((node, base, depth)) = todo.pop() {
        path.truncate(base);
        if node != root {
            if !path.ends_with('\\') {
                path.push('\\');
            }
            path.push_str(tree.name(node));
        }
        if keep(node) {
            let dir = tree.is_dir(node);
            write!(
                out,
                "\"{}\",{},{},{},{},{},{}\r\n",
                path.replace('"', "\"\""),
                if dir { "folder" } else { "file" },
                tree.size(node),
                tree.alloc(node),
                fmt::date(tree.mtime(node)),
                if dir { tree.files(node) } else { 0 },
                if dir { tree.folders(node) } else { 0 },
            )?;
            rows += 1;
        }
        if depth < max_depth {
            todo.extend(tree.children_by_space(node).iter().rev().map(|n| (*n, path.len(), depth + 1)));
        }
    }
    out.flush()?;
    Ok(rows)
}
