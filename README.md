# mftree

Shows what is using your disk. It reads the NTFS Master File Table directly, so a whole drive takes seconds. Windows only.

```sh
cargo build --release   # mftree.exe (window) and mftree-cli.exe (command line)
```

Reading the MFT needs administrator rights. Without them, mftree scans folder by folder, which is slower and misses protected folders. `mftree --no-uac` skips the prompt.

mftree never changes your files itself, but its right-click **Windows menu** can: it includes Delete, and runs as administrator if mftree does.

## Filters

Search, Filter and the command line use WizTree's filter syntax:

| Filter | Matches |
|---|---|
| `report 2024` | names containing both words |
| `*.mp4\|*.mkv` | either pattern |
| `!temp` | names without "temp" |
| `"my file"` | text with spaces |
| `\Users\` | full path |
| `/^img\d+/` | regular expression |
| `>100m` `a>1g` | size, allocated size |
| `>2026/01/31` `<today-30` | modified date |
| `namelen>100` `pathlen>250` | length in characters |
| `=folder` `=file` | only folders or files |

## Command line

Prints JSON, or CSV for `export`. It only asks for administrator rights with `--elevate`.

```sh
mftree-cli summary C: --elevate
mftree-cli tree C:\Users --depth 3 --min-size 1GB
mftree-cli files D: --filter "*.iso|*.vhdx >1g" --top 20
mftree-cli export D: --only files --min-size 100MB --out big.csv
```

See `mftree-cli --help` for the rest.
