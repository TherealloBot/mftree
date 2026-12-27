# mftree

Shows what is using your disk. It reads the NTFS Master File Table directly, so a whole drive takes seconds. Windows only.

```sh
cargo run --release          # open the app
cargo run --release -- D:    # open and scan a drive or folder
cargo run --release --example bench -- C:   # scan without a window
```

The MFT needs administrator rights and an NTFS drive. Without them, mftree lists folders one by one, which is slower and misses protected folders.

## Using it

- **Tree View**: folders, largest first. Click a column to sort. Arrow keys work.
- **File View**: the 1,000 largest files. `Ctrl+F` filters by name.
- **File types**: click one to highlight it in the treemap.
- **Treemap**: click a block to find it in the tree.
- **Right-click**: show in Explorer, copy the path or focus the treemap on a folder.
- `F5` rescans.

mftree never changes or deletes files.

## Code

| File | Job |
|---|---|
| `src/mft.rs` | Reads and decodes the MFT, skipping parts its bitmap marks unused |
| `src/walk.rs` | Folder scan used when the MFT isn't available |
| `src/tree.rs` | The scanned drive as flat arrays |
| `src/treemap.rs` | Squarified layout |
| `src/ui/` | The window, built with [GPUI](https://gpui.rs) |

Hard links: every name counts toward size, but disk space is counted once. The folder scan can't tell links apart, so it counts their space each time.
