//! Decoders and validators for Mach-O32 load commands, segments, symbols, and dyld info.
//!
//! Used exclusively by `crate::image` during `Image32::parse_with`. Depends on `crate::error`,
//! `crate::opcodes`, `crate::read`, and `super::records`.
//!
//! Main parts, in order: structure-size and flag constants, dyld-info transfer records, segment
//! reading and validation, load-command string and thread-state decoding, symbol and indirect
//! symbol table decoding (with where the classic relocation tables sit), dyld stream decoding, and the private slice helper.

use crate::error::ErrorKind::{InvalidReference, Malformed, OutOfRange, Overflow, Overlap, Truncated, Unsupported};
use crate::error::{fail, Error, Result};
use crate::opcodes::{self, Bind32, BindSource, Rebase32, SegmentSpan, WeakDefinition};
use crate::read::{bytes, name16, null_terminated_string, range, u16_le, u32_le, u8_at};

use super::classic_relocations::ClassicTables;
use super::records::{ArmThreadState, ByteRange, Section32, Segment32, Symbol32};

const ADDRESS_SPACE_END: u64 = 1 << 32;
const SEGMENT_COMMAND_SIZE: u64 = 56;
const SECTION_ENTRY_SIZE: u64 = 68;
const ARM_THREAD_STATE: u32 = 1;
const ARM_THREAD_STATE_COUNT: u32 = 17;
const SYMBOL_ENTRY_SIZE: u64 = 12;
const INDIRECT_SYMBOL_LOCAL: u32 = 0x8000_0000;
const INDIRECT_SYMBOL_ABSOLUTE: u32 = 0x4000_0000;

pub(super) struct DyldInfo {
    pub rebase: (u32, u32),
    pub bind: (u32, u32),
    pub weak: (u32, u32),
    pub lazy: (u32, u32),
    pub export: (u32, u32),
}

pub(super) struct DecodedDyldInfo {
    pub rebases: Vec<Rebase32>,
    pub binds: Vec<Bind32>,
    pub weak_definitions: Vec<WeakDefinition>,
    pub export_trie: Option<ByteRange>,
}

pub(super) fn read_segment(body: &[u8], index: u32) -> Result<Segment32> {
    let field = |offset: u64| u32_le(body, offset, "segment field");
    let name = name16(body, 8, "segment name")?;
    let section_count = u64::from(field(48)?);
    let needed = section_count
        .checked_mul(SECTION_ENTRY_SIZE)
        .and_then(|section_bytes| section_bytes.checked_add(SEGMENT_COMMAND_SIZE))
        .ok_or_else(|| Error::new(Overflow, "section count overflows"))?;
    if needed > body.len() as u64 {
        return fail(
            Malformed,
            format!("load command {index}: {section_count} sections do not fit the command"),
        );
    }
    let mut sections = Vec::with_capacity(section_count as usize);
    for number in 0..section_count {
        let at = SEGMENT_COMMAND_SIZE + number * SECTION_ENTRY_SIZE;
        let section_field = |offset: u64| u32_le(body, at + offset, "section field");
        let section = Section32 {
            name: name16(body, at, "section name")?,
            segment_name: name16(body, at + 16, "section segment name")?,
            address: section_field(32)?,
            size: section_field(36)?,
            offset: section_field(40)?,
            align: section_field(44)?,
            flags: section_field(56)?,
            reserved1: section_field(60)?,
            reserved2: section_field(64)?,
        };
        let relocation_count = section_field(52)?;
        if relocation_count != 0 {
            return fail(
                Unsupported,
                format!(
                    "section {},{} has {relocation_count} classic relocations",
                    section.segment_name, section.name
                ),
            );
        }
        sections.push(section);
    }
    Ok(Segment32 {
        name,
        vm_address: field(24)?,
        vm_size: field(28)?,
        file_offset: field(32)?,
        file_size: field(36)?,
        max_protection: field(40)?,
        initial_protection: field(44)?,
        flags: field(52)?,
        sections,
    })
}

pub(super) fn check_segments(segments: &[Segment32], data: &[u8]) -> Result<()> {
    for (index, segment) in segments.iter().enumerate() {
        let what = format!("segment {index} ({})", segment.name);
        if segment.vm_end() > ADDRESS_SPACE_END {
            return fail(OutOfRange, format!("{what} ends past the 32-bit address space"));
        }
        if segment.file_size > segment.vm_size {
            return fail(Malformed, format!("{what} has more file bytes than address space"));
        }
        range(
            data,
            u64::from(segment.file_offset),
            u64::from(segment.file_size),
            &what,
        )?;
        if segment.name == "__PAGEZERO" && !segment.is_null_guard() {
            return fail(
                Malformed,
                format!("{what} is named __PAGEZERO but is mapped or not at 0"),
            );
        }
        if segment.initial_protection == 0 && segment.vm_size != 0 && !segment.is_null_guard() {
            return fail(
                Unsupported,
                format!("{what} is a no-access segment that is not the low guard"),
            );
        }
        for section in &segment.sections {
            let what = format!("section {},{}", section.segment_name, section.name);
            if section.segment_name != segment.name {
                return fail(Malformed, format!("{what} sits in segment {}", segment.name));
            }
            let end = u64::from(section.address) + u64::from(section.size);
            if section.address < segment.vm_address || end > segment.vm_end() {
                return fail(OutOfRange, format!("{what} lies outside its segment"));
            }
            if !section.is_zero_fill() && section.size != 0 {
                let start = u64::from(section.offset);
                let file_end = start + u64::from(section.size);
                let segment_file_end = u64::from(segment.file_offset) + u64::from(segment.file_size);
                if start < u64::from(segment.file_offset) || file_end > segment_file_end {
                    return fail(OutOfRange, format!("{what} file bytes lie outside its segment's"));
                }
            }
        }
        for (other_index, other) in segments.iter().enumerate().skip(index + 1) {
            let overlaps = segment.vm_size != 0
                && other.vm_size != 0
                && u64::from(segment.vm_address) < other.vm_end()
                && u64::from(other.vm_address) < segment.vm_end();
            if overlaps {
                return fail(
                    Overlap,
                    format!("{what} overlaps segment {other_index} ({})", other.name),
                );
            }
        }
    }
    Ok(())
}

/// A load command's `lc_str` field: an offset into the command to a zero-ended string.
pub(super) fn command_string(body: &[u8], field: u64, index: u32) -> Result<String> {
    let offset = u64::from(u32_le(body, field, "string offset")?);
    if offset >= body.len() as u64 {
        return fail(
            Malformed,
            format!("load command {index}: string offset {offset} is outside the command"),
        );
    }
    null_terminated_string(&body[offset as usize..], "load command string")
}

pub(super) fn read_thread(body: &[u8], index: u32) -> Result<ArmThreadState> {
    let mut at = 8u64;
    let mut found = None;
    while at < body.len() as u64 {
        let flavor = u32_le(body, at, "thread flavor")?;
        let count = u32_le(body, at + 4, "thread state count")?;
        if flavor != ARM_THREAD_STATE || count != ARM_THREAD_STATE_COUNT {
            return fail(
                Unsupported,
                format!("load command {index}: thread flavor {flavor} count {count}"),
            );
        }
        if found.is_some() {
            return fail(Malformed, format!("load command {index}: two ARM thread states"));
        }
        let words = bytes(body, at + 8, u64::from(count) * 4, "thread state")
            .map_err(|_| Error::new(Truncated, format!("load command {index}: thread state is cut short")))?;
        let word =
            |word_index: usize| u32::from_le_bytes(words[word_index * 4..word_index * 4 + 4].try_into().unwrap());
        found = Some(ArmThreadState {
            r: std::array::from_fn(word),
            sp: word(13),
            lr: word(14),
            pc: word(15),
            cpsr: word(16),
        });
        at += 8 + u64::from(count) * 4;
    }
    found.ok_or_else(|| Error::new(Malformed, format!("load command {index}: thread command has no state")))
}

pub(super) fn read_symbols(
    data: &[u8],
    symbol_offset: u32,
    count: u32,
    string_offset: u32,
    string_size: u32,
    section_count: usize,
) -> Result<Vec<Symbol32>> {
    let table = bytes(
        data,
        u64::from(symbol_offset),
        u64::from(count) * SYMBOL_ENTRY_SIZE,
        "symbol table",
    )?;
    let strings = bytes(data, u64::from(string_offset), u64::from(string_size), "string table")?;
    let mut symbols = Vec::with_capacity(count as usize);
    for index in 0..u64::from(count) {
        let at = index * SYMBOL_ENTRY_SIZE;
        let string_index = u32_le(table, at, "")?;
        let symbol = Symbol32 {
            name: String::new(),
            string_index,
            n_type: u8_at(table, at + 4, "")?,
            n_sect: u8_at(table, at + 5, "")?,
            n_desc: u16_le(table, at + 6, "")?,
            value: u32_le(table, at + 8, "")?,
        };
        if string_index as usize >= strings.len() && !(string_index == 0 && strings.is_empty()) {
            return fail(
                InvalidReference,
                format!("symbol {index} names string {string_index} past the table"),
            );
        }
        let name = if strings.is_empty() {
            String::new()
        } else {
            null_terminated_string(&strings[string_index as usize..], "symbol name")?
        };
        if symbol.is_section_defined() && (symbol.n_sect == 0 || usize::from(symbol.n_sect) > section_count) {
            return fail(
                InvalidReference,
                format!("symbol {name} names section {}", symbol.n_sect),
            );
        }
        symbols.push(Symbol32 { name, ..symbol });
    }
    Ok(symbols)
}

/// Reads the indirect symbol table and where the classic relocation tables sit.
pub(super) fn read_dysymtab(data: &[u8], fields: &[u32; 18], symbol_count: usize) -> Result<(Vec<u32>, ClassicTables)> {
    for (first, count, what) in [(0, 1, "local"), (2, 3, "external"), (4, 5, "undefined")] {
        let end = u64::from(fields[first]) + u64::from(fields[count]);
        if end > symbol_count as u64 {
            return fail(
                InvalidReference,
                format!("{what} symbol group ends at {end} of {symbol_count}"),
            );
        }
    }
    let tables = ClassicTables {
        external: (fields[14], fields[15]),
        local: (fields[16], fields[17]),
    };
    let (offset, count) = (fields[12], fields[13]);
    let table = bytes(data, u64::from(offset), u64::from(count) * 4, "indirect symbol table")?;
    let mut indirect_symbols = Vec::with_capacity(count as usize);
    for chunk in table.chunks_exact(4) {
        let value = u32::from_le_bytes(chunk.try_into().unwrap());
        if value & (INDIRECT_SYMBOL_LOCAL | INDIRECT_SYMBOL_ABSOLUTE) == 0 && value as usize >= symbol_count {
            return fail(
                InvalidReference,
                format!("indirect symbol {value} past {symbol_count} symbols"),
            );
        }
        indirect_symbols.push(value);
    }
    Ok((indirect_symbols, tables))
}

pub(super) fn read_dyld_info(
    segments: &[Segment32],
    dylib_count: usize,
    data: &[u8],
    info: &DyldInfo,
) -> Result<DecodedDyldInfo> {
    let spans: Vec<SegmentSpan> = segments
        .iter()
        .map(|segment| SegmentSpan {
            vm_address: segment.vm_address,
            vm_size: segment.vm_size,
            writable: segment.writable(),
            executable: segment.executable(),
        })
        .collect();
    let stream = |part: (u32, u32), what: &str| stream_bytes(data, part, what);
    let rebases = opcodes::decode_rebases(stream(info.rebase, "rebase stream")?, &spans)?;
    let normal = opcodes::decode_binds(
        stream(info.bind, "bind stream")?,
        BindSource::Normal,
        &spans,
        dylib_count,
    )?;
    let weak = opcodes::decode_binds(
        stream(info.weak, "weak bind stream")?,
        BindSource::Weak,
        &spans,
        dylib_count,
    )?;
    let lazy = opcodes::decode_binds(
        stream(info.lazy, "lazy bind stream")?,
        BindSource::Lazy,
        &spans,
        dylib_count,
    )?;
    let mut binds = normal.binds;
    binds.extend(weak.binds);
    binds.extend(lazy.binds);
    let export_trie = if info.export.1 != 0 {
        stream(info.export, "export trie")?;
        Some(ByteRange {
            offset: info.export.0,
            size: info.export.1,
        })
    } else {
        None
    };
    Ok(DecodedDyldInfo {
        rebases,
        binds,
        weak_definitions: weak.weak_definitions,
        export_trie,
    })
}

fn stream_bytes<'a>(data: &'a [u8], (offset, size): (u32, u32), what: &str) -> Result<&'a [u8]> {
    bytes(data, u64::from(offset), u64::from(size), what)
}
