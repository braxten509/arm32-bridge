//! Bounds-checked reading of the numbers and names inside a Mach-O file.
//!
//! Used by `super::macho` and the fix-up readers (`opcode_fixups`, `chained_fixups`,
//! `export_trie`). Pure Rust with no platform dependencies.
//!
//! Main parts, in order: `Cursor` (LEB128 numbers and C strings, read one after another)
//! and the fixed-place readers (`u32_le`, `u64_le`, `u32_be`, `fixed_name`, `slice`).

use super::macho::Error;

pub(super) struct Cursor<'a> {
    bytes: &'a [u8],
    pub(super) position: usize,
}

impl<'a> Cursor<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Cursor { bytes, position: 0 }
    }

    pub(super) fn done(&self) -> bool {
        self.position >= self.bytes.len()
    }

    pub(super) fn byte(&mut self) -> Result<u8, Error> {
        let value = *self
            .bytes
            .get(self.position)
            .ok_or_else(|| Error("fix-up list ends early".into()))?;
        self.position += 1;
        Ok(value)
    }

    pub(super) fn uleb(&mut self) -> Result<u64, Error> {
        let mut result = 0u64;
        let mut shift = 0;
        loop {
            let byte = self.byte()?;
            if shift < 64 {
                result |= u64::from(byte & 0x7F) << shift;
            }
            shift += 7;
            if byte & 0x80 == 0 {
                return Ok(result);
            }
        }
    }

    pub(super) fn sleb(&mut self) -> Result<i64, Error> {
        let mut result = 0i64;
        let mut shift = 0;
        let mut byte;
        loop {
            byte = self.byte()?;
            if shift < 64 {
                result |= i64::from(byte & 0x7F) << shift;
            }
            shift += 7;
            if byte & 0x80 == 0 {
                break;
            }
        }
        if shift < 64 && byte & 0x40 != 0 {
            result |= -1i64 << shift;
        }
        Ok(result)
    }

    pub(super) fn cstring(&mut self) -> Result<String, Error> {
        let start = self.position;
        while self.byte()? != 0 {}
        Ok(String::from_utf8_lossy(&self.bytes[start..self.position - 1]).into_owned())
    }
}

pub(super) fn u32_le(data: &[u8], offset: usize) -> Result<u32, Error> {
    data.get(offset..offset + 4)
        .map(|bytes| u32::from_le_bytes(bytes.try_into().unwrap()))
        .ok_or_else(|| Error(format!("file too short at {offset:#x}")))
}

pub(super) fn u64_le(data: &[u8], offset: usize) -> Result<u64, Error> {
    data.get(offset..offset + 8)
        .map(|bytes| u64::from_le_bytes(bytes.try_into().unwrap()))
        .ok_or_else(|| Error(format!("file too short at {offset:#x}")))
}

pub(super) fn u32_be(data: &[u8], offset: usize) -> Result<u32, Error> {
    data.get(offset..offset + 4)
        .map(|bytes| u32::from_be_bytes(bytes.try_into().unwrap()))
        .ok_or_else(|| Error(format!("file too short at {offset:#x}")))
}

/// A name in a 16-byte field, ended by a zero byte if shorter.
pub(super) fn fixed_name(data: &[u8], offset: usize) -> Result<String, Error> {
    let raw = data
        .get(offset..offset + 16)
        .ok_or_else(|| Error("file too short for a name".into()))?;
    let end = raw.iter().position(|&byte| byte == 0).unwrap_or(16);
    Ok(String::from_utf8_lossy(&raw[..end]).into_owned())
}

pub(super) fn slice(data: &[u8], offset: u32, size: u32) -> Result<&[u8], Error> {
    let start = offset as usize;
    let end = start
        .checked_add(size as usize)
        .ok_or_else(|| Error("fix-up list size overflows".into()))?;
    data.get(start..end)
        .ok_or_else(|| Error(format!("fix-up list {start:#x}+{size:#x} lies outside the file")))
}
