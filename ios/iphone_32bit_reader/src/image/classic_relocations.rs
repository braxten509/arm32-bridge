//! Decoder for the classic dynamic link tables of iPhone OS 2.x-3.0 programs (before `LC_DYLD_INFO`).
//!
//! Used by `super` (`Image32::parse_with`) when a program has `LC_DYSYMTAB` relocations or imports but
//! no compressed dyld info. Depends on `crate::error`, `crate::opcodes`, `crate::read`, and
//! `super::records`. Turns the old tables into the same `Rebase32` and `Bind32` records the compressed
//! streams give, so the loader treats both kinds of program the same way.
//!
//! It follows Apple's dyld (`ImageLoaderMachOClassic`): an external slot's stored word is the addend,
//! a local relocation or an `INDIRECT_SYMBOL_LOCAL` pointer moves with the program, and anything
//! rarer is refused by name.
//!
//! Main parts, in order: table constants, `ClassicTables` (the `LC_DYSYMTAB` fields it reads),
//! `read_classic_fixups` (the entry point), external relocations, local relocations, indirect symbol
//! pointer sections, and the slot, symbol and library helpers.

use crate::error::ErrorKind::{InvalidReference, Malformed, OutOfRange, Overlap, Unsupported};
use crate::error::{fail, Error, Result};
use crate::opcodes::{Bind32, BindSource, FixupKind, LibraryRef, Rebase32, FIXUP_WIDTH};
use crate::read::{bytes, u32_le};

use super::records::{Segment32, Symbol32};

/// Bytes in one `relocation_info` entry.
const RELOCATION_ENTRY_SIZE: u64 = 8;
/// `R_SCATTERED`: the entry is a `scattered_relocation_info`.
const SCATTERED_BIT: u32 = 0x8000_0000;
/// `R_ABS`: a local relocation against an absolute value, which never moves.
const ABSOLUTE_SECTION: u32 = 0;
/// `ARM_RELOC_VANILLA`: a plain pointer-sized word.
const ARM_RELOCATION_VANILLA: u32 = 0;
/// `ARM_RELOC_PB_LA_PTR`: a prebound lazy pointer, which dyld leaves alone.
const ARM_RELOCATION_PREBOUND_LAZY_POINTER: u32 = 4;
/// `r_length` value meaning 4 bytes.
const LENGTH_FOUR_BYTES: u32 = 2;
/// Header flag `MH_PREBOUND`: undefined symbols' values hold addresses found at link time.
const MH_PREBOUND: u32 = 0x10;
/// Header flag `MH_SPLIT_SEGS`: relocation addresses count from the first writable segment.
const MH_SPLIT_SEGS: u32 = 0x20;
/// Header flag `MH_TWOLEVEL`: symbols name the library that provides them.
const MH_TWOLEVEL: u32 = 0x80;
/// Two-level library ordinals stored in `n_desc`.
const SELF_LIBRARY_ORDINAL: u8 = 0;
const DYNAMIC_LOOKUP_ORDINAL: u8 = 0xFE;
const EXECUTABLE_ORDINAL: u8 = 0xFF;
/// Section types holding indirect symbol pointers.
const NON_LAZY_SYMBOL_POINTERS: u8 = 0x6;
const LAZY_SYMBOL_POINTERS: u8 = 0x7;
const LAZY_DYLIB_SYMBOL_POINTERS: u8 = 0x10;
/// Indirect table marks: a pointer to this image's own data, or a constant.
const INDIRECT_SYMBOL_LOCAL: u32 = 0x8000_0000;
const INDIRECT_SYMBOL_ABSOLUTE: u32 = 0x4000_0000;
/// `MH_EXECUTE`: some linkers point indirect slots at symbol 0, the program's own header.
const MH_EXECUTE: u32 = 2;
/// `N_PEXT`: a private external symbol, kept out of the program's exports.
const PRIVATE_EXTERNAL_BIT: u8 = 0x10;

/// Where `LC_DYSYMTAB` keeps the classic relocation tables.
pub(super) struct ClassicTables {
    pub external: (u32, u32),
    pub local: (u32, u32),
}

/// The fix-ups read from the classic tables, in table order.
pub(super) struct ClassicFixups {
    pub rebases: Vec<Rebase32>,
    pub binds: Vec<Bind32>,
}

/// What every classic decoder step reads.
struct Context<'a> {
    data: &'a [u8],
    segments: &'a [Segment32],
    symbols: &'a [Symbol32],
    flags: u32,
    dylib_count: usize,
    relocation_base: u32,
}

/// Reads external and local relocations plus the indirect symbol pointer sections.
pub(super) fn read_classic_fixups(
    data: &[u8],
    segments: &[Segment32],
    symbols: &[Symbol32],
    indirect_symbols: &[u32],
    tables: &ClassicTables,
    header: (u32, u32),
    dylib_count: usize,
) -> Result<ClassicFixups> {
    let (file_type, flags) = header;
    let context = Context {
        data,
        segments,
        symbols,
        flags,
        dylib_count,
        relocation_base: relocation_base(segments, flags),
    };
    let mut fixups = ClassicFixups {
        rebases: Vec::new(),
        binds: Vec::new(),
    };
    read_external(&context, tables.external, &mut fixups)?;
    read_local(&context, tables.local, &mut fixups.rebases)?;
    read_pointer_sections(&context, indirect_symbols, file_type, &mut fixups)?;
    check_no_shared_slots(&fixups)?;
    Ok(fixups)
}

/// Refuses two fix-ups touching the same bytes: applying both would move a word twice.
fn check_no_shared_slots(fixups: &ClassicFixups) -> Result<()> {
    let mut slots: Vec<u32> = fixups
        .rebases
        .iter()
        .map(|rebase| rebase.address)
        .chain(fixups.binds.iter().map(|bind| bind.address))
        .collect();
    slots.sort_unstable();
    for pair in slots.windows(2) {
        if u64::from(pair[1]) < u64::from(pair[0]) + u64::from(FIXUP_WIDTH) {
            return fail(
                Overlap,
                format!("classic fix-ups at {:#x} and {:#x} share bytes", pair[0], pair[1]),
            );
        }
    }
    Ok(())
}

/// The unslid slot address `offset` bytes past the relocation base, refusing ones past 4 GiB.
fn slot_address(context: &Context, offset: u32, what: &str) -> Result<u32> {
    u32::try_from(u64::from(context.relocation_base) + u64::from(offset))
        .map_err(|_| Error::new(OutOfRange, format!("{what}: slot offset {offset:#x} passes 4 GiB")))
}

/// dyld's relocation base for 32-bit images: the first segment, or the first writable one when split.
fn relocation_base(segments: &[Segment32], flags: u32) -> u32 {
    let first = if flags & MH_SPLIT_SEGS != 0 {
        segments.iter().find(|segment| segment.writable())
    } else {
        segments.first()
    };
    first.map_or(0, |segment| segment.vm_address)
}

/// One decoded non-scattered `relocation_info` entry.
struct Relocation {
    address: u32,
    symbol_number: u32,
    pc_relative: bool,
    length: u32,
    external: bool,
    kind: u32,
}

/// Reads `count` entries at `offset`, giving each entry's two words.
fn relocation_words(data: &[u8], (offset, count): (u32, u32), what: &str) -> Result<Vec<(u32, u32)>> {
    let table = bytes(data, u64::from(offset), u64::from(count) * RELOCATION_ENTRY_SIZE, what)?;
    table
        .chunks_exact(RELOCATION_ENTRY_SIZE as usize)
        .map(|entry| Ok((u32_le(entry, 0, what)?, u32_le(entry, 4, what)?)))
        .collect()
}

fn decode(first: u32, second: u32) -> Relocation {
    Relocation {
        address: first,
        symbol_number: second & 0x00FF_FFFF,
        pc_relative: second >> 24 & 1 != 0,
        length: second >> 25 & 3,
        external: second >> 27 & 1 != 0,
        kind: second >> 28,
    }
}

/// External relocations: plain 4-byte words that become symbol address plus the stored addend.
///
/// A word naming a symbol defined in this program already holds its target (dyld subtracts the
/// symbol's value only to add it back), so it just moves with the program.
fn read_external(context: &Context, table: (u32, u32), fixups: &mut ClassicFixups) -> Result<()> {
    for (index, (first, second)) in relocation_words(context.data, table, "external relocations")?
        .into_iter()
        .enumerate()
    {
        let what = format!("external relocation {index}");
        if first & SCATTERED_BIT != 0 {
            return fail(Unsupported, format!("{what} is a scattered relocation"));
        }
        let relocation = decode(first, second);
        check_plain_word(&relocation, &what)?;
        if !relocation.external {
            return fail(Unsupported, format!("{what} is in the external table but not external"));
        }
        let symbol = symbol(context, relocation.symbol_number, &what)?;
        let address = slot_address(context, relocation.address, &what)?;
        let (segment, stored) = writable_slot(context, address, &what)?;
        if symbol.is_section_defined() {
            fixups.rebases.push(Rebase32 {
                address,
                segment,
                kind: FixupKind::Pointer,
                width: FIXUP_WIDTH,
            });
            continue;
        }
        // dyld: an import prebound at link time had its old address added in already.
        let prebound_value = if context.flags & MH_PREBOUND != 0 {
            symbol.value
        } else {
            0
        };
        fixups.binds.push(Bind32 {
            source: BindSource::Normal,
            address,
            segment,
            kind: FixupKind::Pointer,
            width: FIXUP_WIDTH,
            library: Some(library(context, symbol, &what)?),
            symbol: symbol.name.clone(),
            addend: i64::from(stored.wrapping_sub(prebound_value) as i32),
            weak_import: symbol.is_weak_reference(),
            lazy_offset: None,
        });
    }
    Ok(())
}

/// Local relocations: words pointing inside this program, which move with it.
fn read_local(context: &Context, table: (u32, u32), rebases: &mut Vec<Rebase32>) -> Result<()> {
    for (index, (first, second)) in relocation_words(context.data, table, "local relocations")?
        .into_iter()
        .enumerate()
    {
        let what = format!("local relocation {index}");
        let (offset, kind, length) = if first & SCATTERED_BIT != 0 {
            // scattered_relocation_info: address 24 bits, then type, length, pc-relative, scattered.
            (first & 0x00FF_FFFF, first >> 24 & 0xF, first >> 28 & 3)
        } else {
            let relocation = decode(first, second);
            if relocation.external {
                return fail(Unsupported, format!("{what} is in the local table but external"));
            }
            if relocation.symbol_number == ABSOLUTE_SECTION {
                continue;
            }
            if relocation.pc_relative {
                return fail(Unsupported, format!("{what} is pc-relative"));
            }
            (relocation.address, relocation.kind, relocation.length)
        };
        if length != LENGTH_FOUR_BYTES {
            return fail(
                Unsupported,
                format!("{what} has length code {length} (only 4-byte words)"),
            );
        }
        match kind {
            ARM_RELOCATION_VANILLA => {}
            ARM_RELOCATION_PREBOUND_LAZY_POINTER if first & SCATTERED_BIT != 0 => continue,
            other => return fail(Unsupported, format!("{what} has ARM relocation type {other}")),
        }
        let address = slot_address(context, offset, &what)?;
        let (segment, _) = writable_slot(context, address, &what)?;
        rebases.push(Rebase32 {
            address,
            segment,
            kind: FixupKind::Pointer,
            width: FIXUP_WIDTH,
        });
    }
    Ok(())
}

/// Lazy and non-lazy symbol pointer sections, each slot named by the indirect symbol table.
fn read_pointer_sections(
    context: &Context,
    indirect_symbols: &[u32],
    file_type: u32,
    fixups: &mut ClassicFixups,
) -> Result<()> {
    let pointer_sections = context.segments.iter().flat_map(|segment| segment.sections.iter());
    for section in pointer_sections {
        let source = match section.section_type() {
            NON_LAZY_SYMBOL_POINTERS => BindSource::Normal,
            LAZY_SYMBOL_POINTERS | LAZY_DYLIB_SYMBOL_POINTERS => BindSource::Lazy,
            _ => continue,
        };
        let what = format!("section {},{}", section.segment_name, section.name);
        if section.size % u32::from(FIXUP_WIDTH) != 0 {
            return fail(
                Malformed,
                format!("{what} is {} bytes, not whole pointers", section.size),
            );
        }
        let count = (section.size / u32::from(FIXUP_WIDTH)) as usize;
        let first = section.reserved1 as usize;
        let entries = first
            .checked_add(count)
            .and_then(|end| indirect_symbols.get(first..end))
            .ok_or_else(|| {
                Error::new(
                    InvalidReference,
                    format!("{what}: {count} slots from indirect entry {first} pass the table's end"),
                )
            })?;
        for (slot, &entry) in entries.iter().enumerate() {
            let address = section.address + slot as u32 * u32::from(FIXUP_WIDTH);
            let slot_what = format!("{what} slot {slot}");
            let (segment, stored) = writable_slot(context, address, &slot_what)?;
            let rebase = Rebase32 {
                address,
                segment,
                kind: FixupKind::Pointer,
                width: FIXUP_WIDTH,
            };
            if entry & INDIRECT_SYMBOL_ABSOLUTE != 0 {
                continue;
            }
            if entry == INDIRECT_SYMBOL_LOCAL {
                fixups.rebases.push(rebase);
                continue;
            }
            let symbol = symbol(context, entry, &slot_what)?;
            // Eager binding replaces the original pointer to the lazy resolver.
            if source == BindSource::Lazy && context.flags & MH_PREBOUND != 0 {
                fixups.rebases.retain(|rebase| rebase.address != address);
            }
            // Prebound libraries can describe the same imported pointer in both tables.
            // The explicit relocation already preserves its addend.
            if context.flags & MH_PREBOUND != 0
                && fixups
                    .binds
                    .iter()
                    .any(|bind| bind.address == address && bind.symbol == symbol.name)
            {
                continue;
            }
            // dyld: old linkers point a program's own-header slots at symbol 0; dyld leaves them.
            if entry == 0 && file_type == MH_EXECUTE && !symbol.is_undefined() {
                continue;
            }
            // A symbol only this program sees is not in its exports, so the slot must already hold it.
            let hidden = !symbol.is_external() || symbol.n_type & PRIVATE_EXTERNAL_BIT != 0;
            if symbol.is_section_defined() && hidden {
                let target = symbol.value | u32::from(symbol.is_thumb_definition());
                if stored != target {
                    return fail(
                        Unsupported,
                        format!("{slot_what}: hidden symbol {} is not stored in its slot", symbol.name),
                    );
                }
                fixups.rebases.push(rebase);
                continue;
            }
            fixups.binds.push(Bind32 {
                source,
                address,
                segment,
                kind: FixupKind::Pointer,
                width: FIXUP_WIDTH,
                library: Some(library(context, symbol, &slot_what)?),
                symbol: symbol.name.clone(),
                addend: 0,
                weak_import: symbol.is_weak_reference(),
                lazy_offset: None,
            });
        }
    }
    Ok(())
}

/// Refuses anything but the plain 4-byte, not pc-relative `ARM_RELOC_VANILLA` word.
fn check_plain_word(relocation: &Relocation, what: &str) -> Result<()> {
    if relocation.kind != ARM_RELOCATION_VANILLA {
        return fail(
            Unsupported,
            format!("{what} has ARM relocation type {}", relocation.kind),
        );
    }
    if relocation.length != LENGTH_FOUR_BYTES || relocation.pc_relative {
        return fail(
            Unsupported,
            format!("{what} is not a plain 4-byte word (length code {})", relocation.length),
        );
    }
    Ok(())
}

/// The segment index holding the 4-byte slot at `address` and the word the file stores there.
///
/// The slot must sit wholly inside a writable segment; bytes past the file's part are zero.
fn writable_slot(context: &Context, address: u32, what: &str) -> Result<(usize, u32)> {
    let end = u64::from(address) + u64::from(FIXUP_WIDTH);
    let found = context
        .segments
        .iter()
        .enumerate()
        .find(|(_, segment)| u64::from(address) >= u64::from(segment.vm_address) && end <= segment.vm_end());
    let Some((index, segment)) = found else {
        return fail(OutOfRange, format!("{what}: slot {address:#x} is in no segment"));
    };
    if !segment.writable() {
        return fail(
            Unsupported,
            format!("{what}: slot {address:#x} is in read-only segment {}", segment.name),
        );
    }
    let offset_in_segment = address - segment.vm_address;
    let stored = if u64::from(offset_in_segment) + u64::from(FIXUP_WIDTH) <= u64::from(segment.file_size) {
        u32_le(
            context.data,
            u64::from(segment.file_offset) + u64::from(offset_in_segment),
            what,
        )?
    } else {
        0
    };
    Ok((index, stored))
}

fn symbol<'a>(context: &Context<'a>, number: u32, what: &str) -> Result<&'a Symbol32> {
    context.symbols.get(number as usize).map_or_else(
        || {
            fail(
                InvalidReference,
                format!("{what} names symbol {number} of {}", context.symbols.len()),
            )
        },
        Ok,
    )
}

/// Where dyld looks for `symbol`: this program for its own definitions, its two-level library, or
/// every image for flat-namespace programs.
fn library(context: &Context, symbol: &Symbol32, what: &str) -> Result<LibraryRef> {
    if symbol.is_section_defined() {
        return Ok(LibraryRef::SelfImage);
    }
    if context.flags & MH_TWOLEVEL == 0 {
        return Ok(LibraryRef::FlatLookup);
    }
    match symbol.library_ordinal() {
        SELF_LIBRARY_ORDINAL => Ok(LibraryRef::SelfImage),
        EXECUTABLE_ORDINAL => Ok(LibraryRef::MainExecutable),
        DYNAMIC_LOOKUP_ORDINAL => Ok(LibraryRef::FlatLookup),
        ordinal if usize::from(ordinal) <= context.dylib_count => Ok(LibraryRef::Dylib(u32::from(ordinal))),
        ordinal => fail(
            InvalidReference,
            format!(
                "{what}: library ordinal {ordinal} but only {} libraries",
                context.dylib_count
            ),
        ),
    }
}
