//! Little-endian fields in on-disk structures.

pub fn u16_at(b: &[u8], at: usize) -> usize {
    u16::from_le_bytes([b[at], b[at + 1]]) as usize
}

pub fn u32_at(b: &[u8], at: usize) -> usize {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize
}

pub fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

pub fn utf16(b: &[u8]) -> impl ExactSizeIterator<Item = u16> + Clone {
    b.as_chunks().0.iter().map(|c| u16::from_le_bytes(*c))
}

/// Appends UTF-16 as UTF-8, replacing invalid pairs. Returns the bytes added.
pub fn push_utf16(out: &mut String, units: impl Iterator<Item = u16>) -> u16 {
    let before = out.len();
    out.extend(char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)));
    (out.len() - before) as u16
}
