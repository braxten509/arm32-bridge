//! The classic fix-up format (LC_DYLD_INFO): little programs that list rebases and binds.
//!
//! Used by `super::macho` while parsing. Uses `super::{byte_reader, macho_checks}`. Pure
//! Rust, so it runs on PC and phone.
//!
//! `most` is the number of pointers the file can hold: no list may name more.
//!
//! Main parts, in order: `read_rebases` (addresses that move with the file) and
//! `read_binds` (places that take another file's address: normal, lazy and weak lists).

use super::byte_reader::Cursor;
use super::macho::{Bind, BindKind, Error, Segment};
use super::macho_checks;

/// The addresses of every pointer that must move with the file.
pub(super) fn read_rebases(segments: &[Segment], bytes: &[u8], most: usize) -> Result<Vec<u64>, Error> {
    let mut out = Vec::new();
    let mut cursor = Cursor::new(bytes);
    let mut address = 0u64;
    while !cursor.done() {
        let byte = cursor.byte()?;
        let immediate = byte & 0x0F;
        if out.len() > most {
            return fail("the rebase list is longer than the file");
        }
        match byte & 0xF0 {
            0x00 => break,
            0x10 => {
                if immediate != 1 {
                    return fail(format!("unsupported rebase type {immediate}"));
                }
            }
            0x20 => address = segment_address(segments, immediate, cursor.uleb()?)?,
            0x30 => address = address.wrapping_add(cursor.uleb()?),
            0x40 => address = address.wrapping_add(u64::from(immediate) * 8),
            0x50 => {
                for _ in 0..immediate {
                    out.push(address);
                    address = address.wrapping_add(8);
                }
            }
            0x60 => {
                let count = cursor.uleb()?;
                macho_checks::repeat(segments, address, count, most.saturating_sub(out.len()))?;
                for _ in 0..count {
                    out.push(address);
                    address = address.wrapping_add(8);
                }
            }
            0x70 => {
                out.push(address);
                address = address.wrapping_add(cursor.uleb()?.wrapping_add(8));
            }
            0x80 => {
                let count = cursor.uleb()?;
                let skip = cursor.uleb()?;
                macho_checks::repeat(segments, address, count, most.saturating_sub(out.len()))?;
                for _ in 0..count {
                    out.push(address);
                    address = address.wrapping_add(skip.wrapping_add(8));
                }
            }
            other => return fail(format!("unknown rebase step {other:#x}")),
        }
    }
    Ok(out)
}

/// Appends the binds of one list to `binds`.
pub(super) fn read_binds(
    segments: &[Segment],
    bytes: &[u8],
    kind: BindKind,
    most: usize,
    binds: &mut Vec<Bind>,
) -> Result<(), Error> {
    let before = binds.len();
    let mut cursor = Cursor::new(bytes);
    let mut address = 0u64;
    let mut ordinal = 0i64;
    let mut symbol = String::new();
    let mut flags = 0u8;
    let mut addend = 0i64;
    while !cursor.done() {
        let byte = cursor.byte()?;
        let immediate = byte & 0x0F;
        if binds.len() - before > most {
            return fail("a bind list is longer than the file");
        }
        let bind = |address: u64, binds: &mut Vec<Bind>| {
            binds.push(Bind {
                kind: kind.clone(),
                address,
                library_ordinal: ordinal,
                symbol: symbol.clone(),
                addend,
                weak_import: flags & 0x1 != 0,
            })
        };
        match byte & 0xF0 {
            0x00 => {
                if kind != BindKind::Lazy {
                    break;
                }
            }
            0x10 => ordinal = i64::from(immediate),
            0x20 => ordinal = cursor.uleb()? as i64,
            0x30 => {
                ordinal = if immediate == 0 {
                    0
                } else {
                    i64::from((immediate | 0xF0) as i8)
                }
            }
            0x40 => {
                flags = immediate;
                symbol = cursor.cstring()?;
            }
            0x50 => {
                if immediate != 1 {
                    return fail(format!("unsupported bind type {immediate}"));
                }
            }
            0x60 => addend = cursor.sleb()?,
            0x70 => address = segment_address(segments, immediate, cursor.uleb()?)?,
            0x80 => address = address.wrapping_add(cursor.uleb()?),
            0x90 => {
                bind(address, binds);
                address = address.wrapping_add(8);
            }
            0xA0 => {
                bind(address, binds);
                address = address.wrapping_add(cursor.uleb()?.wrapping_add(8));
            }
            0xB0 => {
                bind(address, binds);
                address = address.wrapping_add(u64::from(immediate) * 8 + 8);
            }
            0xC0 => {
                let count = cursor.uleb()?;
                let skip = cursor.uleb()?;
                let room = most.saturating_sub(binds.len() - before);
                macho_checks::repeat(segments, address, count, room)?;
                for _ in 0..count {
                    bind(address, binds);
                    address = address.wrapping_add(skip.wrapping_add(8));
                }
            }
            other => return fail(format!("unknown bind step {other:#x}")),
        }
    }
    Ok(())
}

fn segment_address(segments: &[Segment], index: u8, offset: u64) -> Result<u64, Error> {
    let segment = segments
        .get(index as usize)
        .ok_or_else(|| Error(format!("fix-up names missing segment {index}")))?;
    Ok(segment.vm_address.wrapping_add(offset))
}

fn fail<T>(message: impl Into<String>) -> Result<T, Error> {
    Err(Error(message.into()))
}
