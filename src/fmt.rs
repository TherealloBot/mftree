//! Numbers and dates as text. Times are FILETIMEs: 100 ns ticks since 1601-01-01.
use std::time::SystemTime;
use windows::Win32::{Foundation::FILETIME, Storage::FileSystem::FileTimeToLocalFileTime};

pub const TICKS: u64 = 10_000_000;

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

/// A FILETIME in local time, as `2026-12-27 21:10`. Empty if unknown.
pub fn date(utc: u64) -> String {
    if utc == 0 {
        return String::new();
    }
    let secs = local(utc) / TICKS;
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

/// The current time in UTC.
pub fn now() -> u64 {
    let unix = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default();
    (day_number(1970, 1, 1) as u64 * 86400 + unix.as_secs()) * TICKS + unix.subsec_nanos() as u64 / 100
}

pub fn local(utc: u64) -> u64 {
    let pack = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
    let utc = FILETIME { dwLowDateTime: utc as u32, dwHighDateTime: (utc >> 32) as u32 };
    let mut local = FILETIME::default();
    _ = unsafe { FileTimeToLocalFileTime(&utc, &mut local) };
    pack(local)
}

/// Days since 1601-01-01.
pub fn day_number(y: i64, m: i64, d: i64) -> i64 {
    let y = y - (m <= 2) as i64;
    let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 584_694
}
