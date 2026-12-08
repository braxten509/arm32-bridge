//! Loads a 32-bit Apple Mach-O program into guest memory and prepares its initial dyld state.
//!
//! Re-exported from `src/iphone_32bit/mod.rs` for `gamebridge-ios` and `src/main.rs`. Uses
//! `guest32_image`, `crate::engine::memory`, `crate::engine::runtime`, and the import registry
//! in `super`.
//!
//! Main parts, in order: load and start types (`Program`, `Loaded`, `BindTarget`, `Provided`,
//! `Start`), planning and loading (`slice_choice`, `prepare`, `load`, `bind_target`), and start-up
//! execution (`startup_words`, `initializers`, `run_initializers`, `start_block`, `start_state`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use guest32_image::{
    Bind32, BindSource, DylibKind, Entry32, ExportKind, FixupKind, Image32, LibraryRef, LoadPlan, SliceChoice,
};

use crate::engine::log;
use crate::engine::memory::{self, MemoryLayout, PAGE};
use crate::engine::runtime::{self, Uc};

use super::{data_address, plain_symbol_name, provides_data, provides_function, unknown_data, STUB_BASE};

/// Mach-O header flag indicating imports name a specific library.
const TWO_LEVEL_NAMESPACE: u32 = 0x80;
/// Mach-O private-external symbol bit (`N_PEXT`).
const PRIVATE_EXTERNAL_SYMBOL: u8 = 0x10;
/// Mach-O section type for `__mod_init_func` constructor pointers (`S_MOD_INIT_FUNC_POINTERS`).
const MOD_INIT_FUNC_SECTION_TYPE: u8 = 0x9;

/// A program parsed and planned, before guest memory exists.
pub struct Program {
    pub file: Vec<u8>,
    pub image: Image32,
    pub plan: LoadPlan,
    pub layout: MemoryLayout,
}

/// Summary of what loading did, for the startup report.
#[derive(Default)]
pub struct Loaded {
    pub rebases: usize,
    pub binds_to_stubs: usize,
    pub binds_to_self: usize,
    /// Binds to exports of loaded guest libraries (libz, libc++).
    pub binds_to_libraries: usize,
    /// Binds to registered or unknown data.
    pub binds_to_data: usize,
    /// Weak imports bound to 0.
    pub weak_missing: usize,
    pub stubs: usize,
    /// Imported functions nothing provides (C names, sorted).
    pub missing_functions: Vec<String>,
    /// Imported data nothing provides (given 64 zero bytes each; C names, sorted).
    pub missing_data: Vec<String>,
    /// Weak imports left 0.
    pub weak_left_empty: Vec<String>,
}

/// Where one bind points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindTarget {
    /// The program's own definition (slid, bit 0 = Thumb).
    Program(u32),
    /// An export of a loaded guest library.
    Library(u32),
    /// Registered data (`register_data`).
    Data,
    /// Data nothing provides: 64 zero bytes of its own.
    UnknownData,
    /// A weak import nothing provides: dyld writes 0 (plus the addend).
    Missing,
    /// A function's stand-in in the stub area (registered, or one that stops when called).
    StandIn,
}

/// What the bridge has for one imported name.
#[derive(Clone, Copy, Debug, Default)]
pub struct Provided {
    /// A loaded guest library exports it at this address.
    pub library: Option<u32>,
    /// Registered as data.
    pub data: bool,
    /// Registered as a function.
    pub function: bool,
    /// Some lazy bind uses the name: the program calls it, so it is a function.
    pub called_lazily: bool,
}

/// How the program was started and where.
pub struct Start {
    pub pc: u32,
    pub registers: [u32; 13],
    pub sp: u32,
    pub kind: &'static str,
    /// The argv, envp and apple lists on the start stack (start-up functions get them too).
    pub argv: u32,
    pub envp: u32,
    pub apple: u32,
}

pub fn slice_choice(arch: Option<&str>) -> Result<SliceChoice, String> {
    use guest32_image::ArmSubtype::*;
    let preference = match arch {
        None => return Ok(SliceChoice::default()),
        Some("armv7") => vec![V7],
        Some("armv7s") => vec![V7S],
        Some("armv6") => vec![V6],
        Some(other) => return Err(format!("unknown --arch {other} (armv7, armv7s or armv6)")),
    };
    Ok(SliceChoice { preference })
}

/// Reads and plans the program and works out the memory layout around it.
///
/// Nothing is mapped into guest memory yet.
pub fn prepare(path: &Path, choice: &SliceChoice) -> Result<Program, String> {
    let file = std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let image = Image32::parse_with(&file, choice).map_err(|error| error.to_string())?;
    // The program goes below the heap; everything else the runtime uses is above it.
    let window = guest32_image::AddressRange::new(u64::from(PAGE), u64::from(memory::HEAP_BASE));
    let planner = guest32_image::MemoryLayout {
        mapped: window,
        code: window,
        reserved: Vec::new(),
        page_size: PAGE,
        allow_slide: true,
    };
    let plan = guest32_image::plan_load(&image, &planner).map_err(|error| error.to_string())?;
    let layout = MemoryLayout::with_program(&program_regions(&image, &plan), STUB_BASE, memory::STUB_SIZE)?;
    Ok(Program {
        file,
        image,
        plan,
        layout,
    })
}

/// Plans a bundled library after the main program and reserves its mapping before runtime setup.
pub fn prepare_library(program: &mut Program, file: &[u8]) -> Result<Program, String> {
    let image = Image32::parse_with(file, &SliceChoice::default()).map_err(|error| error.to_string())?;
    let window = guest32_image::AddressRange::new(program.plan.span.end, u64::from(memory::HEAP_BASE));
    let planner = guest32_image::MemoryLayout {
        mapped: window,
        code: window,
        reserved: Vec::new(),
        page_size: PAGE,
        allow_slide: true,
    };
    let plan = guest32_image::plan_library(&image, &planner).map_err(|error| error.to_string())?;
    let mut regions = program_regions(&program.image, &program.plan);
    regions.extend(program_regions(&image, &plan));
    program.layout = MemoryLayout::with_program(&regions, STUB_BASE, memory::STUB_SIZE)?;
    Ok(Program {
        file: file.to_vec(),
        image,
        plan,
        layout: program.layout.clone(),
    })
}

/// Binds a bundled library and publishes its exported guest addresses.
pub fn load_library(uc: &mut Uc, library: &Program) -> Result<Loaded, String> {
    let loaded = load(library)?;
    {
        let mut shared = runtime::shared();
        let exports: HashMap<_, _> = exported_definitions(library)?
            .into_iter()
            .map(|(name, address)| (plain_symbol_name(&name).to_owned(), address))
            .collect();
        if let Some(install_name) = &library.image.install_name {
            shared.macho_exports.insert(install_name.clone(), exports.clone());
        }
        for (name, address) in exports {
            shared.guest_exports.entry(name).or_insert(address);
        }
    }
    for initializer in initializers(library) {
        runtime::call_guest(uc, initializer, &[])?;
    }
    Ok(loaded)
}

/// Copies the segments in, applies rebases, and points binds at their targets.
///
/// Requires `runtime::init` to have been run with `program.layout`.
pub fn load(program: &Program) -> Result<Loaded, String> {
    let guest_memory = runtime::mem();
    let slice = program
        .image
        .slice_bytes(&program.file)
        .map_err(|error| error.to_string())?;
    for segment in &program.plan.segments {
        let start = segment.file_offset as usize;
        let bytes = slice
            .get(start..start + segment.file_size as usize)
            .ok_or_else(|| format!("segment {} lies outside the file", segment.name))?;
        // Fresh guest memory is zero, which covers each segment's zero-fill tail.
        guest_memory.write_bytes(segment.start, bytes);
    }
    let slide = program.plan.slide;
    let exports = exported_definitions(program)?;
    let lazily_bound: HashSet<&str> = program
        .image
        .binds
        .iter()
        .filter(|bind| bind.source == BindSource::Lazy)
        .map(|bind| plain_symbol_name(&bind.symbol))
        .collect();
    let mut loaded = Loaded::default();
    let mut missing_functions = BTreeSet::new();
    let mut missing_data = BTreeSet::new();
    let mut weak_left_empty = BTreeSet::new();
    for fixup in &program.plan.fixups {
        let at = fixup.guest_address;
        match fixup.action {
            guest32_image::FixupAction::Rebase(_) => {
                let value = guest_memory.read_u32(at);
                // A pc-relative word to something outside the program moves the other way.
                let fixed = if fixup.kind == FixupKind::TextPcrel32 {
                    value.wrapping_sub(slide)
                } else {
                    value.wrapping_add(slide)
                };
                guest_memory.write_u32(at, fixed);
                loaded.rebases += 1;
            }
            guest32_image::FixupAction::Bind(index) => {
                let mut bind = std::borrow::Cow::Borrowed(&program.image.binds[index]);
                let weak_library = bind
                    .library
                    .and_then(|library| program.image.dylib(library))
                    .is_some_and(|dylib| dylib.kind == DylibKind::Weak);
                if program.image.flags & TWO_LEVEL_NAMESPACE == 0 && matches!(bind.library, Some(LibraryRef::Dylib(_)))
                {
                    bind.to_mut().library = Some(LibraryRef::FlatLookup);
                }
                let bind = bind.as_ref();
                let name = plain_symbol_name(&bind.symbol);
                let library_export = library_export(&program.image, bind, name);
                let provided = Provided {
                    library: library_export,
                    data: provides_data(name),
                    function: provides_function(name),
                    called_lazily: lazily_bound.contains(name),
                };
                let target = match bind_target(&exports, bind, weak_library, &provided) {
                    BindTarget::Program(address) => {
                        loaded.binds_to_self += 1;
                        address
                    }
                    BindTarget::Library(address) => {
                        loaded.binds_to_libraries += 1;
                        address
                    }
                    BindTarget::Missing => {
                        loaded.weak_missing += 1;
                        weak_left_empty.insert(name.to_string());
                        0
                    }
                    BindTarget::Data => {
                        loaded.binds_to_data += 1;
                        data_address(name)
                            .ok_or_else(|| format!("data import {name} was registered but made nothing"))?
                    }
                    BindTarget::UnknownData => {
                        loaded.binds_to_data += 1;
                        missing_data.insert(name.to_string());
                        unknown_data(name)
                    }
                    BindTarget::StandIn => {
                        loaded.binds_to_stubs += 1;
                        if !provided.function {
                            if bind.weak_import || weak_library {
                                loaded.weak_missing += 1;
                                weak_left_empty.insert(name.to_string());
                            } else {
                                missing_functions.insert(name.to_string());
                            }
                        }
                        runtime::stub_for(name)
                    }
                };
                let value = target.wrapping_add(bind.addend as u32);
                let word = if fixup.kind == FixupKind::TextPcrel32 {
                    value.wrapping_sub(at.wrapping_add(4))
                } else {
                    value
                };
                guest_memory.write_u32(at, word);
            }
        }
    }
    loaded.stubs = runtime::stubs().len();
    loaded.missing_functions = missing_functions.into_iter().collect();
    loaded.missing_data = missing_data.into_iter().collect();
    loaded.weak_left_empty = weak_left_empty.into_iter().collect();
    // Bytes of segments that can't be written never change: translated code may treat them as constants.
    for segment in &program.plan.segments {
        if !program.image.segments[segment.segment].writable() {
            memory::add_fixed(segment.start, segment.start + segment.size);
        }
    }
    Ok(loaded)
}

/// Resolves where one bind points.
///
/// Publishes the main image's definitions for libraries importing from the executable.
pub fn publish_main_exports(program: &Program) -> Result<(), String> {
    let exports = exported_definitions(program)?
        .into_iter()
        .map(|(name, address)| (plain_symbol_name(&name).to_owned(), address))
        .collect();
    runtime::shared().macho_exports.insert(String::new(), exports);
    Ok(())
}

fn library_export(image: &Image32, bind: &Bind32, name: &str) -> Option<u32> {
    let shared = runtime::shared();
    // The bundled Mach-O library the bind names, when one was loaded under that name.
    let named = match bind.library {
        Some(LibraryRef::SelfImage) => return None,
        Some(LibraryRef::MainExecutable) => shared.macho_exports.get(""),
        Some(library @ LibraryRef::Dylib(_)) => image
            .dylib(library)
            .and_then(|dylib| shared.macho_exports.get(&dylib.path)),
        _ => None,
    };
    match named {
        // Two-level namespace: only the named library's own exports count.
        Some(exports) => exports.get(name).copied(),
        // System libraries (libSystem, libc++) are stood in for by the runtime libraries,
        // which are not loaded under Apple's library names, so look them up by symbol alone.
        None => shared.guest_exports.get(name).copied(),
    }
}

/// Chooses the address or stand-in for a Mach-O import.
///
/// Weak binds coalesce to the program's own definition. Self and flat lookup also check there
/// first. Next come loaded guest library exports,
/// registered data, and registered functions.
///
/// A weak import (flag or `LC_LOAD_WEAK_DYLIB`) that nothing provides resolves to 0 for normal
/// pointer slots (preserving `if (symbol != NULL)` checks) and to a stopping stand-in for lazy
/// call stubs so calling an unimplemented weak import reports its name instead of jumping to 0.
///
/// Strong unprovided imports get a stopping stand-in when bound lazily, or 64 zero bytes when
/// referenced only as a pointer.
pub fn bind_target(
    exports: &HashMap<String, u32>,
    bind: &Bind32,
    weak_library: bool,
    provided: &Provided,
) -> BindTarget {
    let searches_self = !matches!(
        (bind.source, bind.library),
        (
            BindSource::Normal | BindSource::Lazy,
            Some(LibraryRef::Dylib(_) | LibraryRef::MainExecutable)
        )
    );
    if searches_self {
        if let Some(&address) = exports.get(&bind.symbol) {
            return BindTarget::Program(address);
        }
    }
    if let Some(address) = provided.library {
        return BindTarget::Library(address);
    }
    if provided.data {
        return BindTarget::Data;
    }
    if provided.function {
        return BindTarget::StandIn;
    }
    if bind.weak_import || weak_library {
        return if bind.source == BindSource::Lazy {
            BindTarget::StandIn
        } else {
            BindTarget::Missing
        };
    }
    if provided.called_lazily {
        BindTarget::StandIn
    } else {
        BindTarget::UnknownData
    }
}

/// The words dyld leaves at `sp` for a program's own `start` (`LC_UNIXTHREAD`).
///
/// Laid out from `sp` upward: `argc`, `argv[]`, `NULL`, `envp[]`, `NULL`, `apple[]`, `NULL`.
pub fn startup_words(argv: &[u32], envp: &[u32], apple: &[u32]) -> Vec<u32> {
    let mut words = vec![argv.len() as u32];
    for list in [argv, envp, apple] {
        words.extend_from_slice(list);
        words.push(0);
    }
    words
}

/// Returns the program's `__mod_init_func` start-up functions in order.
///
/// Reads pointers from guest memory (C++ static constructors and `__attribute__((constructor))`),
/// so call after `load`.
pub fn initializers(program: &Program) -> Vec<u32> {
    let guest_memory = runtime::mem();
    let slide = program.plan.slide;
    program
        .image
        .segments
        .iter()
        .flat_map(|segment| &segment.sections)
        .filter(|section| section.section_type() == MOD_INIT_FUNC_SECTION_TYPE)
        .flat_map(|section| {
            let start = section.address.wrapping_add(slide);
            (0..section.size / 4).map(move |i| start + i * 4)
        })
        .map(|slot| guest_memory.read_u32(slot))
        .filter(|&function| function != 0)
        .collect()
}

/// Runs the start-up functions as dyld does before the entry point.
///
/// Each function is called as `function(argc, argv, envp, apple, &ProgramVars)`.
pub fn run_initializers(uc: &mut Uc, program: &Program, start: &Start) -> Result<usize, String> {
    let functions = initializers(program);
    if functions.is_empty() {
        return Ok(0);
    }
    // struct ProgramVars { mach_header*, int* NXArgcPtr, char*** NXArgvPtr, char*** environPtr, char** __prognamePtr }
    let header = program
        .image
        .header_address()
        .unwrap_or(0)
        .wrapping_add(program.plan.slide);
    let vars = {
        let mut shared = runtime::shared();
        let vars = shared.misc_alloc(5 * 4 + 4 * 4, 4);
        let words = [header, vars + 20, vars + 24, vars + 28, vars + 32];
        let guest_memory = runtime::mem();
        for (i, word) in words.iter().enumerate() {
            guest_memory.write_u32(vars + i as u32 * 4, *word);
        }
        let program_name = guest_memory.read_u32(start.argv);
        for (i, word) in [1, start.argv, start.envp, program_name].iter().enumerate() {
            guest_memory.write_u32(vars + 20 + i as u32 * 4, *word);
        }
        vars
    };
    for (i, &function) in functions.iter().enumerate() {
        runtime::call_guest(uc, function, &[1, start.argv, start.envp, start.apple, vars]).map_err(|error| {
            format!(
                "start-up function {} of {} ({function:#010x}) failed: {error}",
                i + 1,
                functions.len()
            )
        })?;
    }
    Ok(functions.len())
}

/// Computes the startup block address and guest call stack top near `stack_top`.
///
/// Start-up functions run through `call_guest` before the entry point reads the startup words,
/// so both the block and later guest calls start below `stack_top`.
pub fn start_block(stack_top: u32, words: usize) -> (u32, u32) {
    let block = (stack_top - 256 - words as u32 * 4) & !15;
    (block, block)
}

/// Builds the start state dyld leaves for `LC_MAIN` or `LC_UNIXTHREAD`.
///
/// `LC_MAIN` enters like `main(argc, argv, envp, apple)`. `LC_UNIXTHREAD` loads the thread-state
/// registers with `argc` at `[sp]` and jumps to `pc` in ARM or Thumb mode.
pub fn start_state(uc: &mut Uc, program: &Program, argv0: &str) -> Result<Start, String> {
    let entry = program.plan.entry.as_ref().ok_or("the program has no entry point")?;
    let (path, apple_text) = {
        let mut shared = runtime::shared();
        (
            shared.misc_cstr(argv0),
            shared.misc_cstr(&format!("executable_path={argv0}")),
        )
    };
    let words = startup_words(&[path], &[], &[apple_text]);
    let (block, guest_calls_top) = start_block(uc.get_data().stack_top, words.len());
    uc.get_data_mut().stack_top = guest_calls_top;
    let guest_memory = runtime::mem();
    for (i, word) in words.iter().enumerate() {
        guest_memory.write_u32(block + i as u32 * 4, *word);
    }
    let argv = block + 4;
    let envp = argv + 8; // argv[0], NULL
    let apple = envp + 4; // NULL
    match &entry.source {
        Entry32::Main { .. } => {
            let mut registers = [0u32; 13];
            registers[..4].copy_from_slice(&[1, argv, envp, apple]);
            Ok(Start {
                pc: entry.address,
                registers,
                sp: (block - 64) & !15,
                kind: "LC_MAIN",
                argv,
                envp,
                apple,
            })
        }
        Entry32::UnixThread(state) => {
            if state.sp != 0 {
                log::line(&format!(
                    "[ios32] thread state sp {:#x} replaced by the start stack",
                    state.sp
                ));
            }
            let pc = entry.address | u32::from(entry.thumb);
            Ok(Start {
                pc,
                registers: state.r,
                sp: block,
                kind: "LC_UNIXTHREAD",
                argv,
                envp,
                apple,
            })
        }
    }
}

/// The program's pages as layout regions: one per segment, merged where segments share a page.
fn program_regions(image: &Image32, plan: &LoadPlan) -> Vec<(u32, u32, bool)> {
    let mut pages: Vec<(u32, u32, bool)> = plan
        .segments
        .iter()
        .map(|segment| {
            (
                segment.pages.start as u32,
                segment.pages.end as u32,
                image.segments[segment.segment].executable(),
            )
        })
        .collect();
    pages.sort_unstable();
    let mut merged: Vec<(u32, u32, bool)> = Vec::new();
    for (start, end, code) in pages {
        match merged.last_mut() {
            Some(last) if start < last.1 => {
                last.1 = last.1.max(end);
                last.2 |= code;
            }
            _ => merged.push((start, end, code)),
        }
    }
    merged
}

/// The program's exported definitions, slid with bit 0 set for Thumb code.
///
/// Combines the export trie (all a stripped binary keeps) with external symbol-table definitions.
fn exported_definitions(program: &Program) -> Result<HashMap<String, u32>, String> {
    let image = &program.image;
    let slide = program.plan.slide;
    let mut exports: HashMap<String, u32> = image
        .symbols
        .iter()
        .filter(|symbol| {
            symbol.is_section_defined() && symbol.is_external() && symbol.n_type & PRIVATE_EXTERNAL_SYMBOL == 0
        })
        .map(|symbol| {
            (
                symbol.name.clone(),
                symbol.value.wrapping_add(slide) | u32::from(symbol.is_thumb_definition()),
            )
        })
        .collect();
    let header = image.header_address().unwrap_or(0).wrapping_add(slide);
    for export in image.exports(&program.file).map_err(|error| error.to_string())? {
        let address = match (export.kind, export.offset, &export.reexport, export.resolver) {
            (ExportKind::Regular, Some(offset), None, None) => header.wrapping_add(offset),
            (ExportKind::Absolute, Some(value), None, None) => value,
            // Thread-local, re-exported and resolver exports need runtime support
            // that doesn't exist yet; binds to them go to stand-ins.
            _ => continue,
        };
        exports.insert(export.name, address);
    }
    Ok(exports)
}
