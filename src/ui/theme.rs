//! Zed's One Dark colours, plus number and date formatting.
use gpui::{Rgba, rgb};

pub const TITLE_BAR: u32 = 0x3b414d;
pub const PANEL: u32 = 0x2f343e;
pub const EDITOR: u32 = 0x282c33;
pub const BORDER: u32 = 0x464b57;
pub const BORDER_SOFT: u32 = 0x363c46;
pub const HOVER: u32 = 0x363c46;
pub const SELECTED: u32 = 0x454a56;
pub const TEXT: u32 = 0xdce0e5;
pub const MUTED: u32 = 0xa9afbc;
pub const FAINT: u32 = 0x878a98;
pub const ACCENT: u32 = 0x74ade8;
pub const YELLOW: u32 = 0xdec184;
pub const RED: u32 = 0xd07277;

/// By extension rank; the rest are grey.
const TYPES: [u32; 12] =
    [0x74ade8, 0xa1c181, 0xdec184, 0xb477cf, 0xd07277, 0x6eb4bf, 0xbf956a, 0x7f8fe0, 0x5fa88a, 0xd48fb8, 0x9aa856, 0x5a8fb8];

pub fn type_color(rank: Option<u32>) -> Rgba {
    rgb(rank.and_then(|r| TYPES.get(r as usize)).copied().unwrap_or(0x5d636f))
}

/// Blends `c` toward `to`; `t` is 0 to 1.
pub fn mix(c: Rgba, to: u32, t: f32) -> Rgba {
    let to = rgb(to);
    let f = |a: f32, b: f32| a + (b - a) * t;
    Rgba { r: f(c.r, to.r), g: f(c.g, to.g), b: f(c.b, to.b), a: 1.0 }
}

pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if n < 1024 {
        return format!("{n} B");
    }
    let (mut v, mut u) = (n as f64 / 1024.0, 0);
    while v >= 1023.95 && u + 1 < UNITS.len() {
        v /= 1024.0;
        u += 1;
    }
    format!("{v:.1} {}", UNITS[u])
}

pub fn count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',')
        }
        out.push(c);
    }
    out
}

pub fn percent(part: u64, whole: u64) -> f32 {
    if whole == 0 { 0.0 } else { (part as f64 / whole as f64) as f32 }
}

/// Local FILETIME as `2026-12-27 21:10`.
pub fn date(filetime: u64) -> String {
    if filetime == 0 {
        return String::new();
    }
    let secs = filetime / 10_000_000;
    let (days, secs) = ((secs / 86400) as i64, secs % 86400);
    // Civil-from-days over 400-year eras starting 0000-03-01; FILETIME starts 1601-01-01.
    let z = days + 584_694;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", secs / 3600, secs / 60 % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!((bytes(1023), bytes(1536), bytes(1 << 40)), ("1023 B".into(), "1.5 KB".into(), "1.0 TB".into()));
        assert_eq!(bytes((1 << 20) - 1), "1.0 MB");
        assert_eq!((count(7), count(1234), count(1_998_859)), ("7".into(), "1,234".into(), "1,998,859".into()));
    }

    #[test]
    fn dates() {
        assert_eq!(date(1), "1601-01-01 00:00");
        assert_eq!(date(116_444_736_000_000_000), "1970-01-01 00:00");
        assert_eq!(date(125_963_423_400_000_000), "2000-02-29 23:59");
    }
}
