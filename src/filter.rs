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
    tree::{Node, ROOT, Tree},
};
use regex::{Regex, RegexBuilder};

/// Every group must match; a group matches if any of its terms does.
#[derive(Default)]
pub struct Filter {
    groups: Vec<Vec<Term>>,
    /// Compare full paths instead of names.
    paths: bool,
    /// Folders can match. Sizes and dates alone mean files; otherwise `>1g` would list `C:\`.
    folders: bool,
}

struct Term {
    negate: bool,
    test: Test,
}

enum Test {
    /// ASCII, lower case: compared without allocating.
    Ascii(Vec<u8>),
    Text(String),
    /// Lower case.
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

const DAY: u64 = 86_400 * fmt::TICKS;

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
        f.folders = f.groups.iter().flatten().any(|t| !matches!(t.test, Test::Number(..) | Test::Folder(false)));
        if f.paths {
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

    pub fn matches(&self, tree: &Tree, n: Node) -> bool {
        if self.is_empty() {
            return true;
        }
        if tree.is_dir(n) && !self.folders {
            return false;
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
            Test::Glob(p) if text.is_ascii() => glob(p, text.len(), |i| text.as_bytes()[i].to_ascii_lowercase() as char),
            Test::Glob(p) => {
                let text: Vec<char> = text.to_lowercase().chars().collect();
                glob(p, text.len(), |i| text[i])
            }
            Test::Regex(r) => r.is_match(tree.name(n)),
            Test::NoExtension => !tree.is_dir(n) && !tree.name(n).contains('.'),
            Test::Folder(want) => tree.is_dir(n) == *want,
            Test::Number(field, op, want) => {
                let have = match field {
                    Field::Size => tree.size(n),
                    Field::Alloc => tree.alloc(n),
                    Field::NameLen => tree.name(n).chars().count() as u64,
                    Field::PathLen => tree.path(n).chars().count() as u64,
                    Field::Day => fmt::local(tree.mtime(n)) / DAY,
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
    if op == Op::Eq && field == Field::Size && matches!(value, "folder" | "folders" | "file" | "files") {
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
    let now = fmt::now();
    if let Some(offset) = text.strip_prefix("now") {
        return Some((Field::Time, shift(now, offset, 'd')?));
    }
    if let Some(offset) = text.strip_prefix("today") {
        if offset.ends_with(['h', 'm']) {
            return Some((Field::Time, shift(now, offset, 'd')?));
        }
        return Some((Field::Day, shift(fmt::local(now), offset, 'd')? / DAY));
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
        'h' => 3600 * fmt::TICKS,
        _ => 60 * fmt::TICKS,
    };
    let by = digits.parse::<u64>().ok()?.checked_mul(unit)?;
    if back { Some(from.saturating_sub(by)) } else { from.checked_add(by) }
}

/// `text` gives the character at a position below `len`.
fn glob(pattern: &[char], len: usize, text: impl Fn(usize) -> char) -> bool {
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < len {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p + 1, t));
                p += 1;
            }
            Some(c) if *c == '?' || *c == text(t) => {
                p += 1;
                t += 1;
            }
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
    /// The `max` largest matches. With no filter, only files.
    pub fn search(&self, filter: &Filter, max: usize) -> Vec<Node> {
        let wanted = |n| if filter.is_empty() { !self.is_dir(n) } else { n != ROOT && filter.matches(self, n) };
        self.largest(max, |n| self.size(n), wanted)
    }

    /// A copy with only what `include` matches and `exclude` does not. A matching folder counts with
    /// everything in it.
    pub fn filtered(&self, include: &Filter, exclude: &Filter) -> Tree {
        let mut keep = vec![false; self.len()];
        let mut todo = vec![(ROOT, include.is_empty())];
        while let Some((folder, all)) = todo.pop() {
            for n in self.children(folder).iter().copied() {
                if !exclude.is_empty() && exclude.matches(self, n) {
                    continue;
                }
                let hit = all || include.matches(self, n);
                if hit {
                    let mut up = Some(n);
                    while let Some(k) = up.filter(|k| !std::mem::replace(&mut keep[*k as usize], true)) {
                        up = self.parent(k);
                    }
                }
                if self.is_dir(n) {
                    todo.push((n, hit));
                }
            }
        }
        self.subset(&keep)
    }
}
