//! The newer fix-up format (LC_DYLD_CHAINED_FIXUPS): chains threaded through the pointers.
//!
//! Used by `super::macho` while parsing. Uses `super::byte_reader`. Pure Rust, so it runs
//! on PC and phone.
//!
//! Each pointer to fix holds both what to put there and how far the next one is. The
//! chains are walked once here and turned into the same rebase and bind lists the classic
//! format gives: a rebase's plain address is written back into the file copy, a bind's
//! place is cleared and listed.
//!
//! Main parts, in order: format constants, `Import`, `read` (header and import table),
//! and the walk of one segment's pages.
//!
//! Only the arm64 formats (2: target is an address, 6: target is an offset) are read;
//! arm64e's signed pointers are not.

use super::byte_reader::{u32_le, u64_le, Cursor};
use super::macho::{Bind, BindKind, Error, Segment};

const POINTER_64: u16 = 2;
const POINTER_64_OFFSET: u16 = 6;
const PAGE_WITHOUT_FIXUPS: u16 = 0xFFFF;
const IMPORT_PLAIN: u32 = 1;
const IMPORT_WITH_ADDEND: u32 = 2;
const IMPORT_WITH_WIDE_ADDEND: u32 = 3;
/// How many bytes one step of a chain's "next" count stands for.
const CHAIN_STRIDE: u64 = 4;
const TARGET_MASK: u64 = (1 << 36) - 1;

struct Import {
    ordinal: i64,
    symbol: String,
    addend: i64,
    weak_import: bool,
}

/// Reads the chains described by `blob`, rewriting `data` (the file) as it goes.
pub(super) fn read(
    data: &mut [u8],
    segments: &[Segment],
    base: u64,
    blob: &[u8],
    rebases: &mut Vec<u64>,
    binds: &mut Vec<Bind>,
) -> Result<(), Error> {
    let version = u32_le(blob, 0)?;
    if version != 0 {
        return Err(Error(format!("unknown chained fix-up version {version}")));
    }
    let starts_at = u32_le(blob, 4)? as usize;
    let imports = read_imports(blob)?;
    let segment_count = u32_le(blob, starts_at)? as usize;
    for index in 0..segment_count {
        let information = u32_le(blob, starts_at + 4 + index * 4)? as usize;
        if information == 0 {
            continue;
        }
        let at = starts_at + information;
        let page_size = u64::from(u16_le(blob, at + 4)?);
        let format = u16_le(blob, at + 6)?;
        let segment_offset = u64_le(blob, at + 8)?;
        let page_count = u16_le(blob, at + 20)? as usize;
        if format != POINTER_64 && format != POINTER_64_OFFSET {
            return Err(Error(format!("chained pointer format {format} is not supported")));
        }
        let segment_start = base
            .checked_add(segment_offset)
            .ok_or_else(|| Error("a chained segment wraps around memory".into()))?;
        for page in 0..page_count {
            let first = u16_le(blob, at + 22 + page * 2)?;
            if first == PAGE_WITHOUT_FIXUPS {
                continue;
            }
            let mut address = segment_start.saturating_add(page as u64 * page_size + u64::from(first));
            loop {
                if rebases.len() + binds.len() > data.len() / 8 {
                    return Err(Error("the chains name more pointers than the file holds".into()));
                }
                let offset = file_offset(segments, address)?;
                let raw = u64_le(data, offset)?;
                let next = (raw >> 51) & 0xFFF;
                let value = if raw >> 63 != 0 {
                    let ordinal = (raw & 0xFF_FFFF) as usize;
                    let import = imports
                        .get(ordinal)
                        .ok_or_else(|| Error(format!("chain names missing import {ordinal}")))?;
                    binds.push(Bind {
                        kind: BindKind::Normal,
                        address,
                        library_ordinal: import.ordinal,
                        symbol: import.symbol.clone(),
                        addend: import.addend + ((raw >> 24) & 0xFF) as i64,
                        weak_import: import.weak_import,
                    });
                    0
                } else {
                    rebases.push(address);
                    let target = raw & TARGET_MASK;
                    let high_byte = (raw >> 36) & 0xFF;
                    let target = if format == POINTER_64_OFFSET {
                        base.wrapping_add(target)
                    } else {
                        target
                    };
                    target | (high_byte << 56)
                };
                data[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
                if next == 0 {
                    break;
                }
                address = address.saturating_add(next * CHAIN_STRIDE);
            }
        }
    }
    Ok(())
}

fn read_imports(blob: &[u8]) -> Result<Vec<Import>, Error> {
    let imports_at = u32_le(blob, 8)? as usize;
    let symbols_at = u32_le(blob, 12)? as usize;
    let count = u32_le(blob, 16)? as usize;
    let format = u32_le(blob, 20)?;
    if u32_le(blob, 24)? != 0 {
        return Err(Error("compressed chained symbol names are not supported".into()));
    }
    let names = blob
        .get(symbols_at..)
        .ok_or_else(|| Error("chained symbol names lie outside the table".into()))?;
    let name_at = |offset: usize| -> Result<String, Error> {
        let mut cursor = Cursor::new(names);
        cursor.position = offset;
        cursor.cstring()
    };
    let mut imports = Vec::new();
    for index in 0..count {
        let (ordinal, weak_import, name_offset, addend) = match format {
            IMPORT_PLAIN | IMPORT_WITH_ADDEND => {
                let size = if format == IMPORT_PLAIN { 4 } else { 8 };
                let at = imports_at + index * size;
                let word = u32_le(blob, at)?;
                let addend = if format == IMPORT_PLAIN {
                    0
                } else {
                    i64::from(u32_le(blob, at + 4)? as i32)
                };
                let ordinal = word & 0xFF;
                // The top values are the special lookups, written as negative numbers.
                let ordinal = if ordinal > 0xF0 {
                    i64::from(ordinal as u8 as i8)
                } else {
                    i64::from(ordinal)
                };
                (ordinal, word & 0x100 != 0, (word >> 9) as usize, addend)
            }
            IMPORT_WITH_WIDE_ADDEND => {
                let at = imports_at + index * 16;
                let word = u64_le(blob, at)?;
                let addend = u64_le(blob, at + 8)? as i64;
                let ordinal = word & 0xFFFF;
                let ordinal = if ordinal > 0xFFF0 {
                    i64::from(ordinal as u16 as i16)
                } else {
                    ordinal as i64
                };
                (ordinal, word & 0x1_0000 != 0, (word >> 32) as usize, addend)
            }
            other => return Err(Error(format!("chained import format {other} is not supported"))),
        };
        imports.push(Import {
            ordinal,
            symbol: name_at(name_offset)?,
            addend,
            weak_import,
        });
    }
    Ok(imports)
}

/// Where in the file the byte at a (not yet moved) address is kept.
fn file_offset(segments: &[Segment], address: u64) -> Result<usize, Error> {
    segments
        .iter()
        .find(|segment| {
            segment.name != "__PAGEZERO"
                && address >= segment.vm_address
                && address.checked_add(8).is_some_and(|past| {
                    past <= segment
                        .vm_address
                        .saturating_add(segment.file_size.min(segment.vm_size))
                })
        })
        .map(|segment| (segment.file_offset + address - segment.vm_address) as usize)
        .ok_or_else(|| Error(format!("a chain leaves the file at {address:#x}")))
}

fn u16_le(data: &[u8], offset: usize) -> Result<u16, Error> {
    data.get(offset..offset + 2)
        .map(|bytes| u16::from_le_bytes(bytes.try_into().unwrap()))
        .ok_or_else(|| Error(format!("file too short at {offset:#x}")))
}
