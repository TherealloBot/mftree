# mftree

Shows what is using your disk. It reads the NTFS Master File Table directly, so a whole drive takes seconds. Windows only.

```sh
cargo build --release   # builds mftree.exe (window) and mftree-cli.exe (command line)
```

The MFT needs administrator rights and an NTFS drive. mftree asks for them when it opens. If you click No, it lists folders one by one instead, which is slower and misses protected folders. `mftree --no-uac` skips the question.

## Using it

- **Tree View**: folders, largest first. Click a column to sort. Start typing a name to jump to it. Arrow keys work.
- **Search** (`Ctrl+F`): finds files and folders by name, in File View. Double-click a result to see it in the tree.
- **Filter**: hides everything else, in the tree, treemap and totals. Press Enter or Apply.
- **File View**: the 1,000 largest files, or search results.
- **Selecting**: `Ctrl` and `Shift` select several items. The status bar adds them up.
- **File types**: click one to highlight it in the treemap.
- **Treemap**: folders are cards and files are tiles, sized by disk space. Click one to find it in the tree. The smallest items are grouped in grey.
- **Export CSV**: saves what is shown. Right-click a folder to export just that. Excel opens at most 1,048,576 rows.
- **Right-click**: show in Explorer, copy paths, or open the Windows menu. `Shift`+right-click opens the Windows menu directly.
- `F5` rescans.

mftree itself never changes your files, but the Windows menu can: it has Delete, and everything else Explorer offers. While mftree runs as administrator, programs opened from that menu do too.

## Filters

Search, Filter and the command line share WizTree's filter language:

| Filter | Matches |
|---|---|
| `report 2024` | names containing both words |
| `*.mp4\|*.mkv` | either pattern |
| `!temp` | names without "temp" |
| `"my file"` | text with spaces |
| `\Users\` | a `\` matches the full path |
| `/^img\d+/` | regular expression |
| `>100m` `<=2.5g` `a>1g` | size, or allocated size with `a` |
| `>2026/01/31` `<today-30` `>now-2h` | modified date or time |
| `namelen>100` `pathlen>250` | length in characters |
| `=folder` `=file` | only folders or files |

WizTree's duplicate filters (`=dup`, `dupsize`) are not supported.

## Command line and AI agents

`mftree-cli` prints one line of JSON, or CSV for `export`. It never asks for admin rights unless you pass `--elevate`, so it can't get stuck on a prompt.

```sh
mftree-cli summary C: --elevate                       # start here
mftree-cli tree C:\Users --depth 3 --min-size 1GB
mftree-cli files D: --filter "*.iso|*.vhdx >1g" --top 20
mftree-cli summary C:\Users --exclude "node_modules|.git"
mftree-cli export D: --only files --min-size 100MB --out big.csv
```

Errors are JSON on stderr with a `hint`. Exit codes: 0 ok, 1 failed, 2 bad arguments. Run `mftree-cli --help` for everything else.

With `--elevate`, the elevated copy only sends results back. Files from `--out` are written with your normal rights.

## Code

| File | Job |
|---|---|
| `src/lib.rs` | `scan`: picks the MFT or the folder scan |
| `src/mft.rs` | Reads and decodes the MFT, skipping parts its bitmap marks unused |
| `src/walk.rs` | Folder scan used when the MFT isn't available |
| `src/tree.rs` | The scanned drive as flat arrays |
| `src/filter.rs` | The filter language |
| `src/treemap.rs` | Treemap layout |
| `src/export.rs` | CSV |
| `src/win.rs`, `src/shellmenu.rs` | Windows: drives, raw reads, admin rights, right-click menu |
| `src/elevate.rs` | Runs an elevated copy and reads its output |
| `src/bin/mftree-cli.rs` | The command line |
| `src/ui/browser.rs` | Everything tied to the tree on screen: rows, selection, scrolling |
| `src/ui/` | The rest of the window, built with [GPUI](https://gpui.rs) |

Hard links: every name counts toward size, but disk space is counted once. The folder scan can't tell links apart, so it counts their space each time.
