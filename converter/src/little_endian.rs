//! Little-endian number reading and writing inside byte lists.
//!
//! Android's compiled XML and resource tables store every number with the small end first. The icon and manifest
//! editors both read and write those numbers, so the helpers live here once.
//!
//! Used by `icon.rs` and `manifest.rs`. Uses only the standard library. Main parts, in order: `read_half` and
//! `read_word` (a 16-bit and a 32-bit number; None when the bytes run out), then `write_half` and `write_word`.

/// The 16-bit number at `at`, or None when the bytes end first.
pub fn read_half(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

/// The 32-bit number at `at`, or None when the bytes end first.
pub fn read_word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// Writes a 16-bit number at `at` (the bytes must reach that far).
pub fn write_half(data: &mut [u8], at: usize, value: u16) {
    data[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

/// Writes a 32-bit number at `at` (the bytes must reach that far).
pub fn write_word(data: &mut [u8], at: usize, value: u32) {
    data[at..at + 4].copy_from_slice(&value.to_le_bytes());
}
