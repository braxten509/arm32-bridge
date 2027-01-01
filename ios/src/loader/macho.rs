//! 64-bit ARM Mach-O parser: segments, sections, libraries, fix-ups, symbols, exports and entry.
//!
//! Used by `super::load` and `super::mapping` (to map and fix up 64-bit iPhone programs and
//! the libraries they ship) and `ios/src/main.rs` (`fixups` command). Uses `byte_reader`, the
//! fix-up readers and `macho_checks` (refusing damaged files). Pure Rust, so it runs on PC
//! and phone.
//!
//! Main parts, in order: Mach-O magic and load-command constants, `Error` and image types,
//! `thin_arm64` fat-binary slice picker, `Image::parse`, symbol and stub-name readers.

use std::collections::HashMap;
use std::fmt;

use super::byte_reader::{fixed_name, slice, u32_be, u32_le, u64_le};
use super::export_trie::{self, Export};
use super::{chained_fixups, macho_checks, opcode_fixups};

const FAT_MAGIC: u32 = 0xCAFE_BABE;
const MH_MAGIC_64: u32 = 0xFEED_FACF;
const CPU_TYPE_ARM64: u32 = 0x0100_000C;
/// The arm64e processor, whose programs sign their pointers.
const CPU_SUBTYPE_SIGNED_POINTERS: u32 = 2;
/// The high byte of a processor subtype holds capability bits.
const CPU_SUBTYPE_MASK: u32 = 0x00FF_FFFF;

pub const FILE_TYPE_EXECUTABLE: u32 = 0x2;
const LC_SYMTAB: u32 = 0x2;
const LC_DYSYMTAB: u32 = 0xB;
const LC_LOAD_DYLIB: u32 = 0xC;
const LC_ID_DYLIB: u32 = 0xD;
const LC_SEGMENT_64: u32 = 0x19;
const LC_LOAD_WEAK_DYLIB: u32 = 0x8000_0018;
const LC_RPATH: u32 = 0x8000_001C;
const LC_REEXPORT_DYLIB: u32 = 0x8000_001F;
const LC_LAZY_LOAD_DYLIB: u32 = 0x20;
const LC_LOAD_UPWARD_DYLIB: u32 = 0x8000_0023;
const LC_DYLD_EXPORTS_TRIE: u32 = 0x8000_0033;
const LC_DYLD_CHAINED_FIXUPS: u32 = 0x8000_0034;
const LC_DYLD_INFO: u32 = 0x22;
const LC_DYLD_INFO_ONLY: u32 = 0x8000_0022;
const LC_MAIN: u32 = 0x8000_0028;
const LC_ENCRYPTION_INFO_64: u32 = 0x2C;

/// Section types (the low byte of a section's flags).
pub const SECTION_TYPE_MASK: u32 = 0xFF;
pub const SECTION_LAZY_SYMBOL_POINTERS: u32 = 0x7;
pub const SECTION_SYMBOL_STUBS: u32 = 0x8;
pub const SECTION_INITIALIZER_POINTERS: u32 = 0x9;
pub const SECTION_THREAD_LOCAL_REGULAR: u32 = 0x11;
pub const SECTION_THREAD_LOCAL_ZEROFILL: u32 = 0x12;
pub const SECTION_THREAD_LOCAL_VARIABLES: u32 = 0x13;
pub const SECTION_THREAD_LOCAL_INITIALIZERS: u32 = 0x15;
pub const SECTION_INITIALIZER_OFFSETS: u32 = 0x16;

#[derive(Debug)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Debug)]
pub struct Section {
    pub name: String,
    pub segment: String,
    pub address: u64,
    pub size: u64,
    pub file_offset: u32,
    /// Alignment as a power of two.
    pub alignment: u32,
    pub flags: u32,
    /// For stubs and symbol pointers: first entry in the indirect symbol table.
    pub reserved1: u32,
    /// For stubs: the size of one stub.
    pub reserved2: u32,
}

#[derive(Clone, Debug)]
pub struct Segment {
    pub name: String,
    pub vm_address: u64,
    pub vm_size: u64,
    pub file_offset: u64,
    pub file_size: u64,
    pub initial_protection: u32,
    pub sections: Vec<Section>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BindKind {
    Normal,
    Lazy,
    Weak,
}

#[derive(Clone, Debug)]
pub struct Bind {
    pub kind: BindKind,
    pub address: u64,
    /// 1-based library number, 0 = this program, negative = special lookups.
    pub library_ordinal: i64,
    pub symbol: String,
    pub addend: i64,
    pub weak_import: bool,
}

#[derive(Clone, Debug)]
pub struct Symbol {
    pub name: String,
    pub address: u64,
    pub kind: u8,
    pub description: u16,
}

/// How a program names a library it needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryKind {
    Normal,
    /// May be missing: its names are then left empty.
    Weak,
    /// Its names are also offered as this file's own.
    Reexport,
    /// Its start-up code may run after this file's (they need each other).
    Upward,
}

pub struct Image {
    /// The thin 64-bit ARM file (copied out of a universal file if needed).
    pub data: Vec<u8>,
    pub file_type: u32,
    pub segments: Vec<Segment>,
    /// Libraries in the order their numbers count (number 1 is the first).
    pub libraries: Vec<String>,
    pub library_kinds: Vec<LibraryKind>,
    /// The name other files load this library by (dylibs only).
    pub install_name: Option<String>,
    /// Folders "@rpath" may stand for, as written (LC_RPATH).
    pub search_folders: Vec<String>,
    pub entry_offset: Option<u64>,
    pub rebases: Vec<u64>,
    pub binds: Vec<Bind>,
    pub symbols: Vec<Symbol>,
    /// Names offered to other files (empty for a file without an export list).
    pub exports: HashMap<String, Export>,
    /// Imports reached through call stubs, so known to be functions.
    pub stub_names: Vec<String>,
    /// Whether the file uses the chained fix-up format.
    pub chained: bool,
    pub encrypted: bool,
}

/// Picks the 64-bit ARM part out of a universal file, or takes a thin file as is. An
/// arm64e part is taken only when there is no plain arm64 one: its signed pointers are not
/// what a game built for every iPhone runs.
pub fn thin_arm64(file: &[u8]) -> Result<Vec<u8>, Error> {
    if file.len() >= 4 && u32_be(file, 0)? == FAT_MAGIC {
        let count = u32_be(file, 4)? as usize;
        let mut chosen = None;
        for index in 0..count {
            let entry = 8 + index * 20;
            if u32_be(file, entry)? != CPU_TYPE_ARM64 {
                continue;
            }
            let plain = u32_be(file, entry + 4)? & CPU_SUBTYPE_MASK != CPU_SUBTYPE_SIGNED_POINTERS;
            if plain || chosen.is_none() {
                chosen = Some(entry);
            }
            if plain {
                break;
            }
        }
        let Some(entry) = chosen else {
            return fail("this program has no 64-bit ARM part");
        };
        let offset = u32_be(file, entry + 8)? as usize;
        let size = u32_be(file, entry + 12)? as usize;
        let end = offset
            .checked_add(size)
            .filter(|&end| end <= file.len())
            .ok_or_else(|| Error("64-bit part lies outside the file".into()))?;
        return Ok(file[offset..end].to_vec());
    }
    if file.len() >= 8 && u32_le(file, 0)? == MH_MAGIC_64 && u32_le(file, 4)? == CPU_TYPE_ARM64 {
        return Ok(file.to_vec());
    }
    fail("not a 64-bit ARM iPhone program")
}

impl Image {
    pub fn parse(file: &[u8]) -> Result<Image, Error> {
        let mut data = thin_arm64(file)?;
        let file_type = u32_le(&data, 12)?;
        let command_count = u32_le(&data, 16)? as usize;
        let mut image = Image {
            data: Vec::new(),
            file_type,
            segments: Vec::new(),
            libraries: Vec::new(),
            library_kinds: Vec::new(),
            install_name: None,
            search_folders: Vec::new(),
            entry_offset: None,
            rebases: Vec::new(),
            binds: Vec::new(),
            symbols: Vec::new(),
            exports: HashMap::new(),
            stub_names: Vec::new(),
            chained: false,
            encrypted: false,
        };
        let mut dyld_info = None;
        let mut symtab = None;
        let mut indirect_symbols = None;
        let mut relocations = 0;
        let mut chained = None;
        let mut export_list = None;
        let mut offset = 32usize;
        for _ in 0..command_count {
            let command = u32_le(&data, offset)?;
            let size = u32_le(&data, offset + 4)? as usize;
            if size < 8 {
                return fail("broken load command");
            }
            match command {
                LC_SEGMENT_64 => image.segments.push(read_segment(&data, offset)?),
                LC_LOAD_DYLIB | LC_LOAD_WEAK_DYLIB | LC_REEXPORT_DYLIB | LC_LOAD_UPWARD_DYLIB | LC_LAZY_LOAD_DYLIB => {
                    image.libraries.push(command_string(&data, offset, size)?);
                    image.library_kinds.push(match command {
                        LC_LOAD_WEAK_DYLIB => LibraryKind::Weak,
                        LC_REEXPORT_DYLIB => LibraryKind::Reexport,
                        LC_LOAD_UPWARD_DYLIB => LibraryKind::Upward,
                        _ => LibraryKind::Normal,
                    });
                }
                LC_ID_DYLIB => image.install_name = Some(command_string(&data, offset, size)?),
                LC_RPATH => image.search_folders.push(command_string(&data, offset, size)?),
                LC_MAIN => image.entry_offset = Some(u64_le(&data, offset + 8)?),
                LC_DYLD_INFO | LC_DYLD_INFO_ONLY => {
                    let mut fields = [0u32; 10];
                    for (index, field) in fields.iter_mut().enumerate() {
                        *field = u32_le(&data, offset + 8 + index * 4)?;
                    }
                    dyld_info = Some(fields);
                }
                LC_DYLD_CHAINED_FIXUPS => chained = Some((u32_le(&data, offset + 8)?, u32_le(&data, offset + 12)?)),
                LC_DYLD_EXPORTS_TRIE => export_list = Some((u32_le(&data, offset + 8)?, u32_le(&data, offset + 12)?)),
                LC_SYMTAB => {
                    symtab = Some([
                        u32_le(&data, offset + 8)?,
                        u32_le(&data, offset + 12)?,
                        u32_le(&data, offset + 16)?,
                        u32_le(&data, offset + 20)?,
                    ])
                }
                LC_DYSYMTAB => {
                    indirect_symbols = Some((u32_le(&data, offset + 56)?, u32_le(&data, offset + 60)?));
                    relocations = u32_le(&data, offset + 68)?.saturating_add(u32_le(&data, offset + 76)?);
                }
                LC_ENCRYPTION_INFO_64 => image.encrypted = u32_le(&data, offset + 16)? != 0,
                _ => {}
            }
            offset += size;
        }

        // Everything after this follows the segments, so they are checked first.
        macho_checks::segments(&image, data.len())?;

        if let Some(info) = dyld_info {
            let list = slice(&data, info[0], info[1])?;
            image.rebases = opcode_fixups::read_rebases(&image.segments, list, data.len() / 8)?;
            for (at, kind) in [(2, BindKind::Normal), (4, BindKind::Weak), (6, BindKind::Lazy)] {
                let list = slice(&data, info[at], info[at + 1])?;
                opcode_fixups::read_binds(&image.segments, list, kind, data.len() / 8, &mut image.binds)?;
            }
            export_list = export_list.or(Some((info[8], info[9])));
        }
        if let Some([symbol_offset, count, string_offset, string_size]) = symtab {
            image.symbols = read_symbols(&data, symbol_offset, count, string_offset, string_size)?;
        }
        if let Some((export_offset, export_size)) = export_list {
            image.exports = export_trie::read(slice(&data, export_offset, export_size)?)?;
        }
        if let Some((chain_offset, chain_size)) = chained {
            if let (Some(table), Some(symtab)) = (indirect_symbols, symtab) {
                image.stub_names = read_stub_names(&data, &image.segments, table, symtab)?;
            }
            let blob = slice(&data, chain_offset, chain_size)?.to_vec();
            let base = image.base_address();
            chained_fixups::read(
                &mut data,
                &image.segments,
                base,
                &blob,
                &mut image.rebases,
                &mut image.binds,
            )?;
            image.chained = true;
        } else if dyld_info.is_none() && relocations != 0 {
            // (A library with nothing to patch, such as a Flutter game's own code, has no lists.)
            return fail("this program has old relocations instead of dyld fix-up lists");
        }
        macho_checks::fixups(&image.segments, &image.rebases, &image.binds)?;
        image.data = data;
        Ok(image)
    }

    pub fn section(&self, segment: &str, name: &str) -> Option<&Section> {
        self.segments
            .iter()
            .flat_map(|seg| seg.sections.iter())
            .find(|section| section.segment == segment && section.name == name)
    }

    /// The program's lowest address (start of its first mapped segment).
    pub fn base_address(&self) -> u64 {
        self.segments
            .iter()
            .filter(|segment| segment.name != "__PAGEZERO")
            .map(|segment| segment.vm_address)
            .min()
            .unwrap_or(0)
    }

    pub fn library_name(&self, ordinal: i64) -> String {
        match ordinal {
            0 => "self".into(),
            -1 => "main program".into(),
            -2 => "flat lookup".into(),
            -3 => "weak lookup".into(),
            index if index > 0 => self
                .libraries
                .get(index as usize - 1)
                .map(|path| path.rsplit('/').next().unwrap_or(path).to_string())
                .unwrap_or_else(|| format!("library {index}")),
            other => format!("special {other}"),
        }
    }

    /// The section holding an address, as "segment section".
    pub fn section_of(&self, address: u64) -> Option<&Section> {
        self.segments
            .iter()
            .flat_map(|segment| segment.sections.iter())
            .find(|section| address >= section.address && address < section.address + section.size)
    }
}

fn fail<T>(message: impl Into<String>) -> Result<T, Error> {
    Err(Error(message.into()))
}

fn read_segment(data: &[u8], offset: usize) -> Result<Segment, Error> {
    let section_count = u32_le(data, offset + 64)? as usize;
    let mut sections = Vec::new();
    for index in 0..section_count {
        let at = offset + 72 + index * 80;
        sections.push(Section {
            name: fixed_name(data, at)?,
            segment: fixed_name(data, at + 16)?,
            address: u64_le(data, at + 32)?,
            size: u64_le(data, at + 40)?,
            file_offset: u32_le(data, at + 48)?,
            alignment: u32_le(data, at + 52)?,
            flags: u32_le(data, at + 64)?,
            reserved1: u32_le(data, at + 68)?,
            reserved2: u32_le(data, at + 72)?,
        });
    }
    Ok(Segment {
        name: fixed_name(data, offset + 8)?,
        vm_address: u64_le(data, offset + 24)?,
        vm_size: u64_le(data, offset + 32)?,
        file_offset: u64_le(data, offset + 40)?,
        file_size: u64_le(data, offset + 48)?,
        initial_protection: u32_le(data, offset + 60)?,
        sections,
    })
}

/// The text of a load command that names a library or folder (its place is the third word).
fn command_string(data: &[u8], offset: usize, size: usize) -> Result<String, Error> {
    let name_offset = u32_le(data, offset + 8)? as usize;
    let raw = data
        .get(offset + name_offset..offset + size)
        .ok_or_else(|| Error("broken library name".into()))?;
    let end = raw.iter().position(|&byte| byte == 0).unwrap_or(raw.len());
    Ok(String::from_utf8_lossy(&raw[..end]).into_owned())
}

/// The names the call stubs lead to, from the indirect symbol table.
fn read_stub_names(
    data: &[u8],
    segments: &[Segment],
    (table_offset, table_count): (u32, u32),
    [symbol_offset, symbol_count, string_offset, string_size]: [u32; 4],
) -> Result<Vec<String>, Error> {
    let strings = slice(data, string_offset, string_size)?;
    let mut names = Vec::new();
    for section in segments.iter().flat_map(|segment| &segment.sections) {
        if section.flags & SECTION_TYPE_MASK != SECTION_SYMBOL_STUBS || section.reserved2 == 0 {
            continue;
        }
        for index in 0..section.size / u64::from(section.reserved2) {
            let entry = u64::from(section.reserved1) + index;
            if entry >= u64::from(table_count) {
                break;
            }
            let symbol = u32_le(data, table_offset as usize + entry as usize * 4)?;
            if symbol >= symbol_count {
                continue;
            }
            let name_index = u32_le(data, symbol_offset as usize + symbol as usize * 16)? as usize;
            if let Some(rest) = strings.get(name_index..) {
                let end = rest.iter().position(|&byte| byte == 0).unwrap_or(rest.len());
                names.push(String::from_utf8_lossy(&rest[..end]).into_owned());
            }
        }
    }
    Ok(names)
}

fn read_symbols(
    data: &[u8],
    symbol_offset: u32,
    count: u32,
    string_offset: u32,
    string_size: u32,
) -> Result<Vec<Symbol>, Error> {
    let strings = slice(data, string_offset, string_size)?;
    let mut out = Vec::new();
    for index in 0..count as usize {
        let at = symbol_offset as usize + index * 16;
        let name_index = u32_le(data, at)? as usize;
        let kind = *data.get(at + 4).ok_or_else(|| Error("symbol table cut short".into()))?;
        let description = u32_le(data, at + 4)? >> 16;
        let value = u64_le(data, at + 8)?;
        // Only defined symbols in a section (N_SECT) and not debug entries.
        if kind & 0xE0 != 0 || kind & 0x0E != 0x0E {
            continue;
        }
        let name = match strings.get(name_index..) {
            Some(rest) => {
                let end = rest.iter().position(|&byte| byte == 0).unwrap_or(rest.len());
                String::from_utf8_lossy(&rest[..end]).into_owned()
            }
            None => continue,
        };
        out.push(Symbol {
            name,
            address: value,
            kind,
            description: description as u16,
        });
    }
    out.sort_by_key(|symbol| symbol.address);
    Ok(out)
}
