//! Command line for scripts and AI agents: JSON out, no prompts unless asked, never changes scanned files.
use mftree::{
    Method, Progress, Scan, absolute, elevate, export,
    filter::{self, Filter},
    fmt, scan,
    tree::{Node, ROOT, Tree},
    win::{self, Drive},
};
use serde_json::{Value, json};
use std::{
    fs::OpenOptions,
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

const HELP: &str = r#"mftree-cli - find what is using disk space. Read-only.

USAGE
  mftree-cli drives                  drives with total and free space
  mftree-cli summary <path>          start here: totals, largest folders, files and types
  mftree-cli tree <path>             nested folder sizes
  mftree-cli files <path>            largest files
  mftree-cli export <path>           every file and folder as CSV

<path> is a drive (C:) or a folder.

OPTIONS
  --top N          items per list (summary 15, tree 10 per folder, files 50)
  --depth N        levels below <path> (tree 2, export unlimited)
  --min-size SIZE  skip items using less disk space, e.g. 500MB, 1.5GB
  --filter TEXT    only what matches (see FILTERS)
  --exclude TEXT   leave out what matches, including everything in matching folders
  --ext EXT        only this file extension, e.g. log (files, export)
  --only KIND      files or folders (export)
  --out FILE       write CSV to FILE instead of stdout (export)
  --force          let --out replace an existing file
  --elevate        ask for admin rights with a UAC prompt. A person must click Yes.
                   Fast MFT scan of whole NTFS drives; if declined, continues without.

FILTERS
  report 2024         names containing both words      *.mp4|*.mkv   either pattern
  !temp               names without "temp"             "two words"   text with a space
  \Users\             a \ matches the full path       /^img\d+/    regular expression
  >100m  <=2g  a>1g   size, or allocated size          =folder =file
  >2026/01/31  <today-365  >now-2h                     modified date or time
  namelen>100  pathlen>250                             length in characters
  Quote the whole filter in your shell. summary and tree filter first, then add up.

OUTPUT
  One line of JSON on stdout (CSV for export). Errors are JSON on stderr with a "hint".
  size = file length, allocated = real disk use; both in bytes. Lists are sorted by allocated.
  Read "warnings": without admin rights some folders cannot be read, so totals can be low.

EXIT CODES
  0 ok, 1 failed, 2 bad arguments

EXAMPLES
  mftree-cli summary C: --elevate
  mftree-cli tree C:\Users --depth 3 --min-size 1GB
  mftree-cli files D: --filter "*.iso|*.vhdx >1g" --top 20
  mftree-cli summary C:\Users --exclude "node_modules|.git"
  mftree-cli export D: --only files --min-size 100MB --out big.csv
"#;

struct Fail {
    code: u8,
    error: String,
    hint: String,
}

impl Fail {
    fn json(&self) -> Value {
        let mut v = json!({"error": self.error});
        if !self.hint.is_empty() {
            v["hint"] = self.hint.as_str().into();
        }
        v
    }
}

fn usage(error: impl Into<String>, hint: impl Into<String>) -> Fail {
    Fail { code: 2, error: error.into(), hint: hint.into() }
}

fn failed(error: impl ToString, hint: impl Into<String>) -> Fail {
    Fail { code: 1, error: error.to_string(), hint: hint.into() }
}

const SEE_HELP: &str = "run mftree-cli --help";

#[derive(Clone, Copy, PartialEq)]
enum Command {
    Drives,
    Summary,
    Tree,
    Files,
    Export,
}

impl Command {
    /// The command with this name, and the options it understands.
    fn find(name: &str) -> Option<(Self, &'static [&'static str])> {
        Some(match name {
            "drives" => (Self::Drives, &[]),
            "summary" => (Self::Summary, &["top", "min-size", "filter", "exclude"]),
            "tree" => (Self::Tree, &["top", "depth", "min-size", "filter", "exclude"]),
            "files" => (Self::Files, &["top", "min-size", "filter", "exclude", "ext"]),
            "export" => (Self::Export, &["depth", "min-size", "filter", "exclude", "ext", "only", "out", "force"]),
            _ => return None,
        })
    }
}

struct Opts {
    command: Command,
    path: String,
    top: Option<usize>,
    depth: Option<u32>,
    min: u64,
    filter: Filter,
    exclude: Filter,
    ext: Option<String>,
    only_folders: Option<bool>,
    out: Option<String>,
    force: bool,
    elevate: bool,
    /// Set on the elevated copy of ourselves.
    pipe: Option<String>,
    /// The same query for an elevated copy, which has another current folder and must not write files.
    query: Vec<String>,
}

fn parse(args: &[String]) -> Result<Opts, Fail> {
    let (mut plain, mut given) = (vec![], vec![]);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let Some(option) = arg.strip_prefix("--") else {
            plain.push(arg.as_str());
            continue;
        };
        given.push(match option.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None if matches!(option, "force" | "elevate") => (option, Some("")),
            None => (option, it.next().map(String::as_str)),
        });
    }
    let mut plain = plain.into_iter();
    let name = plain.next().unwrap_or_default();
    let (command, allowed) = Command::find(name).ok_or_else(|| {
        let hint = "commands: drives, summary, tree, files, export. For a path, use: mftree-cli summary <path>";
        usage(format!("unknown command {name}"), hint)
    })?;
    let mut o = Opts {
        command,
        path: String::new(),
        top: None,
        depth: None,
        min: 0,
        filter: Filter::default(),
        exclude: Filter::default(),
        ext: None,
        only_folders: None,
        out: None,
        force: false,
        elevate: false,
        pipe: None,
        query: vec![name.into()],
    };
    for (option, value) in given {
        let text = || value.ok_or_else(|| usage(format!("--{option} needs a value"), ""));
        let number = || {
            let v = text()?;
            v.parse::<u32>().map_err(|_| usage(format!("--{option} needs a whole number, got {v}"), ""))
        };
        let filter = || Filter::new(text()?).map_err(|e| usage(e, format!("{SEE_HELP} and read FILTERS")));
        match option {
            "top" => o.top = Some(number()? as usize),
            "depth" => o.depth = Some(number()?),
            "min-size" => {
                let v = text()?;
                o.min = filter::size(v).ok_or_else(|| usage(format!("bad size {v}"), "use a form like 500MB or 1.5GB"))?
            }
            "filter" => o.filter = filter()?,
            "exclude" => o.exclude = filter()?,
            "ext" => o.ext = Some(text()?.trim_start_matches(['*', '.']).to_ascii_lowercase()),
            "only" => {
                o.only_folders = Some(match text()? {
                    "files" => false,
                    "folders" => true,
                    other => return Err(usage(format!("bad --only {other}"), "use files or folders")),
                })
            }
            "out" => o.out = Some(absolute(text()?)),
            "force" => o.force = true,
            "elevate" => o.elevate = true,
            "pipe" => o.pipe = Some(text()?.into()),
            _ => return Err(usage(format!("unknown option --{option}"), SEE_HELP)),
        }
        if matches!(option, "elevate" | "pipe") {
            continue;
        }
        if !allowed.contains(&option) {
            // Ignoring it would make the caller trust unfiltered results.
            return Err(usage(format!("--{option} does not work with {name}"), SEE_HELP));
        }
        if !matches!(option, "out" | "force") {
            o.query.push(format!("--{option}={}", text()?));
        }
    }
    if command != Command::Drives {
        let path = plain.next().ok_or_else(|| usage(format!("{name} needs a path"), "for example C: or C:\\Users"))?;
        o.path = absolute(path);
        o.query.push(o.path.clone());
    }
    match plain.next() {
        Some(extra) => Err(usage(format!("unexpected argument {extra}"), "quote paths that contain spaces")),
        None => Ok(o),
    }
}

enum Output {
    Json(Value),
    Csv(Box<Tree>),
}

impl Opts {
    /// Summaries and trees need whole folders to add up, so they filter the tree itself. Lists filter
    /// their items.
    fn filters_tree(&self) -> bool {
        matches!(self.command, Command::Summary | Command::Tree)
    }

    fn lists(&self, t: &Tree, n: Node) -> bool {
        t.alloc(n) >= self.min
            && self.only_folders.is_none_or(|folders| t.is_dir(n) == folders)
            && self.ext.as_ref().is_none_or(|e| t.ext(n).is_some_and(|rank| t.ext_stats()[rank as usize].name == *e))
            && (self.filters_tree() || self.filter.matches(t, n))
    }

    fn find(&self, declined: bool) -> Result<Output, Fail> {
        if self.command == Command::Drives {
            let drives: Vec<_> = Drive::all().iter().map(drive_json).collect();
            return Ok(Output::Json(json!({"admin": win::is_admin(), "drives": drives})));
        }
        let mut scan = scan(&self.path, &Progress::default()).map_err(|e| {
            failed(format!("could not scan {}: {e}", self.path), "check that the path is an existing folder or drive")
        })?;
        let everything = Filter::default();
        let include = if self.filters_tree() { &self.filter } else { &everything };
        if !(include.is_empty() && self.exclude.is_empty()) {
            scan.tree = scan.tree.filtered(include, &self.exclude);
        }
        Ok(match self.command {
            Command::Export => Output::Csv(Box::new(scan.tree)),
            _ => Output::Json(self.report(&scan, declined)),
        })
    }

    fn write(&self, output: &Output, out: &mut dyn Write) -> io::Result<()> {
        match output {
            Output::Json(v) => writeln!(out, "{v}"),
            Output::Csv(t) => export::write_csv(t, ROOT, self.depth.unwrap_or(u32::MAX), |n| self.lists(t, n), out).map(|_| ()),
        }
    }

    /// Sends what `fill` writes to stdout or `--out`. A failed export leaves no partial file behind.
    fn deliver(&self, fill: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> Result<(), Fail> {
        let Some(path) = &self.out else {
            return match fill(&mut io::stdout().lock()) {
                Err(e) if e.kind() != io::ErrorKind::BrokenPipe => Err(failed(e, "")),
                _ => Ok(()),
            };
        };
        let file = OpenOptions::new().write(true).create_new(!self.force).create(true).truncate(true).open(path);
        let file = file.map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => exists(path),
            _ => failed(format!("could not create {path}: {e}"), ""),
        })?;
        let mut out = Counted { to: file, bytes: 0, lines: 0 };
        if let Err(e) = fill(&mut out) {
            drop(out);
            _ = std::fs::remove_file(path);
            return Err(failed(format!("export failed: {e}"), ""));
        }
        println!("{}", json!({"file": path, "rows": out.lines.saturating_sub(1), "bytes": out.bytes, "columns": export::HEADER}));
        Ok(())
    }

    fn run(self) -> Result<(), Fail> {
        if let Some(pipe) = &self.pipe {
            return self.run_piped(pipe).map_err(|e| failed(e, ""));
        }
        // Before a long scan or a prompt, not after.
        if let Some(path) = self.out.as_ref().filter(|p| !self.force && Path::new(p).exists()) {
            return Err(exists(path));
        }
        let ask = self.elevate && !win::is_admin() && self.command != Command::Drives;
        if ask {
            let done = elevate::run(self.query.clone(), |ok, from| {
                if ok {
                    return Ok(self.deliver(|to| io::copy(from, to).map(|_| ())));
                }
                let v: Value = serde_json::from_reader(from)?;
                let get = |k: &str| v[k].as_str().unwrap_or_default().to_string();
                Ok(Err(failed(get("error"), get("hint"))))
            });
            match done {
                Ok(Some(result)) => return result,
                Ok(None) => {}
                Err(e) => return Err(failed(format!("elevated scan failed: {e}"), "try again without --elevate")),
            }
        }
        let output = self.find(ask)?;
        self.deliver(|to| self.write(&output, to))
    }

    /// The elevated copy: everything, including errors, goes to the pipe.
    fn run_piped(&self, pipe: &str) -> io::Result<()> {
        match self.find(false) {
            Ok(output) => self.write(&output, &mut elevate::connect(pipe, true)?),
            Err(f) => write!(elevate::connect(pipe, false)?, "{}", f.json()),
        }
    }

    fn report(&self, scan: &Scan, declined: bool) -> Value {
        let t = &scan.tree;
        let top = |default| self.top.unwrap_or(default);
        let largest = |max, wanted: &dyn Fn(Node) -> bool| -> Value {
            t.largest(max, |n| t.alloc(n), |n| wanted(n) && self.lists(t, n)).into_iter().map(|n| item(t, n)).collect()
        };
        let files = |max| largest(max, &|n| !t.is_dir(n));
        let mut v = json!({
            "path": t.path(ROOT),
            "scan": {
                "method": if scan.method == Method::Mft { "mft" } else { "folders" },
                "seconds": (scan.took.as_secs_f64() * 100.0).round() / 100.0,
            },
            "warnings": warnings(scan, declined),
            "total": {
                "allocated": t.alloc(ROOT), "human": fmt::bytes(t.alloc(ROOT)), "size": t.size(ROOT),
                "files": t.files(ROOT), "folders": t.folders(ROOT),
            },
        });
        match self.command {
            Command::Summary => {
                if let Some(d) = Drive::at(&self.path) {
                    v["drive"] = drive_json(&d);
                }
                v["largest_folders"] = largest(top(15), &|n| is_hotspot(t, n));
                v["largest_files"] = files(top(15));
                v["file_types"] = t
                    .ext_stats()
                    .iter()
                    .filter(|e| e.alloc >= self.min)
                    .take(top(15))
                    .map(|e| json!({"ext": e.name, "allocated": e.alloc, "human": fmt::bytes(e.alloc), "files": e.files}))
                    .collect();
            }
            Command::Tree => v["tree"] = branch(t, ROOT, self.depth.unwrap_or(2), top(10), self.min),
            _ => v["files"] = files(top(50)),
        }
        v
    }
}

fn warnings(scan: &Scan, declined: bool) -> Vec<String> {
    let mut w = vec![];
    if declined {
        w.push("Admin rights were declined, so this used the slower folder scan.".into());
    }
    match scan.method {
        Method::Mft if scan.skipped > 0 => {
            w.push(format!("{} records changed during the scan and were skipped.", scan.skipped));
        }
        Method::Mft => {}
        Method::Folders => {
            if scan.skipped > 0 {
                let fix = if win::is_admin() { "" } else { " Add --elevate to include them (needs a person to approve)." };
                w.push(format!("{} folders could not be read, so totals are low.{fix}", scan.skipped));
            }
            w.push("Files with several hard links are counted once per link in allocated.".into());
        }
    }
    w
}

fn item(t: &Tree, n: Node) -> Value {
    let mut v = json!({"path": t.path(n), "allocated": t.alloc(n), "human": fmt::bytes(t.alloc(n)), "size": t.size(n)});
    if t.is_dir(n) {
        v["files"] = t.files(n).into();
    } else {
        v["modified"] = fmt::date(t.mtime(n)).into();
    }
    v
}

/// A folder that is not just a wrapper: no single subfolder holds over 80% of it.
fn is_hotspot(t: &Tree, n: Node) -> bool {
    n != ROOT && t.is_dir(n) && !t.children(n).iter().any(|c| t.is_dir(*c) && t.alloc(*c) as f64 > t.alloc(n) as f64 * 0.8)
}

fn branch(t: &Tree, n: Node, depth: u32, top: usize, min: u64) -> Value {
    let mut v = json!({"name": t.name(n), "allocated": t.alloc(n), "human": fmt::bytes(t.alloc(n))});
    if t.is_dir(n) {
        v["files"] = t.files(n).into();
    }
    if depth == 0 || t.children(n).is_empty() {
        return v;
    }
    let kids = t.children_by_space(n);
    let shown = kids.iter().take(top).take_while(|c| t.alloc(**c) >= min).count();
    v["children"] = kids[..shown].iter().map(|c| branch(t, *c, depth - 1, top, min)).collect();
    if shown < kids.len() {
        let rest: u64 = kids[shown..].iter().map(|c| t.alloc(*c)).sum();
        v["omitted"] = json!({"items": kids.len() - shown, "allocated": rest, "human": fmt::bytes(rest)});
    }
    v
}

fn drive_json(d: &Drive) -> Value {
    json!({
        "drive": d.path(), "label": d.label, "ntfs": d.ntfs, "total": d.total,
        "used": d.used(), "free": d.free, "human_free": fmt::bytes(d.free),
    })
}

/// Counts what passes through, for the report after `--out`.
struct Counted<W> {
    to: W,
    bytes: u64,
    lines: u64,
}

impl<W: Write> Write for Counted<W> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let n = self.to.write(b)?;
        self.bytes += n as u64;
        self.lines += b[..n].iter().filter(|c| **c == b'\n').count() as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.to.flush()
    }
}

fn exists(path: &str) -> Fail {
    failed(format!("{path} already exists"), "choose another name or add --force")
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| matches!(a.as_str(), "--help" | "-h" | "help")) {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    if args == ["--version"] {
        println!("mftree-cli {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    match parse(&args).and_then(Opts::run) {
        Ok(()) => ExitCode::SUCCESS,
        Err(f) => {
            eprintln!("{}", f.json());
            ExitCode::from(f.code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevated_copy_gets_the_same_query_but_no_file() {
        let args = "export C: --depth 3 --filter a|b --exclude c --only files --out x.csv --force --elevate";
        let o = parse(&args.split(' ').map(String::from).collect::<Vec<_>>()).ok().unwrap();
        assert_eq!(o.query, ["export", "--depth=3", "--filter=a|b", "--exclude=c", "--only=files", "C:"]);
        let again = parse(&o.query).ok().unwrap();
        assert!(again.path == "C:" && again.depth == Some(3) && again.out.is_none() && !again.filter.is_empty());
    }
}
