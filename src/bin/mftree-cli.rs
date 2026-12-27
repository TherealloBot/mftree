//! Command line for scripts and AI agents: JSON out, no prompts unless asked, never changes scanned files.
use mftree::{
    Method, Progress, absolute, elevate, export,
    filter::{self, Filter},
    fmt, scan,
    tree::{Node, Tree},
    win,
};
use serde_json::{Value, json};
use std::{
    fs::{File, OpenOptions},
    io::{self, Write},
    process::ExitCode,
    time::Instant,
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

fn usage(error: impl Into<String>, hint: impl Into<String>) -> Fail {
    Fail { code: 2, error: error.into(), hint: hint.into() }
}

fn failed(error: impl ToString, hint: impl Into<String>) -> Fail {
    Fail { code: 1, error: error.to_string(), hint: hint.into() }
}

#[derive(Default, Debug)]
struct Opts {
    command: String,
    path: String,
    top: Option<usize>,
    depth: Option<u32>,
    min: u64,
    filter: Option<String>,
    exclude: Option<String>,
    ext: Option<String>,
    only: Option<String>,
    out: Option<String>,
    force: bool,
    elevate: bool,
    /// Set on the elevated copy of ourselves.
    pipe: Option<String>,
}

fn checked(text: String) -> Result<String, Fail> {
    Filter::new(&text).map_err(|e| usage(e, "run mftree-cli --help and read FILTERS"))?;
    Ok(text)
}

fn parse(args: &[String]) -> Result<Opts, Fail> {
    let mut o = Opts::default();
    let mut plain = vec![];
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let Some(flag) = arg.strip_prefix("--") else {
            plain.push(arg.clone());
            continue;
        };
        let (flag, inline) = flag.split_once('=').map_or((flag, None), |(f, v)| (f, Some(v.to_string())));
        let mut value =
            || inline.clone().or_else(|| it.next().cloned()).ok_or_else(|| usage(format!("--{flag} needs a value"), ""));
        let number = |v: String| v.parse::<u32>().map_err(|_| usage(format!("--{flag} needs a whole number, got {v}"), ""));
        match flag {
            "top" => o.top = Some(number(value()?)? as usize),
            "depth" => o.depth = Some(number(value()?)?),
            "min-size" => {
                let v = value()?;
                o.min = filter::size(&v).ok_or_else(|| usage(format!("bad size {v}"), "use a form like 500MB or 1.5GB"))?;
            }
            "filter" => o.filter = Some(checked(value()?)?),
            "exclude" => o.exclude = Some(checked(value()?)?),
            "ext" => o.ext = Some(value()?.trim_start_matches(['*', '.']).to_ascii_lowercase()),
            "only" => {
                let v = value()?;
                if v != "files" && v != "folders" {
                    return Err(usage(format!("bad --only {v}"), "use files or folders"));
                }
                o.only = Some(v);
            }
            "out" => o.out = Some(value()?),
            "pipe" => o.pipe = Some(value()?),
            "force" => o.force = true,
            "elevate" => o.elevate = true,
            _ => return Err(usage(format!("unknown option --{flag}"), "run mftree-cli --help")),
        }
    }
    let mut plain = plain.into_iter();
    o.command = plain.next().unwrap_or_default();
    if !matches!(o.command.as_str(), "drives" | "summary" | "tree" | "files" | "export") {
        let hint = "commands: drives, summary, tree, files, export. For a path, use: mftree-cli summary <path>";
        return Err(usage(format!("unknown command {}", o.command), hint));
    }
    // Say so instead of ignoring an option, or the caller would trust unfiltered results.
    let allowed: &[&str] = match o.command.as_str() {
        "drives" => &[],
        "summary" => &["top", "min-size", "filter", "exclude"],
        "tree" => &["top", "depth", "min-size", "filter", "exclude"],
        "files" => &["top", "min-size", "filter", "exclude", "ext"],
        _ => &["depth", "min-size", "filter", "exclude", "ext", "only", "out", "force"],
    };
    let used = [
        ("top", o.top.is_some()),
        ("depth", o.depth.is_some()),
        ("min-size", o.min > 0),
        ("filter", o.filter.is_some()),
        ("exclude", o.exclude.is_some()),
        ("ext", o.ext.is_some()),
        ("only", o.only.is_some()),
        ("out", o.out.is_some()),
        ("force", o.force),
    ];
    if let Some((flag, _)) = used.iter().find(|(f, on)| *on && !allowed.contains(f)) {
        return Err(usage(format!("--{flag} does not work with {}", o.command), "run mftree-cli --help"));
    }
    if o.command != "drives" {
        let path = plain.next().ok_or_else(|| usage(format!("{} needs a path", o.command), "for example C: or C:\\Users"))?;
        o.path = absolute(&path);
    }
    match plain.next() {
        Some(extra) => Err(usage(format!("unexpected argument {extra}"), "quote paths that contain spaces")),
        None => Ok(o),
    }
}

/// What a command produced.
enum Output {
    Json(Value),
    Csv(Box<Tree>),
}

/// Already checked while reading the arguments.
fn parsed(text: &Option<String>) -> Filter {
    Filter::new(text.as_deref().unwrap_or_default()).unwrap_or_default()
}

struct Matcher<'a> {
    tree: &'a Tree,
    opts: &'a Opts,
    ext: Option<Option<u32>>,
    filter: Filter,
}

impl<'a> Matcher<'a> {
    fn new(tree: &'a Tree, opts: &'a Opts) -> Self {
        let ext = opts.ext.as_ref().map(|e| tree.ext_stats().iter().position(|s| s.name == *e).map(|i| i as u32));
        Self { tree, opts, ext, filter: parsed(&opts.filter) }
    }

    fn matches(&self, n: Node) -> bool {
        let t = self.tree;
        t.alloc(n) >= self.opts.min
            && self.ext.is_none_or(|e| e.is_some() && t.ext(n) == e)
            && self.opts.only.as_ref().is_none_or(|k| t.is_dir(n) == (k == "folders"))
            && (!t.is_dir(n) || self.filter.is_empty() || self.filter.wants_folders())
            && self.filter.matches(t, n)
    }
}

fn item(t: &Tree, n: Node) -> Value {
    let mut v = json!({"path": t.path(n), "allocated": t.alloc(n), "human": fmt::bytes(t.alloc(n)), "size": t.size(n)});
    if t.is_dir(n) {
        v["files"] = t.files(n).into();
    } else {
        v["modified"] = fmt::date(win::local_time(t.mtime(n))).into();
    }
    v
}

/// A folder that is not just a wrapper: no single subfolder holds over 80% of it.
fn is_hotspot(t: &Tree, n: Node) -> bool {
    n != 0 && t.is_dir(n) && !t.children(n).iter().any(|c| t.is_dir(*c) && t.alloc(*c) as f64 > t.alloc(n) as f64 * 0.8)
}

fn branch(t: &Tree, n: Node, depth: u32, top: usize, min: u64) -> Value {
    let mut v = json!({"name": t.name(n), "allocated": t.alloc(n), "human": fmt::bytes(t.alloc(n))});
    if !t.is_dir(n) {
        return v;
    }
    v["files"] = t.files(n).into();
    if depth == 0 || t.children(n).is_empty() {
        return v;
    }
    let mut kids = t.children(n).to_vec();
    kids.sort_unstable_by_key(|c| std::cmp::Reverse(t.alloc(*c)));
    let shown = kids.iter().take(top).take_while(|c| t.alloc(**c) >= min).count();
    v["children"] = kids[..shown].iter().map(|c| branch(t, *c, depth - 1, top, min)).collect();
    if shown < kids.len() {
        let rest: u64 = kids[shown..].iter().map(|c| t.alloc(*c)).sum();
        v["omitted"] = json!({"items": kids.len() - shown, "allocated": rest, "human": fmt::bytes(rest)});
    }
    v
}

fn drive_info(d: &win::Drive) -> Value {
    json!({
        "drive": format!("{}:", d.letter), "label": d.label, "ntfs": d.ntfs, "total": d.total,
        "used": d.total - d.free, "free": d.free, "human_free": fmt::bytes(d.free),
    })
}

fn execute(o: &Opts, declined: bool) -> Result<Output, Fail> {
    if o.command == "drives" {
        return Ok(Output::Json(
            json!({"admin": win::is_admin(), "drives": win::drives().iter().map(drive_info).collect::<Vec<_>>()}),
        ));
    }
    let start = Instant::now();
    let (mut t, method) = scan(&o.path, &Progress::default())
        .map_err(|e| failed(format!("could not scan {}: {e}", o.path), "check that the path is an existing folder or drive"))?;
    // Lists show just the matches; totals and trees need the folders around them too.
    let whole = matches!(o.command.as_str(), "summary" | "tree");
    if o.exclude.is_some() || (whole && o.filter.is_some()) {
        let include = if whole { parsed(&o.filter) } else { Filter::default() };
        t = t.filtered(&include, &parsed(&o.exclude));
    }
    if o.command == "export" {
        return Ok(Output::Csv(Box::new(t)));
    }
    let seconds = (start.elapsed().as_secs_f64() * 100.0).round() / 100.0;
    let mut warnings = vec![];
    if declined {
        warnings.push("Admin rights were declined, so this used the slower folder scan.".to_string());
    }
    if method == Method::Walk && t.skipped > 0 {
        let fix = if win::is_admin() { "" } else { " Add --elevate to include them (needs a person to approve)." };
        warnings.push(format!("{} folders could not be read, so totals are low.{fix}", t.skipped));
    }
    if method == Method::Mft && t.skipped > 0 {
        warnings.push(format!("{} records changed during the scan and were skipped.", t.skipped));
    }
    if method == Method::Walk {
        warnings.push("Files with several hard links are counted once per link in allocated.".into());
    }
    let mut m = Matcher::new(&t, o);
    if whole {
        m.filter = Filter::default(); // done above
    }
    let top = |n| o.top.unwrap_or(n);
    let files =
        |n| t.largest(n, |n| t.alloc(n), |n| !t.is_dir(n) && m.matches(n)).into_iter().map(|n| item(&t, n)).collect::<Vec<_>>();
    let mut v = json!({
        "path": t.path(0),
        "scan": {"method": if method == Method::Mft { "mft" } else { "folders" }, "seconds": seconds},
        "warnings": warnings,
        "total": {
            "allocated": t.alloc(0), "human": fmt::bytes(t.alloc(0)), "size": t.size(0),
            "files": t.files(0), "folders": t.folders(0),
        },
    });
    match o.command.as_str() {
        "summary" => {
            if let Some(d) = o.path.strip_suffix(':').and_then(|l| l.chars().next()).and_then(win::drive) {
                v["drive"] = drive_info(&d);
            }
            let folders = t.largest(top(15), |n| t.alloc(n), |n| is_hotspot(&t, n) && m.matches(n));
            v["largest_folders"] = folders.into_iter().map(|n| item(&t, n)).collect();
            v["largest_files"] = files(top(15)).into();
            v["file_types"] = t
                .ext_stats()
                .iter()
                .filter(|e| e.alloc >= o.min)
                .take(top(15))
                .map(|e| json!({"ext": e.name, "allocated": e.alloc, "human": fmt::bytes(e.alloc), "files": e.files}))
                .collect();
        }
        "tree" => v["tree"] = branch(&t, 0, o.depth.unwrap_or(2), top(10), o.min),
        _ => v["files"] = files(top(50)).into(),
    }
    Ok(Output::Json(v))
}

fn write_output(o: &Opts, output: &Output, out: &mut dyn Write) -> io::Result<()> {
    match output {
        Output::Json(v) => writeln!(out, "{v}"),
        Output::Csv(t) => {
            let m = Matcher::new(t, o);
            export::write_csv(t, 0, o.depth.unwrap_or(u32::MAX), |n, _| m.matches(n), out).map(|_| ())
        }
    }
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

/// Sends output to stdout or `--out`. A failed export leaves no partial file behind.
fn deliver(o: &Opts, fill: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> Result<(), Fail> {
    let Some(path) = &o.out else {
        return match fill(&mut io::stdout().lock()) {
            Err(e) if e.kind() != io::ErrorKind::BrokenPipe => Err(failed(e, "")),
            _ => Ok(()),
        };
    };
    let path = absolute(path);
    let file = open_out(&path, o.force)?;
    let mut out = Counted { to: file, bytes: 0, lines: 0 };
    if let Err(e) = fill(&mut out) {
        drop(out);
        _ = std::fs::remove_file(&path);
        return Err(failed(format!("export failed: {e}"), ""));
    }
    println!("{}", json!({"file": path, "rows": out.lines.saturating_sub(1), "bytes": out.bytes, "columns": export::HEADER}));
    Ok(())
}

fn open_out(path: &str, force: bool) -> Result<File, Fail> {
    let mut how = OpenOptions::new();
    how.write(true);
    if force {
        how.create(true).truncate(true)
    } else {
        how.create_new(true)
    };
    how.open(path).map_err(|e| match e.kind() {
        io::ErrorKind::AlreadyExists => failed(format!("{path} already exists"), "choose another name or add --force"),
        _ => failed(format!("could not create {path}: {e}"), ""),
    })
}

/// Arguments for the elevated copy: absolute path, and no file output.
fn elevated_args(o: &Opts) -> Vec<String> {
    let mut a = vec![o.command.clone(), o.path.clone()];
    let mut add = |k: &str, v: Option<String>| a.extend(v.map(|v| format!("--{k}={v}")));
    add("top", o.top.map(|v| v.to_string()));
    add("depth", o.depth.map(|v| v.to_string()));
    add("min-size", (o.min > 0).then(|| o.min.to_string()));
    add("filter", o.filter.clone());
    add("exclude", o.exclude.clone());
    add("ext", o.ext.clone());
    add("only", o.only.clone());
    a
}

fn run(o: &Opts) -> Result<(), Fail> {
    if let Some(p) = o.out.as_ref().map(|p| absolute(p)).filter(|p| !o.force && std::path::Path::new(p).exists()) {
        // Before a long scan or a prompt, not after.
        return Err(failed(format!("{p} already exists"), "choose another name or add --force"));
    }
    let mut declined = false;
    if o.elevate && !win::is_admin() && o.command != "drives" {
        let done = elevate::run(&elevated_args(o), |ok, from| {
            if ok {
                return Ok(deliver(o, |to| io::copy(from, to).map(|_| ())));
            }
            let mut text = String::new();
            from.read_to_string(&mut text)?;
            let v: Value = serde_json::from_str(&text).unwrap_or_default();
            let get = |k: &str| v[k].as_str().unwrap_or_default().to_string();
            Ok(Err(failed(get("error"), get("hint"))))
        });
        match done {
            Ok(Some(result)) => return result,
            Ok(None) => declined = true,
            Err(e) => return Err(failed(format!("elevated scan failed: {e}"), "try again without --elevate")),
        }
    }
    let output = execute(o, declined)?;
    deliver(o, |to| write_output(o, &output, to))
}

/// The elevated copy: everything, including errors, goes to the pipe.
fn run_piped(o: &Opts, pipe: &str) -> io::Result<()> {
    match execute(o, false) {
        Ok(output) => write_output(o, &output, &mut elevate::connect(pipe, true)?),
        Err(f) => write!(elevate::connect(pipe, false)?, "{}", json!({"error": f.error, "hint": f.hint})),
    }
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
    let result = parse(&args).and_then(|o| match &o.pipe {
        Some(p) => run_piped(&o, p).map_err(|e| failed(e, "")),
        None => run(&o),
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(f) => {
            let mut v = json!({"error": f.error});
            if !f.hint.is_empty() {
                v["hint"] = f.hint.into();
            }
            eprintln!("{v}");
            ExitCode::from(f.code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(s: &str) -> Result<Opts, Fail> {
        parse(&s.split(' ').map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn arguments() {
        let o = opts(r"files C:\ --ext=.LOG --top 5 --min-size 1KB").ok().unwrap();
        assert_eq!((o.path.as_str(), o.ext.as_deref(), o.top, o.min), ("C:", Some("log"), Some(5), 1024));
        for bad in [
            "C:",
            "summary",
            "summary C: extra",
            "files C: --top x",
            "files C: --nope",
            "tree C: --ext log",
            "files C: --filter >banana",
            "export C: --only x",
        ] {
            assert_eq!(opts(bad).err().map(|f| f.code), Some(2), "{bad}");
        }
    }

    #[test]
    fn elevated_copy_gets_the_same_query_but_no_file() {
        let o = opts("export C: --depth 3 --filter a|b --exclude c --only files --out x.csv --force --elevate").ok().unwrap();
        let again = parse(&elevated_args(&o)).ok().unwrap();
        assert_eq!((again.path, again.depth, again.filter, again.exclude), (o.path, o.depth, o.filter, o.exclude));
        assert!(again.out.is_none() && !again.force && !again.elevate);
    }
}
