//! WizTree's filter language.
//!
//! | Filter | Matches |
//! |---|---|
//! | `report 2024` | names containing both words |
//! | `*.mp4\|*.mkv` | either pattern; `*` and `?` match the whole name |
//! | `!temp` | names without "temp" |
//! | `"my file"` | text with spaces, taken literally |
//! | `\Users\ .log` | a `\` anywhere matches full paths |
//! | `/^img_\d+/` | regular expression on the name |
//! | `>100m` `<=2.5g` `a>1g` | size, or allocated size with `a` |
//! | `>2026/01/31` `>today-7` `>now-2h` | modified date or time |
//! | `namelen>100` `pathlen>250` | length in characters |
//! | `=folder` `=file` | only folders or only files |
use crate::{
    fmt,
    tree::{Node, Tree},
    win,
};
use regex::{Regex, RegexBuilder};

/// Every group must match; a group matches if any of its terms does.
#[derive(Default)]
pub struct Filter {
    groups: Vec<Vec<Term>>,
    paths: bool,
}

struct Term {
    negate: bool,
    test: Test,
}

enum Test {
    /// ASCII, lower case: compared without allocating.
    Ascii(Vec<u8>),
    Text(String),
    Glob(Vec<char>),
    Regex(Regex),
    NoExtension,
    Folder(bool),
    Number(Field, Op, u64),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Field {
    Size,
    Alloc,
    NameLen,
    PathLen,
    /// Days, local time
    Day,
    /// FILETIME, UTC
    Time,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Op {
    Eq,
    Gt,
    Ge,
    Lt,
    Le,
}

const SECOND: u64 = 10_000_000;
const DAY: u64 = 86_400 * SECOND;

impl Filter {
    pub fn new(text: &str) -> Result<Self, String> {
        let mut f = Self::default();
        for group in split(text, ' ') {
            let terms = split(&group, '|').iter().map(|t| term(t)).collect::<Result<Vec<_>, _>>()?;
            f.groups.push(terms);
        }
        let text_term = |t: &Term| match &t.test {
            Test::Ascii(w) => w.contains(&b'\\'),
            Test::Text(w) => w.contains('\\'),
            Test::Glob(w) => w.contains(&'\\'),
            _ => false,
        };
        f.paths = f.groups.iter().flatten().any(text_term);
        if f.paths {
            // Patterns match anywhere in a path.
            for t in f.groups.iter_mut().flatten() {
                if let Test::Glob(p) = &mut t.test {
                    p.insert(0, '*');
                    p.push('*');
                }
            }
        }
        Ok(f)
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// Whether folders can match. Sizes and dates alone mean files; otherwise `>1g` would list `C:\`.
    pub fn wants_folders(&self) -> bool {
        self.groups.iter().flatten().any(|t| !matches!(t.test, Test::Number(..) | Test::Folder(false)))
    }

    pub fn matches(&self, tree: &Tree, n: Node) -> bool {
        if self.is_empty() {
            return true;
        }
        let path;
        let text = if self.paths {
            path = tree.path(n);
            &path
        } else {
            tree.name(n)
        };
        self.groups.iter().all(|g| g.iter().any(|t| t.test.matches(text, tree, n) != t.negate))
    }
}

impl Test {
    fn matches(&self, text: &str, tree: &Tree, n: Node) -> bool {
        match self {
            Test::Ascii(w) => {
                let (low, up) = (w[0], w[0].to_ascii_uppercase());
                text.as_bytes().windows(w.len()).any(|s| (s[0] == low || s[0] == up) && s.eq_ignore_ascii_case(w))
            }
            Test::Text(w) => text.to_lowercase().contains(w.as_str()),
            Test::Glob(p) => glob(p, &text.to_lowercase().chars().collect::<Vec<_>>()),
            Test::Regex(r) => r.is_match(tree.name(n)),
            Test::NoExtension => !tree.is_dir(n) && !tree.name(n).contains('.'),
            Test::Folder(want) => tree.is_dir(n) == *want,
            Test::Number(field, op, want) => {
                let have = match field {
                    Field::Size => tree.size(n),
                    Field::Alloc => tree.alloc(n),
                    Field::NameLen => tree.name(n).chars().count() as u64,
                    Field::PathLen => tree.path(n).chars().count() as u64,
                    Field::Day => win::local_time(tree.mtime(n)) / DAY,
                    Field::Time => tree.mtime(n),
                };
                match op {
                    Op::Eq => have == *want,
                    Op::Gt => have > *want,
                    Op::Ge => have >= *want,
                    Op::Lt => have < *want,
                    Op::Le => have <= *want,
                }
            }
        }
    }
}

/// Splits outside quotes and `/regular expressions/`, dropping empty pieces.
fn split(text: &str, at: char) -> Vec<String> {
    let (mut out, mut word) = (vec![], String::new());
    let mut inside: Option<char> = None;
    for c in text.chars() {
        match inside {
            Some(end) => {
                word.push(c);
                if c == end {
                    inside = None;
                }
            }
            None if c == at => out.push(std::mem::take(&mut word)),
            None => {
                if c == '"' || (c == '/' && matches!(word.as_str(), "" | "!")) || (c == '/' && word.ends_with('|')) {
                    inside = Some(c);
                }
                word.push(c);
            }
        }
    }
    out.push(word);
    out.retain(|w| !w.is_empty());
    out
}

fn term(text: &str) -> Result<Term, String> {
    let (negate, text) = match text.strip_prefix('!') {
        Some(rest) if !rest.is_empty() => (true, rest),
        _ => (false, text),
    };
    let done = |test| Ok(Term { negate, test });
    let plain =
        |w: &str| if w.is_ascii() { Test::Ascii(w.to_ascii_lowercase().into_bytes()) } else { Test::Text(w.to_lowercase()) };
    if let Some(quoted) = text.strip_prefix('"') {
        let quoted = quoted.strip_suffix('"').unwrap_or(quoted);
        return done(if quoted.is_empty() { Test::Glob(vec!['*']) } else { plain(quoted) });
    }
    if let Some(body) = text.strip_prefix('/').and_then(|t| t.strip_suffix('/')).filter(|b| !b.is_empty()) {
        let r = RegexBuilder::new(body).case_insensitive(true).build();
        return done(Test::Regex(r.map_err(|_| format!("not a valid regular expression: {body}"))?));
    }
    if let Some(test) = comparison(text)? {
        return done(test);
    }
    done(match text {
        "*." => Test::NoExtension,
        "*.*" => Test::Glob(vec!['*']),
        w if w.contains(['*', '?']) => Test::Glob(w.to_lowercase().chars().collect()),
        w => plain(w),
    })
}

/// `None` if this is a plain word after all, like `a` or `size`.
fn comparison(text: &str) -> Result<Option<Test>, String> {
    let low = text.to_ascii_lowercase();
    let fields = [("namelen", Field::NameLen), ("pathlen", Field::PathLen), ("a", Field::Alloc), ("s", Field::Size)];
    let (field, rest) = fields
        .iter()
        .find_map(|(name, f)| low.strip_prefix(name).filter(|r| r.starts_with(['<', '>', '='])).map(|r| (*f, r)))
        .unwrap_or((Field::Size, low.as_str()));
    let ops = [(">=", Op::Ge), ("<=", Op::Le), (">", Op::Gt), ("<", Op::Lt), ("=", Op::Eq)];
    let Some((op, value)) = ops.iter().find_map(|(s, op)| rest.strip_prefix(s).map(|v| (*op, v))) else { return Ok(None) };
    if op == Op::Eq && matches!(value, "folder" | "folders" | "file" | "files") {
        return Ok(Some(Test::Folder(value.starts_with("fo"))));
    }
    if let Some(n) = size(value) {
        return Ok(Some(Test::Number(field, op, n)));
    }
    match moment(value) {
        Some((f, v)) if field == Field::Size => Ok(Some(Test::Number(f, op, v))),
        _ => Err(format!("could not understand \"{text}\"; try >100m, >2026/01/31 or >today-7")),
    }
}

/// `500`, `10k`, `1.5GB`: units of 1024.
pub fn size(text: &str) -> Option<u64> {
    let s = text.trim().to_ascii_lowercase();
    let at = s.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(s.len());
    let shift = match &s[at..] {
        "" | "b" => 0,
        "k" | "kb" | "kib" => 10,
        "m" | "mb" | "mib" => 20,
        "g" | "gb" | "gib" => 30,
        "t" | "tb" | "tib" => 40,
        _ => return None,
    };
    s[..at].parse::<f64>().ok().map(|n| (n * (1u64 << shift) as f64) as u64)
}

/// `2026/01/31`, `today`, `today-7`, `now-90m`, `today-12h`.
fn moment(text: &str) -> Option<(Field, u64)> {
    let now = win::now();
    if let Some(offset) = text.strip_prefix("now") {
        return Some((Field::Time, shift(now, offset, 'd')?));
    }
    if let Some(offset) = text.strip_prefix("today") {
        if offset.ends_with(['h', 'm']) {
            return Some((Field::Time, shift(now, offset, 'd')?));
        }
        return Some((Field::Day, shift(win::local_time(now), offset, 'd')? / DAY));
    }
    let mut parts = text.split(['/', '-']).map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() || !(1601..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some((Field::Day, fmt::day_number(y, m, d) as u64))
}

/// Moves `from` by an offset like `-7`, `+1d`, `-90m`.
fn shift(from: u64, offset: &str, default_unit: char) -> Option<u64> {
    if offset.is_empty() {
        return Some(from);
    }
    let (back, digits) = match offset.split_at_checked(1)? {
        ("-", d) => (true, d),
        ("+", d) => (false, d),
        _ => return None,
    };
    let (digits, unit) = match digits.strip_suffix(['d', 'h', 'm']) {
        Some(d) => (d, digits.chars().last()?),
        None => (digits, default_unit),
    };
    let unit = match unit {
        'd' => DAY,
        'h' => 3600 * SECOND,
        _ => 60 * SECOND,
    };
    let by = digits.parse::<u64>().ok()?.checked_mul(unit)?;
    if back { Some(from.saturating_sub(by)) } else { from.checked_add(by) }
}

fn glob(pattern: &[char], text: &[char]) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p + 1, t));
                p += 1;
            }
            Some(c) if *c == '?' || *c == text[t] => {
                p += 1;
                t += 1;
            }
            // Dead end: let the last star take one more character.
            _ => match &mut star {
                Some((after, from)) => {
                    *from += 1;
                    (p, t) = (*after, *from);
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

impl Tree {
    /// With no filter, the `max` largest files. Otherwise the largest files, and folders if it is about names.
    pub fn search(&self, filter: &Filter, max: usize) -> Vec<Node> {
        let folders = filter.wants_folders();
        self.largest(max, |n| self.size(n), |n| n != 0 && (folders || !self.is_dir(n)) && filter.matches(self, n))
    }

    /// A copy with only what `include` matches and `exclude` does not. A matching folder counts with
    /// everything in it.
    pub fn filtered(&self, include: &Filter, exclude: &Filter) -> Tree {
        let (in_folders, out_folders) = (include.wants_folders(), exclude.wants_folders());
        let mut keep = vec![false; self.len()];
        let mut todo = vec![(self.root(), include.is_empty())];
        while let Some((folder, all)) = todo.pop() {
            for n in self.children(folder).iter().copied() {
                let dir = self.is_dir(n);
                if !exclude.is_empty() && (!dir || out_folders) && exclude.matches(self, n) {
                    continue;
                }
                let hit = all || ((!dir || in_folders) && include.matches(self, n));
                if hit {
                    // Its folders come along, up to the first one already kept.
                    let mut up = Some(n);
                    while let Some(k) = up.filter(|k| !std::mem::replace(&mut keep[*k as usize], true)) {
                        up = self.parent(k);
                    }
                }
                if dir {
                    todo.push((n, hit));
                }
            }
        }
        self.subset(&keep)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{Link, Raw};

    const MB: u64 = 1 << 20;

    /// `(path, size, days ago)`; folders end in `\`.
    fn tree(items: &[(&str, u64, u64)]) -> Tree {
        let (mut links, mut names) = (vec![], String::new());
        for (i, (path, ..)) in items.iter().enumerate() {
            let path = path.trim_end_matches('\\');
            let (dir, name) = path.rsplit_once('\\').unwrap_or(("", path));
            let parent = items.iter().position(|(p, ..)| !dir.is_empty() && p.trim_end_matches('\\') == dir).map_or(0, |p| p + 1);
            links.push(Link { id: i as u32 + 1, parent: parent as u32, name: names.len() as u32, len: name.len() as u16 });
            names.push_str(name);
        }
        let sizes: Vec<u64> = [0].into_iter().chain(items.iter().map(|i| i.1)).collect();
        Tree::build(Raw {
            parts: vec![(links, names)],
            alloc: sizes.iter().map(|s| s * 2).collect(),
            size: sizes,
            mtime: [0].into_iter().chain(items.iter().map(|i| win::now() - i.2 * DAY)).collect(),
            flags: [3].into_iter().chain(items.iter().map(|i| if i.0.ends_with('\\') { 3 } else { 1 })).collect(),
            root_id: 0,
            root_name: "C:".into(),
            skipped: 0,
        })
    }

    fn sample() -> Tree {
        tree(&[
            ("Videos\\", 0, 400),
            ("Videos\\Movie one.mp4", 900 * MB, 1),
            ("Videos\\clip.MKV", 50 * MB, 30),
            ("Work\\", 0, 0),
            ("Work\\report 2024.txt", 10, 0),
            ("Work\\report.txt.bak", 20, 400),
            ("Work\\temp\\", 0, 0),
            ("Work\\temp\\img_0042.jpg", 3 * MB, 5),
            ("Work\\README", 5, 5),
            ("Work\\ünï.txt", 5, 5),
        ])
    }

    fn found(filter: &str) -> Vec<String> {
        let t = sample();
        let mut v: Vec<_> = t.search(&Filter::new(filter).unwrap(), 99).into_iter().map(|n| t.name(n).to_string()).collect();
        v.sort();
        v
    }

    #[test]
    fn names() {
        assert_eq!(found("REPORT"), ["report 2024.txt", "report.txt.bak"]);
        assert_eq!(found("report 2024"), ["report 2024.txt"]);
        assert_eq!(found("report !bak"), ["report 2024.txt"]);
        assert_eq!(found("*.mp4|*.mkv"), ["Movie one.mp4", "clip.MKV"]);
        assert_eq!(found("*.txt"), ["report 2024.txt", "ünï.txt"]);
        assert_eq!(found("img_????.*"), ["img_0042.jpg"]);
        assert_eq!(found("\"movie one\""), ["Movie one.mp4"]);
        assert_eq!(found("ÜNÏ"), ["ünï.txt"]);
        assert_eq!(found("*."), ["README"]);
        assert_eq!(found(r"/^img_\d+\.jpg$/"), ["img_0042.jpg"]);
        assert_eq!(found("/one|clip/"), ["Movie one.mp4", "clip.MKV"]);
        assert_eq!(found("temp"), ["temp"]);
        assert_eq!(found(r"\temp\"), ["img_0042.jpg"]);
        assert_eq!(found(r"work\*2024"), ["report 2024.txt"]);
    }

    #[test]
    fn numbers_and_dates() {
        assert_eq!(found(">100m"), ["Movie one.mp4"]);
        assert_eq!(found("<=50MB >=3mb"), ["clip.MKV", "img_0042.jpg"]);
        assert_eq!(found("a>99m"), ["Movie one.mp4", "clip.MKV"]);
        assert_eq!(found("=folder"), ["Videos", "Work", "temp"]);
        assert_eq!(found("=folder !temp"), ["Videos", "Work"]);
        assert_eq!(found("namelen>14"), ["report 2024.txt"]);
        assert_eq!(found(">today-7 *.jpg"), ["img_0042.jpg"]);
        assert_eq!(found("<today-100"), ["report.txt.bak"]);
        assert_eq!(found("<2020/01/01"), [""; 0]);
        assert_eq!(found(">now-36h >1m"), ["Movie one.mp4"]);
    }

    #[test]
    fn sizes() {
        assert_eq!((size("500MB"), size("1.5g"), size("42")), (Some(500 * MB), Some(1536 * MB), Some(42)));
        assert_eq!((size("big"), size("5 parsecs")), (None, None));
    }

    #[test]
    fn mistakes_are_reported() {
        for bad in [">banana", "/[/", "<2026/13/01", "a>today"] {
            assert!(Filter::new(bad).is_err(), "{bad}");
        }
        assert!(Filter::new("  ").unwrap().is_empty());
        assert!(Filter::new("a size !").is_ok(), "plain words that look like fields");
    }

    #[test]
    fn filtering_the_whole_tree() {
        let t = sample();
        let names = |inc: &str, exc: &str| {
            let f = t.filtered(&Filter::new(inc).unwrap(), &Filter::new(exc).unwrap());
            let mut v: Vec<_> = (1..f.len() as u32).map(|n| f.path(n)[3..].to_string()).collect();
            v.sort();
            (v, f.size(0), f.files(0))
        };
        let (all, size, files) = names("", "");
        assert_eq!((all.len(), size, files), (10, t.size(0), t.files(0)));
        assert_eq!(names("*.jpg", "").0, ["Work", r"Work\temp", r"Work\temp\img_0042.jpg"]);
        assert_eq!(names("temp", "").1, 3 * MB, "a matching folder brings its contents");
        assert_eq!(names("", "temp").2, t.files(0) - 1, "an excluded folder takes its contents");
        assert_eq!(names(">1m", "*.mkv").1, 903 * MB);
        assert_eq!(names("nothing at all", "").2, 0);
    }
}
