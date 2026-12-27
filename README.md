# mftree

Shows what is using your disk. It reads the NTFS Master File Table directly, so a whole drive takes seconds. Windows only.

```sh
cargo build --release   # builds mftree.exe (window) and mftree-cli.exe (command line)
```

The MFT needs administrator rights and an NTFS drive. mftree asks for them when it opens. If you click No, it lists folders one by one instead, which is slower and misses protected folders. `mftree --no-uac` skips the question.

## Using it

- **Tree View**: folders, largest first. Click a column to sort. Arrow keys work.
- **File View**: the 1,000 largest files. `Ctrl+F` filters by name.
- **File types**: click one to highlight it in the treemap.
- **Treemap**: click a block to find it in the tree.
- **Export CSV**: saves everything. Right-click a folder to export just that. Excel opens at most 1,048,576 rows.
- **Right-click**: show in Explorer, copy the path or focus the treemap on a folder.
- `F5` rescans.

mftree never changes or deletes the files it scans.

## Command line and AI agents

`mftree-cli` prints one line of JSON, or CSV for `export`. It never asks for admin rights unless you pass `--elevate`, so it can't get stuck on a prompt.

```sh
mftree-cli summary C: --elevate                       # start here
mftree-cli tree C:\Users --depth 3 --min-size 1GB
mftree-cli files D: --ext iso --top 20
mftree-cli export D: --only files --min-size 100MB --out big.csv
```

Errors are JSON on stderr with a `hint`. Exit codes: 0 ok, 1 failed, 2 bad arguments. Run `mftree-cli --help` for everything else.

With `--elevate`, the elevated copy only sends results back. Files from `--out` are written with your normal rights.

## Code

| File | Job |
|---|---|
| `src/mft.rs` | Reads and decodes the MFT, skipping parts its bitmap marks unused |
| `src/walk.rs` | Folder scan used when the MFT isn't available |
| `src/tree.rs` | The scanned drive as flat arrays |
| `src/treemap.rs` | Squarified layout |
| `src/export.rs` | CSV |
| `src/elevate.rs` | Runs an elevated copy and reads its output |
| `src/bin/mftree-cli.rs` | The command line |
| `src/ui/` | The window, built with [GPUI](https://gpui.rs) |

Hard links: every name counts toward size, but disk space is counted once. The folder scan can't tell links apart, so it counts their space each time.
