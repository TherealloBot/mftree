//! CSV export.
use crate::{
    fmt,
    tree::{Node, Tree},
    win,
};
use std::io::{self, Write};

pub const HEADER: &str = "Path,Type,Size,Allocated,Modified,Files,Folders";

/// Writes `root` and everything below it that `keep` accepts, largest first within each folder.
/// `keep` gets the depth below `root`; folders it rejects are still searched, down to `max_depth`.
/// Returns the number of rows.
pub fn write_csv(
    tree: &Tree,
    root: Node,
    max_depth: u32,
    keep: impl Fn(Node, u32) -> bool,
    out: &mut dyn Write,
) -> io::Result<u64> {
    let mut out = io::BufWriter::with_capacity(1 << 20, out);
    write!(out, "{HEADER}\r\n")?;
    let mut path = tree.path(root);
    let mut todo: Vec<(Node, usize, u32)> = vec![(root, path.len(), 0)];
    let (mut rows, mut kids) = (0, vec![]);
    while let Some((node, base, depth)) = todo.pop() {
        path.truncate(base);
        if node != root {
            if !path.ends_with('\\') {
                path.push('\\');
            }
            path.push_str(tree.name(node));
        }
        if keep(node, depth) {
            let dir = tree.is_dir(node);
            write!(
                out,
                "\"{}\",{},{},{},{},{},{}\r\n",
                path.replace('"', "\"\""),
                if dir { "folder" } else { "file" },
                tree.size(node),
                tree.alloc(node),
                fmt::date(win::local_time(tree.mtime(node))),
                if dir { tree.files(node) } else { 0 },
                if dir { tree.folders(node) } else { 0 },
            )?;
            rows += 1;
        }
        if depth < max_depth {
            kids.clear();
            kids.extend_from_slice(tree.children(node));
            kids.sort_unstable_by_key(|n| tree.alloc(*n)); // popped from the end, so largest first
            todo.extend(kids.iter().map(|n| (*n, path.len(), depth + 1)));
        }
    }
    out.flush()?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{Link, Raw};

    #[test]
    fn rows_paths_and_quoting() {
        // C:\ > [a > [x"y.txt 5], big.bin 9]
        let names = "ax\"y.txtbig.bin";
        let link = |id, parent, name, len| Link { id, parent, name, len };
        let t = Tree::build(Raw {
            parts: vec![(vec![link(1, 0, 0, 1), link(2, 1, 1, 7), link(3, 0, 8, 7)], names.into())],
            size: vec![0, 0, 5, 9],
            alloc: vec![0, 0, 5, 9],
            mtime: vec![0; 4],
            flags: vec![3, 3, 1, 1],
            root_id: 0,
            root_name: "C:".into(),
            skipped: 0,
        });
        let csv = |depth, files_only: bool| {
            let mut v = vec![];
            let n = write_csv(&t, 0, depth, |n, _| !(files_only && t.is_dir(n)), &mut v).unwrap();
            let s = String::from_utf8(v).unwrap();
            assert_eq!(s.lines().count() as u64, n + 1);
            s
        };
        let all = csv(u32::MAX, false);
        let lines: Vec<_> = all.split("\r\n").collect();
        assert_eq!(lines[1], "\"C:\\\",folder,14,14,,2,1");
        assert_eq!(lines[2], "\"C:\\big.bin\",file,9,9,,0,0");
        assert_eq!(lines[3], "\"C:\\a\",folder,5,5,,1,0");
        assert_eq!(lines[4], "\"C:\\a\\x\"\"y.txt\",file,5,5,,0,0");
        assert_eq!(csv(1, false).lines().count(), 4);
        assert_eq!(csv(u32::MAX, true).lines().count(), 3);
    }
}
