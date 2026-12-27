//! Number and date formatting.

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

/// Days from 1601-01-01, where FILETIME starts.
pub fn day_number(y: i64, m: i64, d: i64) -> i64 {
    let y = y - (m <= 2) as i64;
    let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 584_694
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
        for (y, m, d) in [(1601, 1, 1), (2000, 2, 29), (2026, 12, 27)] {
            let ticks = day_number(y, m, d) as u64 * 864_000_000_000;
            assert_eq!(date(ticks + 1), format!("{y:04}-{m:02}-{d:02} 00:00"));
        }
    }
}
