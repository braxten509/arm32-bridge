//! Top-level Mach-O32 parser, decoded image model, and query methods.
//!
//! Used by `crate::plan`, `crate::objc`, `src/iphone_32bit/loader.rs`, `ios/src/iphone_32bit/`,
//! and `examples/inspect.rs`, with all public items re-exported at the crate root. Depends on
//! `slice`, `records`, `commands`, `crate::error`, `crate::opcodes`, and `crate::read`.
//!
//! Programs without `LC_DYLD_INFO` take their fix-ups from the classic tables (`classic_relocations`).
//!
//! Main parts, in order: submodule declarations and re-exports, Mach-O header and load-command
//! constants, `Image32`, its parser entry points (`parse`, `parse_with`), and its query methods.

mod classic_relocations;
mod commands;
mod records;
mod slice;

pub use records::{
    ArmThreadState, ByteRange, Dylib, DylibKind, EncryptionInfo, Entry32, Section32, Segment32, Symbol32,
};
pub use slice::{choose_slice, ArmSubtype, SliceChoice, ThinSlice, CPU_TYPE_ARM};

use crate::error::ErrorKind::{Encrypted, InvalidReference, Malformed, NoMatchingSlice, Overflow, Unsupported};
use crate::error::{fail, Error, Result};
use crate::opcodes::{Bind32, LibraryRef, Rebase32, WeakDefinition};
use crate::read::{bytes, range, u32_le, u64_le};

use classic_relocations::read_classic_fixups;
use commands::{
    check_segments, command_string, read_dyld_info, read_dysymtab, read_segment, read_symbols, read_thread, DyldInfo,
};

/// Header flag: the program may be loaded at any page-aligned slide.
pub const MH_PIE: u32 = 0x0020_0000;

const MH_MAGIC: u32 = 0xFEED_FACE;
const MH_CIGAM: u32 = 0xCEFA_EDFE;
const MH_MAGIC_64: u32 = 0xFEED_FACF;
const MH_EXECUTE: u32 = 2;
const MH_DYLIB: u32 = 6;
const MH_BUNDLE: u32 = 8;
const HEADER_SIZE: u64 = 28;
const LC_REQUIRED_DYLD: u32 = 0x8000_0000;

const LC_SEGMENT: u32 = 0x1;
const LC_SYMTAB: u32 = 0x2;
const LC_THREAD: u32 = 0x4;
const LC_UNIXTHREAD: u32 = 0x5;
const LC_DYSYMTAB: u32 = 0xB;
const LC_LOAD_DYLIB: u32 = 0xC;
const LC_ID_DYLIB: u32 = 0xD;
const LC_ROUTINES: u32 = 0x11;
const LC_SEGMENT_64: u32 = 0x19;
const LC_LAZY_LOAD_DYLIB: u32 = 0x20;
const LC_ENCRYPTION_INFO: u32 = 0x21;
const LC_DYLD_INFO: u32 = 0x22;
const LC_LOAD_WEAK_DYLIB: u32 = 0x8000_0018;
const LC_REEXPORT_DYLIB: u32 = 0x8000_001F;
const LC_DYLD_INFO_ONLY: u32 = 0x8000_0022;
const LC_LOAD_UPWARD_DYLIB: u32 = 0x8000_0023;
const LC_MAIN: u32 = 0x8000_0028;
const LC_ENCRYPTION_INFO_64: u32 = 0x2C;

const MIN_COMMAND_SIZE: u64 = 8;
const SEGMENT_COMMAND_MIN_SIZE: u64 = 56;
const SYMTAB_COMMAND_MIN_SIZE: u64 = 24;
const DYSYMTAB_COMMAND_MIN_SIZE: u64 = 80;
const DYLIB_COMMAND_MIN_SIZE: u64 = 24;
const MAIN_COMMAND_MIN_SIZE: u64 = 24;
const DYLD_INFO_COMMAND_MIN_SIZE: u64 = 48;
const ENCRYPTION_COMMAND_MIN_SIZE: u64 = 20;

/// Commands that only describe the file (signatures, versions, tables for
/// tools). They are kept in [`Image32::other_commands`] but change nothing
/// about loading.
const DESCRIPTIVE_COMMANDS: &[u32] = &[
    0xE,         // LC_LOAD_DYLINKER
    0x1B,        // LC_UUID
    0x1D,        // LC_CODE_SIGNATURE
    0x1E,        // LC_SEGMENT_SPLIT_INFO
    0x24,        // LC_VERSION_MIN_MACOSX
    0x25,        // LC_VERSION_MIN_IPHONEOS
    0x26,        // LC_FUNCTION_STARTS
    0x27,        // LC_DYLD_ENVIRONMENT
    0x29,        // LC_DATA_IN_CODE
    0x2A,        // LC_SOURCE_VERSION
    0x2B,        // LC_DYLIB_CODE_SIGN_DRS
    0x2D,        // LC_LINKER_OPTION
    0x2E,        // LC_LINKER_OPTIMIZATION_HINT
    0x2F,        // LC_VERSION_MIN_TVOS
    0x30,        // LC_VERSION_MIN_WATCHOS
    0x31,        // LC_NOTE
    0x32,        // LC_BUILD_VERSION
    0x8000_001C, // LC_RPATH
];

/// A decoded 32-bit ARM program. Holds no file bytes; segment and section
/// offsets are relative to [`Image32::slice`] (see [`Image32::slice_bytes`]).
#[derive(Clone, Debug)]
pub struct Image32 {
    pub slice: ThinSlice,
    pub cpu_subtype: u32,
    pub file_type: u32,
    pub flags: u32,
    pub segments: Vec<Segment32>,
    pub dylibs: Vec<Dylib>,
    /// The install name of a library image (`LC_ID_DYLIB`).
    pub install_name: Option<String>,
    pub entry: Option<Entry32>,
    pub rebases: Vec<Rebase32>,
    /// Normal, then weak, then lazy records, each in stream order.
    pub binds: Vec<Bind32>,
    pub weak_definitions: Vec<WeakDefinition>,
    pub symbols: Vec<Symbol32>,
    /// Raw `LC_DYSYMTAB` indirect table (symbol indexes or LOCAL/ABS marks).
    pub indirect_symbols: Vec<u32>,
    /// The export trie, bounds-checked but not decoded.
    pub export_trie: Option<ByteRange>,
    pub encryption: Option<EncryptionInfo>,
    /// Load commands kept but not interpreted: (command, range in the slice).
    pub other_commands: Vec<(u32, ByteRange)>,
}

impl Image32 {
    pub fn parse(file: &[u8]) -> Result<Image32> {
        Self::parse_with(file, &SliceChoice::default())
    }

    pub fn parse_with(file: &[u8], choice: &SliceChoice) -> Result<Image32> {
        let slice = choose_slice(file, choice)?;
        let data = bytes(file, slice.file_offset, slice.size, "slice")?;
        let magic = u32_le(data, 0, "magic")?;
        match magic {
            MH_MAGIC => {}
            MH_MAGIC_64 => return fail(Unsupported, "64-bit Mach-O; this reader is for 32-bit images"),
            MH_CIGAM => return fail(Unsupported, "big-endian 32-bit Mach-O"),
            other => return fail(Malformed, format!("not a Mach-O file (magic {other:#x})")),
        }
        if u32_le(data, 4, "cpu type")? != CPU_TYPE_ARM {
            return fail(NoMatchingSlice, "not a 32-bit ARM image");
        }
        let cpu_subtype = u32_le(data, 8, "cpu subtype")?;
        if !slice.alternatives.is_empty() && ArmSubtype::from_raw(cpu_subtype) != slice.subtype {
            return fail(Malformed, "slice header disagrees with the universal header's subtype");
        }
        let file_type = u32_le(data, 12, "file type")?;
        if !matches!(file_type, MH_EXECUTE | MH_DYLIB | MH_BUNDLE) {
            return fail(
                Unsupported,
                format!("file type {file_type} (only programs, libraries and bundles)"),
            );
        }
        let command_count = u32_le(data, 16, "command count")?;
        let commands_size = u64::from(u32_le(data, 20, "command size")?);
        let flags = u32_le(data, 24, "header flags")?;
        range(data, HEADER_SIZE, commands_size, "load commands")?;
        let commands_end = HEADER_SIZE + commands_size;

        let mut image = Image32 {
            slice: slice.clone(),
            cpu_subtype,
            file_type,
            flags,
            segments: Vec::new(),
            dylibs: Vec::new(),
            install_name: None,
            entry: None,
            rebases: Vec::new(),
            binds: Vec::new(),
            weak_definitions: Vec::new(),
            symbols: Vec::new(),
            indirect_symbols: Vec::new(),
            export_trie: None,
            encryption: None,
            other_commands: Vec::new(),
        };
        let mut symtab: Option<[u32; 4]> = None;
        let mut dysymtab: Option<[u32; 18]> = None;
        let mut dyld_info: Option<DyldInfo> = None;
        let mut main: Option<(u64, u64)> = None;
        let mut thread: Option<ArmThreadState> = None;

        let mut at = HEADER_SIZE;
        for index in 0..command_count {
            let command = u32_le(data, at, "load command")?;
            let size = u64::from(u32_le(data, at + 4, "load command size")?);
            if size < MIN_COMMAND_SIZE || size % 4 != 0 {
                return fail(Malformed, format!("load command {index} has size {size}"));
            }
            let end = at + size;
            if end > commands_end {
                return fail(Malformed, format!("load command {index} runs past the command area"));
            }
            let body = &data[at as usize..end as usize];
            let need = |minimum: u64| -> Result<()> {
                if size < minimum {
                    return fail(
                        Malformed,
                        format!("load command {index} ({command:#x}) is shorter than {minimum}"),
                    );
                }
                Ok(())
            };
            match command {
                LC_SEGMENT => {
                    need(SEGMENT_COMMAND_MIN_SIZE)?;
                    image.segments.push(read_segment(body, index)?);
                }
                LC_SYMTAB => {
                    need(SYMTAB_COMMAND_MIN_SIZE)?;
                    if symtab.is_some() {
                        return fail(Malformed, "two LC_SYMTAB commands");
                    }
                    symtab = Some(std::array::from_fn(|word_index| {
                        u32_le(body, 8 + 4 * word_index as u64, "").unwrap()
                    }));
                }
                LC_DYSYMTAB => {
                    need(DYSYMTAB_COMMAND_MIN_SIZE)?;
                    if dysymtab.is_some() {
                        return fail(Malformed, "two LC_DYSYMTAB commands");
                    }
                    dysymtab = Some(std::array::from_fn(|word_index| {
                        u32_le(body, 8 + 4 * word_index as u64, "").unwrap()
                    }));
                }
                LC_LOAD_DYLIB | LC_LOAD_WEAK_DYLIB | LC_REEXPORT_DYLIB | LC_LOAD_UPWARD_DYLIB | LC_LAZY_LOAD_DYLIB => {
                    need(DYLIB_COMMAND_MIN_SIZE)?;
                    let kind = match command {
                        LC_LOAD_DYLIB => DylibKind::Normal,
                        LC_LOAD_WEAK_DYLIB => DylibKind::Weak,
                        LC_REEXPORT_DYLIB => DylibKind::Reexport,
                        LC_LOAD_UPWARD_DYLIB => DylibKind::Upward,
                        _ => DylibKind::Lazy,
                    };
                    image.dylibs.push(Dylib {
                        path: command_string(body, 8, index)?,
                        kind,
                        current_version: u32_le(body, 16, "")?,
                        compatibility_version: u32_le(body, 20, "")?,
                    });
                }
                LC_ID_DYLIB => {
                    need(DYLIB_COMMAND_MIN_SIZE)?;
                    image.install_name = Some(command_string(body, 8, index)?);
                }
                LC_MAIN => {
                    need(MAIN_COMMAND_MIN_SIZE)?;
                    if main.is_some() {
                        return fail(Malformed, "two LC_MAIN commands");
                    }
                    main = Some((u64_le(body, 8, "")?, u64_le(body, 16, "")?));
                }
                LC_UNIXTHREAD => {
                    if thread.is_some() {
                        return fail(Malformed, "two LC_UNIXTHREAD commands");
                    }
                    thread = Some(read_thread(body, index)?);
                }
                LC_DYLD_INFO | LC_DYLD_INFO_ONLY => {
                    need(DYLD_INFO_COMMAND_MIN_SIZE)?;
                    if dyld_info.is_some() {
                        return fail(Malformed, "two LC_DYLD_INFO commands");
                    }
                    let field = |field_index: u64| u32_le(body, 8 + 4 * field_index, "").unwrap();
                    dyld_info = Some(DyldInfo {
                        rebase: (field(0), field(1)),
                        bind: (field(2), field(3)),
                        weak: (field(4), field(5)),
                        lazy: (field(6), field(7)),
                        export: (field(8), field(9)),
                    });
                }
                LC_ENCRYPTION_INFO => {
                    need(ENCRYPTION_COMMAND_MIN_SIZE)?;
                    if image.encryption.is_some() {
                        return fail(Malformed, "two LC_ENCRYPTION_INFO commands");
                    }
                    let info = EncryptionInfo {
                        offset: u32_le(body, 8, "")?,
                        size: u32_le(body, 12, "")?,
                        id: u32_le(body, 16, "")?,
                    };
                    range(data, u64::from(info.offset), u64::from(info.size), "encrypted range")?;
                    if info.id != 0 {
                        return fail(Encrypted, format!("slice is encrypted (cryptid {})", info.id));
                    }
                    image.encryption = Some(info);
                }
                LC_SEGMENT_64 | LC_ENCRYPTION_INFO_64 => {
                    return fail(Malformed, format!("64-bit load command {command:#x} in a 32-bit image"))
                }
                LC_THREAD => return fail(Unsupported, "LC_THREAD (only LC_UNIXTHREAD or LC_MAIN)"),
                LC_ROUTINES => return fail(Unsupported, "LC_ROUTINES initializer"),
                other if DESCRIPTIVE_COMMANDS.contains(&other) || other & LC_REQUIRED_DYLD == 0 => {
                    // Kept for callers to see, never silently dropped. Unknown
                    // commands without the "dyld must understand" bit are safe
                    // for dyld to skip, so they are kept the same way.
                    image.other_commands.push((
                        other,
                        ByteRange {
                            offset: at as u32,
                            size: size as u32,
                        },
                    ));
                }
                other => {
                    return fail(
                        Unsupported,
                        format!("load command {other:#x} must be understood but is not handled"),
                    )
                }
            }
            at = end;
        }

        check_segments(&image.segments, data)?;

        let header_address = image.header_address();
        image.entry = match (main, thread) {
            (Some(_), Some(_)) => return fail(Malformed, "both LC_MAIN and LC_UNIXTHREAD"),
            (Some((entry_offset, stack_size)), None) => {
                let base =
                    header_address.ok_or_else(|| Error::new(Malformed, "no segment maps the header for LC_MAIN"))?;
                let address = u64::from(base)
                    .checked_add(entry_offset)
                    .filter(|&address| address <= u64::from(u32::MAX))
                    .ok_or_else(|| Error::new(Overflow, format!("LC_MAIN entry offset {entry_offset:#x} overflows")))?;
                Some(Entry32::Main {
                    address: address as u32,
                    entry_offset,
                    stack_size,
                })
            }
            (None, Some(state)) => Some(Entry32::UnixThread(state)),
            (None, None) => None,
        };
        match &image.entry {
            Some(entry) => {
                let code = entry.code_address();
                if !image
                    .segments
                    .iter()
                    .any(|segment| segment.executable() && segment.contains(code))
                {
                    return fail(
                        InvalidReference,
                        format!("entry {code:#x} is not inside a code segment"),
                    );
                }
            }
            None if file_type == MH_EXECUTE => return fail(Malformed, "program has no LC_MAIN or LC_UNIXTHREAD"),
            None => {}
        }

        if let Some([symbol_offset, count, string_offset, string_size]) = symtab {
            image.symbols = read_symbols(
                data,
                symbol_offset,
                count,
                string_offset,
                string_size,
                image.section_count(),
            )?;
        }
        let mut classic_tables = None;
        if let Some(fields) = dysymtab {
            let (indirect_symbols, tables) = read_dysymtab(data, &fields, image.symbols.len())?;
            image.indirect_symbols = indirect_symbols;
            classic_tables = Some(tables);
        }
        let has_classic_relocations = classic_tables
            .as_ref()
            .is_some_and(|tables| tables.external.1 != 0 || tables.local.1 != 0);

        match dyld_info {
            Some(_) if has_classic_relocations => {
                return fail(
                    Unsupported,
                    "classic relocations next to LC_DYLD_INFO (only one kind of link table)",
                )
            }
            Some(info) => {
                let decoded = read_dyld_info(&image.segments, image.dylibs.len(), data, &info)?;
                image.rebases = decoded.rebases;
                image.binds = decoded.binds;
                image.weak_definitions = decoded.weak_definitions;
                image.export_trie = decoded.export_trie;
            }
            // iPhone OS 2.x-3.0 programs: the classic tables in LC_DYSYMTAB, as dyld read them then.
            None if !image.dylibs.is_empty() || classic_tables.is_some() => {
                let tables = classic_tables.ok_or_else(|| {
                    Error::new(
                        Unsupported,
                        "imports without LC_DYLD_INFO or LC_DYSYMTAB (chained fix-ups)",
                    )
                })?;
                let classic = read_classic_fixups(
                    data,
                    &image.segments,
                    &image.symbols,
                    &image.indirect_symbols,
                    &tables,
                    (file_type, flags),
                    image.dylibs.len(),
                )?;
                image.rebases = classic.rebases;
                image.binds = classic.binds;
            }
            None => {}
        }
        Ok(image)
    }

    /// The chosen slice's bytes inside the original file.
    pub fn slice_bytes<'a>(&self, file: &'a [u8]) -> Result<&'a [u8]> {
        bytes(file, self.slice.file_offset, self.slice.size, "slice")
    }

    /// The decoded export trie (empty if the image has none). `file` is the
    /// whole file the image was parsed from.
    pub fn exports(&self, file: &[u8]) -> Result<Vec<crate::Export32>> {
        match self.export_trie {
            Some(trie) => {
                let slice = self.slice_bytes(file)?;
                crate::decode_export_trie(bytes(
                    slice,
                    u64::from(trie.offset),
                    u64::from(trie.size),
                    "export trie",
                )?)
            }
            None => Ok(Vec::new()),
        }
    }

    /// Unslid address of the header (the segment mapping file offset 0);
    /// export offsets count from here.
    pub fn header_address(&self) -> Option<u32> {
        self.segments
            .iter()
            .find(|segment| segment.file_offset == 0 && segment.file_size > 0)
            .map(|segment| segment.vm_address)
    }

    pub fn is_pie(&self) -> bool {
        self.flags & MH_PIE != 0
    }

    /// dyld may load this image at a slide: programs only with `MH_PIE`,
    /// libraries and bundles always.
    pub fn can_slide(&self) -> bool {
        self.is_pie() || matches!(self.file_type, MH_DYLIB | MH_BUNDLE)
    }

    pub fn segment(&self, name: &str) -> Option<&Segment32> {
        self.segments.iter().find(|segment| segment.name == name)
    }

    pub fn section(&self, segment_name: &str, name: &str) -> Option<&Section32> {
        self.segments
            .iter()
            .flat_map(|segment| segment.sections.iter())
            .find(|section| section.segment_name == segment_name && section.name == name)
    }

    pub fn section_containing(&self, address: u32) -> Option<&Section32> {
        self.segments
            .iter()
            .flat_map(|segment| segment.sections.iter())
            .find(|section| section.contains(address))
    }

    pub fn dylib(&self, library: LibraryRef) -> Option<&Dylib> {
        match library {
            LibraryRef::Dylib(ordinal) => self.dylibs.get(ordinal as usize - 1),
            _ => None,
        }
    }

    fn section_count(&self) -> usize {
        self.segments.iter().map(|segment| segment.sections.len()).sum()
    }
}
