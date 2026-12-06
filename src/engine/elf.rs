//! Loads 32-bit ARM ELF shared libraries into guest memory, applies relocations, and runs init code.
//!
//! Used by `crate::android::app`, `crate::android::system_calls::libc_calls` (`dlopen`),
//! `crate::main`, and `gamebridge-ios`. Uses `super::{log, memory, runtime}`, `crate::android::system_calls`,
//! and `crate::game_tweaks::wraps`.
//!
//! Main parts, in order: ELF constants and built-in libraries, `Library` and `Symbol` inspection,
//! `Loader` mapping/relocation, recursive `DlLock`, and shared loader entry points (`open`, `open_built_in`).

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use super::elf_modern::{
    self, DT_ANDROID_REL, DT_ANDROID_RELA, DT_ANDROID_RELASZ, DT_ANDROID_RELR, DT_ANDROID_RELRENT, DT_ANDROID_RELRSZ,
    DT_ANDROID_RELSZ, DT_PLTREL, DT_RELA, DT_RELASZ, DT_RELR, DT_RELRENT, DT_RELRSZ, PT_TLS,
};
use super::elf_relocations::{apply_android_packed_relocations, apply_relocation_table, run_irelative_fixups};
use super::memory;
use super::runtime::{call_guest, shared, stub_for, Uc};

const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const PT_ARM_EXIDX: u32 = 0x7000_0001;
const SEGMENT_WRITABLE: u32 = 2;

const DT_NEEDED: u32 = 1;
const DT_PLTRELSZ: u32 = 2;
const DT_STRTAB: u32 = 5;
const DT_SYMTAB: u32 = 6;
const DT_INIT: u32 = 12;
const DT_REL: u32 = 17;
const DT_RELSZ: u32 = 18;
const DT_JMPREL: u32 = 23;
const DT_INIT_ARRAY: u32 = 25;
const DT_INIT_ARRAYSZ: u32 = 27;

const STB_WEAK: u8 = 2;
const STT_OBJECT: u8 = 1;
pub(super) const STT_FUNC: u8 = 2;
const STT_TLS: u8 = 6;
/// Size and alignment of each loaded library's self-pointing `__dso_handle` slot.
const DSO_HANDLE_BYTES: u32 = 4;
const DSO_HANDLE_ALIGN: u32 = 4;

/// 32-bit phone libraries that 64-bit-only phones no longer have, built into
/// the bridge (build.rs). A game's own copy, if it ships one, comes first.
const BUILT_IN: &[(&str, &[u8])] = &[("libz.so", include_bytes!(concat!(env!("OUT_DIR"), "/guest/libz.so")))];

/// File name ending of a 32-bit library packed next to its 64-bit replacement.
pub const ORIGINAL_SUFFIX: &str = "-arm32.so";

pub struct Library {
    pub name: String,
    /// Canonical disk path for libraries loaded from a file (`None` for in-memory/built-in images).
    path: Option<PathBuf>,
    pub base: u32,
    pub size: u32,
    /// Per-DSO self-pointing handle for undefined `__dso_handle` imports (Itanium C++ ABI).
    dso_handle: u32,
    symbol_table: u32,
    string_table: u32,
    symbol_count: u32,
    tls_module_id: Option<u32>,
    irelative_fixups: Vec<(u32, u32)>,
    pub init_functions: Vec<u32>,
    /// Whether `init_functions` have been handed out to run.
    started: bool,
    /// Built against the platform's own C library (e.g. Apple's), not bionic:
    /// its imports go to the platform's table (see `PlatformHooks::library_import`).
    pub platform_abi: bool,
}

pub struct Symbol {
    pub name: String,
    pub value: u32,
    pub size: u32,
    pub kind: u8,
    pub defined: bool,
    /// STB_WEAK: may stay undefined (its address is then 0).
    pub weak: bool,
}

impl Library {
    pub fn checked_symbol(&self, uc: &Uc, index: u32) -> Result<Symbol, String> {
        if index >= self.symbol_count {
            return Err(format!(
                "symbol index {index} out of range ({}) in {}",
                self.symbol_count, self.name
            ));
        }
        Ok(self.symbol(uc, index))
    }

    pub fn symbol(&self, _uc: &Uc, index: u32) -> Symbol {
        let memory = super::runtime::mem();
        let entry = self.symbol_table + index * 16;
        let name_offset = memory.read_u32(entry);
        let value = memory.read_u32(entry + 4);
        let size = memory.read_u32(entry + 8);
        let info = memory.read_u8(entry + 12);
        let section = memory.read_u16(entry + 14);
        let string_address = self.string_table.wrapping_add(name_offset);
        let image_end = self.base.wrapping_add(self.size);
        let name = if string_address >= self.base && string_address < image_end {
            memory.string(string_address)
        } else {
            String::new()
        };
        Symbol {
            name,
            value,
            size,
            kind: info & 0xF,
            defined: section != 0,
            weak: info >> 4 == STB_WEAK,
        }
    }

    pub fn export(&self, uc: &Uc, name: &str) -> Option<u32> {
        (1..self.symbol_count).find_map(|i| {
            let symbol = self.symbol(uc, i);
            (symbol.defined && symbol.kind != STT_TLS && symbol.name == name).then(|| self.base + symbol.value)
        })
    }

    pub fn exports(&self, uc: &Uc) -> Vec<(String, u32)> {
        (1..self.symbol_count)
            .map(|i| self.symbol(uc, i))
            .filter(|symbol| symbol.defined && symbol.kind != STT_TLS && !symbol.name.is_empty())
            .map(|symbol| (symbol.name, self.base + symbol.value))
            .collect()
    }

    pub(super) fn tls_module_id(&self) -> Option<u32> {
        self.tls_module_id
    }

    pub(super) fn push_irelative_fixup(&mut self, place: u32, resolver: u32) {
        self.irelative_fixups.push((place, resolver));
    }
}

pub struct Loader {
    next_base: u32,
    search_folders: Vec<PathBuf>,
    pub libraries: Vec<Library>,
    /// The library being loaded now is built for the platform's C library.
    platform_abi: bool,
}

impl Loader {
    pub fn new(search_folders: Vec<PathBuf>) -> Loader {
        Loader {
            next_base: memory::layout().libraries.0,
            search_folders,
            libraries: Vec::new(),
            platform_abi: false,
        }
    }

    /// Loads `path` and any 32-bit libraries it needs that sit next to it.
    /// Start-up code is not run here; see `run_init`.
    pub fn load(&mut self, uc: &mut Uc, path: &Path) -> Result<usize, String> {
        let file = std::fs::read(path).map_err(|error| format!("read {}: {error}", path.display()))?;
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let index = self.load_bytes(uc, name, &file)?;
        if self.libraries[index].path.is_none() {
            self.libraries[index].path = std::fs::canonicalize(path).ok().or_else(|| Some(path.to_path_buf()));
        }
        Ok(index)
    }

    /// Loads a library from memory (see `load`).
    pub fn load_bytes(&mut self, uc: &mut Uc, name: String, file: &[u8]) -> Result<usize, String> {
        if let Some(index) = self.libraries.iter().position(|library| library.name == name) {
            return Ok(index);
        }
        check_header(file)?;

        let header_u32 = |offset: usize| u32::from_le_bytes(file[offset..offset + 4].try_into().unwrap());
        let header_u16 = |offset: usize| u16::from_le_bytes(file[offset..offset + 2].try_into().unwrap());
        let program_offset = header_u32(0x1C) as usize;
        let program_count = header_u16(0x2C) as usize;

        struct Segment {
            kind: u32,
            offset: u32,
            address: u32,
            file_size: u32,
            memory_size: u32,
            flags: u32,
            alignment: u32,
        }
        let segments: Vec<Segment> = (0..program_count)
            .map(|i| {
                let at = program_offset + i * 32;
                Segment {
                    kind: header_u32(at),
                    offset: header_u32(at + 4),
                    address: header_u32(at + 8),
                    file_size: header_u32(at + 16),
                    memory_size: header_u32(at + 20),
                    flags: header_u32(at + 24),
                    alignment: header_u32(at + 28),
                }
            })
            .collect();
        let end = segments
            .iter()
            .filter(|segment| segment.kind == PT_LOAD)
            .map(|segment| segment.address + segment.memory_size)
            .max()
            .ok_or("no loadable segments")?;
        let size = (end + memory::PAGE - 1) & !(memory::PAGE - 1);
        let base = self.next_base;
        if base + size > memory::layout().libraries.1 {
            return Err("library area is full".into());
        }
        self.next_base = base + size + memory::PAGE;
        super::log::line(&format!("[bridge] {name} at {base:#010x}-{:#010x}", base + size));

        let guest_memory = super::runtime::mem();
        for segment in segments.iter().filter(|segment| segment.kind == PT_LOAD) {
            let bytes = &file[segment.offset as usize..(segment.offset + segment.file_size) as usize];
            guest_memory.write_bytes(base + segment.address, bytes);
            if segment.flags & SEGMENT_WRITABLE == 0 {
                memory::add_fixed(base + segment.address, base + segment.address + segment.memory_size);
            }
        }
        if let Some(exidx) = segments.iter().find(|segment| segment.kind == PT_ARM_EXIDX) {
            // C++ exception unwinding asks for this via dl_unwind_find_exidx.
            let entry = (base, base + size, base + exidx.address, exidx.memory_size / 8);
            shared().state.unwind_tables.push(entry);
        }
        let dynamic = segments
            .iter()
            .find(|segment| segment.kind == PT_DYNAMIC)
            .ok_or("no dynamic section")?;

        let mut tags: Vec<(u32, u32)> = Vec::new();
        let mut at = base + dynamic.address;
        loop {
            let (tag, value) = (guest_memory.read_u32(at), guest_memory.read_u32(at + 4));
            if tag == 0 {
                break;
            }
            tags.push((tag, value));
            at += 8;
        }
        let tag = |wanted: u32| {
            tags.iter()
                .find(|(entry_tag, _)| *entry_tag == wanted)
                .map(|(_, value)| *value)
        };
        let string_table_offset = tag(DT_STRTAB).ok_or("no string table")?;
        let symbol_table_offset = tag(DT_SYMTAB).ok_or("no symbol table")?;
        let string_table = base + string_table_offset;
        let symbol_table = base + symbol_table_offset;
        let symbol_count = elf_modern::symbol_count_from_tags(base, size, symbol_table_offset, &tags)?;
        let tls_template = if let Some(tls_segment) = segments.iter().find(|segment| segment.kind == PT_TLS) {
            let start = tls_segment.offset as usize;
            let end = start
                .checked_add(tls_segment.file_size as usize)
                .filter(|&limit| limit <= file.len())
                .ok_or("PT_TLS segment outside file")?;
            Some((
                file[start..end].to_vec(),
                tls_segment.memory_size,
                tls_segment.alignment,
            ))
        } else {
            None
        };

        // Load needed game libraries first so their exports can be used.
        for (_, offset) in tags.iter().filter(|(entry_tag, _)| *entry_tag == DT_NEEDED) {
            let needed = guest_memory.string(string_table + offset);
            let index = if let Some(found) = self.find_guest_library(&needed) {
                Some(self.load(uc, &found)?)
            } else if let Some((_, bytes)) = BUILT_IN.iter().find(|(name, _)| *name == needed) {
                // The built-in libraries are bionic's.
                let outer = std::mem::replace(&mut self.platform_abi, false);
                let loaded = self.load_bytes(uc, needed.clone(), bytes);
                self.platform_abi = outer;
                Some(loaded?)
            } else {
                None
            };
            if let Some(index) = index {
                for (name, address) in self.libraries[index].exports(uc) {
                    shared().guest_exports.entry(name).or_insert(address);
                }
            }
        }

        let tls_module_id = match tls_template {
            Some((initial_bytes, memory_size, alignment)) => {
                Some(elf_modern::register_tls_module(initial_bytes, memory_size, alignment)?)
            }
            None => None,
        };
        let dso_handle = shared().misc_alloc(DSO_HANDLE_BYTES, DSO_HANDLE_ALIGN);
        guest_memory.write_u32(dso_handle, dso_handle);
        let mut library = Library {
            name,
            path: None,
            base,
            size,
            dso_handle,
            symbol_table,
            string_table,
            symbol_count,
            tls_module_id,
            irelative_fixups: Vec::new(),
            init_functions: Vec::new(),
            started: false,
            platform_abi: self.platform_abi,
        };

        let relocate_result = (|| -> Result<(), String> {
            let mut applied_relr = None;
            if let (Some(table), Some(table_size)) = (tag(DT_RELR), tag(DT_RELRSZ)) {
                elf_modern::apply_relr(base, size, table, table_size, tag(DT_RELRENT))?;
                applied_relr = Some(table);
            }
            if let (Some(table), Some(table_size)) = (tag(DT_ANDROID_RELR), tag(DT_ANDROID_RELRSZ)) {
                if applied_relr != Some(table) {
                    elf_modern::apply_relr(base, size, table, table_size, tag(DT_ANDROID_RELRENT))?;
                }
            }
            if let (Some(table), Some(table_size)) = (tag(DT_ANDROID_REL), tag(DT_ANDROID_RELSZ)) {
                apply_android_packed_relocations(uc, &mut library, table, table_size, false)?;
            }
            if let (Some(table), Some(table_size)) = (tag(DT_ANDROID_RELA), tag(DT_ANDROID_RELASZ)) {
                apply_android_packed_relocations(uc, &mut library, table, table_size, true)?;
            }
            apply_relocation_table(uc, &mut library, tag(DT_REL), tag(DT_RELSZ), false)?;
            apply_relocation_table(uc, &mut library, tag(DT_RELA), tag(DT_RELASZ), true)?;
            let plt_is_rela = tag(DT_PLTREL) == Some(DT_RELA);
            apply_relocation_table(uc, &mut library, tag(DT_JMPREL), tag(DT_PLTRELSZ), plt_is_rela)?;
            Ok(())
        })();
        if let Err(error) = relocate_result {
            if let Some(module_id) = library.tls_module_id {
                elf_modern::rollback_tls_module(module_id);
            }
            return Err(error);
        }
        // Functions the bridge steps into (wraps.rs), before any code here runs.
        for index in 1..library.symbol_count {
            let symbol = library.symbol(uc, index);
            if symbol.defined
                && symbol.kind == STT_FUNC
                && crate::game_tweaks::wraps::wanted(&library.name, &symbol.name)
            {
                crate::game_tweaks::wraps::wrap(&library.name, &symbol.name, base + symbol.value, symbol.size);
            }
        }

        if let Some(init) = tag(DT_INIT) {
            library.init_functions.push(base + init);
        }
        if let (Some(array), Some(array_size)) = (tag(DT_INIT_ARRAY), tag(DT_INIT_ARRAYSZ)) {
            for i in 0..array_size / 4 {
                let function = guest_memory.read_u32(base + array + i * 4);
                if function != 0 && function != u32::MAX {
                    library.init_functions.push(function);
                }
            }
        }
        if let Some(module_id) = library.tls_module_id {
            for index in 1..library.symbol_count {
                let symbol = library.symbol(uc, index);
                if symbol.defined && symbol.kind == STT_TLS && !symbol.name.is_empty() {
                    elf_modern::register_tls_export(symbol.name, module_id, symbol.value);
                }
            }
        }
        for (export, address) in library.exports(uc) {
            shared().guest_exports.entry(export).or_insert(address);
        }
        self.libraries.push(library);
        Ok(self.libraries.len() - 1)
    }

    /// A needed library's 32-bit file. In a converted APK the original of
    /// lib<name>.so sits next to its 64-bit stand-in as lib<name>-arm32.so.
    fn find_guest_library(&self, name: &str) -> Option<PathBuf> {
        if name.is_empty() || name.contains('\\') || name.split('/').any(|segment| segment == "..") {
            return None;
        }
        let original = format!("{}{ORIGINAL_SUFFIX}", name.strip_suffix(".so").unwrap_or(name));
        let is_arm32 = |path: &PathBuf| {
            let mut header = [0u8; 20];
            std::fs::File::open(path)
                .and_then(|mut file| std::io::Read::read_exact(&mut file, &mut header))
                .is_ok()
                && header[..5] == *b"\x7fELF\x01"
                && u16::from_le_bytes([header[18], header[19]]) == 40 // EM_ARM
        };
        if name.starts_with('/') {
            if is_system_library_path(name) {
                return None;
            }
            return [PathBuf::from(&original), PathBuf::from(name)]
                .into_iter()
                .find(|path| path.is_file() && is_arm32(path));
        }
        self.search_folders
            .iter()
            .flat_map(|folder| [folder.join(&original), folder.join(name)])
            .find(|path| path.is_file() && is_arm32(path))
    }

    /// Takes deferred `R_ARM_IRELATIVE` fixups for all newly loaded libraries before constructors run.
    fn take_pending_irelatives(&mut self) -> Vec<(String, Vec<(u32, u32)>)> {
        self.libraries
            .iter_mut()
            .filter(|library| !library.irelative_fixups.is_empty())
            .map(|library| (library.name.clone(), std::mem::take(&mut library.irelative_fixups)))
            .collect()
    }

    /// Start-up code (`DT_INIT`, then `DT_INIT_ARRAY`) of libraries that haven't started yet,
    /// dependencies first. Each library's code is handed out once.
    fn take_pending_init(&mut self) -> Vec<(String, Vec<u32>)> {
        self.libraries
            .iter_mut()
            .filter(|library| !library.started)
            .map(|library| {
                library.started = true;
                (library.name.clone(), library.init_functions.clone())
            })
            .collect()
    }
}

/// The one loader every game part shares, so parts Java loads and parts the
/// game's own code opens (dlopen) live in the same guest and see each other.
static SHARED_LOADER: Mutex<Option<Loader>> = Mutex::new(None);

/// Never held while guest code runs: start-up code may open more parts.
fn shared_loader() -> MutexGuard<'static, Option<Loader>> {
    SHARED_LOADER.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Sets where the shared loader finds the game's libraries. Only the first call counts.
pub fn set_search_folders(search_folders: Vec<PathBuf>) {
    let mut loader = shared_loader();
    if loader.is_none() {
        *loader = Some(Loader::new(search_folders));
    }
}

/// bionic holds one recursive lock across dlopen (loading and start-up code)
/// and dlsym, so no other thread sees a library whose start-up code is still
/// running; a constructor that opens more libraries just goes deeper. Same
/// here: (owner pthread_t, depth); other threads wait their turn.
static DL_LOCK: Mutex<(u32, u32)> = Mutex::new((0, 0));
const DL_LOCK_KEY: u64 = 4 << 32;

/// Holds the dynamic linker lock until dropped.
pub struct DlLock;

pub fn lock_dl() -> DlLock {
    let me = crate::android::system_calls::threads::current_handle();
    loop {
        {
            let mut lock = DL_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
            if lock.1 == 0 || lock.0 == me {
                *lock = (me, lock.1 + 1);
                return DlLock;
            }
        }
        // Checked again under the waiter list's lock (the futex rule): a
        // release between the check above and the sleep is not missed.
        super::runtime::wait_until(DL_LOCK_KEY, None, || {
            let lock = DL_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
            lock.1 != 0 && lock.0 != me
        });
    }
}

impl Drop for DlLock {
    fn drop(&mut self) {
        let mut lock = DL_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
        lock.1 -= 1;
        if lock.1 == 0 {
            lock.0 = 0;
            drop(lock);
            super::runtime::wake_on(DL_LOCK_KEY);
        }
    }
}

/// Loads `path` (and the game libraries it needs) into the shared loader,
/// runs start-up code that hasn't run yet, and returns the library's index.
/// Loading a library again returns the same index.
pub fn open(uc: &mut Uc, path: &Path, verbose: bool) -> Result<usize, String> {
    let _dl = lock_dl();
    let (index, pending_irelatives) = {
        let mut loader = shared_loader();
        let loader = loader.as_mut().ok_or("the loader isn't set up")?;
        let index = loader.load(uc, path)?;
        (index, loader.take_pending_irelatives())
    };
    for (name, fixups) in pending_irelatives {
        run_irelative_fixups(uc, &name, &fixups)?;
    }
    let pending = {
        let mut loader = shared_loader();
        loader.as_mut().ok_or("the loader isn't set up")?.take_pending_init()
    };
    for (name, functions) in pending {
        for (i, function) in functions.iter().enumerate() {
            if verbose {
                eprintln!("[init] {name} {}/{} at {function:#010x}", i + 1, functions.len());
            }
            call_guest(uc, *function, &[]).map_err(|error| {
                format!(
                    "start-up function {} of {name} ({function:#010x}) failed: {error}",
                    i + 1
                )
            })?;
        }
    }
    Ok(index)
}

/// Loads one of the libraries the bridge carries (e.g. "libz.so") into the
/// shared loader and runs its start-up code; its exports join `guest_exports`.
pub fn open_built_in(uc: &mut Uc, name: &str) -> Result<usize, String> {
    let (_, bytes) = BUILT_IN
        .iter()
        .find(|(built_in, _)| *built_in == name)
        .ok_or_else(|| format!("no built-in library {name}"))?;
    open_bytes(uc, name, bytes, false)
}

/// Loads a library from memory into the shared loader (as `open_built_in`).
/// `platform_abi`: built for the platform's own C library, not bionic.
pub fn open_bytes(uc: &mut Uc, name: &str, bytes: &[u8], platform_abi: bool) -> Result<usize, String> {
    let _dl = lock_dl();
    let (index, pending_irelatives) = {
        let mut loader = shared_loader();
        let loader = loader.get_or_insert_with(|| Loader::new(Vec::new()));
        loader.platform_abi = platform_abi;
        let loaded = loader.load_bytes(uc, name.to_string(), bytes);
        loader.platform_abi = false;
        (loaded?, loader.take_pending_irelatives())
    };
    for (library, fixups) in pending_irelatives {
        run_irelative_fixups(uc, &library, &fixups)?;
    }
    let pending = {
        let mut loader = shared_loader();
        loader.as_mut().ok_or("the loader isn't set up")?.take_pending_init()
    };
    for (library, functions) in pending {
        for function in functions {
            call_guest(uc, function, &[])
                .map_err(|error| format!("start-up code of {library} ({function:#010x}) failed: {error}"))?;
        }
    }
    Ok(index)
}

/// For game code opening a library by name or path (dlopen): opens the
/// game's own 32-bit library (or a built-in guest library such as `libz.so`),
/// if present. None means it is not a guest library (either a bridged phone
/// library or missing).
pub fn open_by_name(uc: &mut Uc, name: &str) -> Option<Result<usize, String>> {
    // Drop the shared loader mutex before `open()` acquires it and runs guest constructors.
    let found = {
        let loader = shared_loader();
        loader.as_ref().and_then(|loader| loader.find_guest_library(name))
    };
    if let Some(found) = found {
        return Some(open(uc, &found, false));
    }
    if let Some(built_in) = built_in_library_name(name) {
        return Some(open_built_in(uc, built_in));
    }
    None
}

/// Finds an already-loaded guest library index matching `name` without loading from disk (`RTLD_NOLOAD`).
pub fn find_loaded_by_name(name: &str) -> Option<usize> {
    if name.is_empty() || name.contains('\\') || name.split('/').any(|segment| segment == "..") {
        return None;
    }
    let _dl = lock_dl();
    let loader = shared_loader();
    let loader = loader.as_ref()?;
    if name.contains('/') {
        if let Some(canonical) = built_in_library_name(name) {
            return loader.libraries.iter().position(|library| library.name == canonical);
        }
        let found = loader.find_guest_library(name)?;
        let canonical_found = std::fs::canonicalize(&found).unwrap_or(found);
        let found_name = canonical_found.file_name().map(|file| file.to_string_lossy());
        return loader.libraries.iter().position(|library| {
            library.path.as_ref() == Some(&canonical_found)
                || (library.path.is_none() && found_name.as_deref().is_some_and(|file_name| file_name == library.name))
        });
    }
    let stem = name.strip_suffix(".so").unwrap_or(name);
    let original = format!("{stem}{ORIGINAL_SUFFIX}");
    let built_in = built_in_library_name(name);
    loader.libraries.iter().position(|library| {
        library.name == name || library.name == original || built_in.is_some_and(|canonical| library.name == canonical)
    })
}

/// Whether `name` is an Android or Linux system shared-library path (including `/apex/.../lib*/`).
pub fn is_system_library_path(name: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "/system/lib/",
        "/system/lib64/",
        "/vendor/lib/",
        "/vendor/lib64/",
        "/system_ext/lib/",
        "/system_ext/lib64/",
        "/product/lib/",
        "/product/lib64/",
        "/lib/",
        "/usr/lib/",
    ];
    PREFIXES.iter().any(|prefix| name.starts_with(prefix))
        || (name.starts_with("/apex/") && (name.contains("/lib/") || name.contains("/lib64/")))
}

fn built_in_library_name(name: &str) -> Option<&'static str> {
    if name.contains('\\') || name.split('/').any(|segment| segment == "..") {
        return None;
    }
    let basename = if name.contains('/') {
        if !is_system_library_path(name) {
            return None;
        }
        name.rsplit('/').next()?
    } else {
        name
    };
    let canonical = basename.strip_suffix(".1").unwrap_or(basename);
    BUILT_IN
        .iter()
        .find(|(built_in, _)| *built_in == canonical)
        .map(|(built_in, _)| *built_in)
}

/// Runs `work` with the shared loader if it has been initialized.
pub fn try_with_loader<ResultValue>(work: impl FnOnce(&Loader) -> ResultValue) -> Option<ResultValue> {
    shared_loader().as_ref().map(work)
}

/// Runs `work` with the shared loader (set up by `set_search_folders`).
pub fn with_loader<ResultValue>(work: impl FnOnce(&Loader) -> ResultValue) -> ResultValue {
    try_with_loader(work).expect("the loader isn't set up")
}

fn check_header(file: &[u8]) -> Result<(), String> {
    if file.len() < 52 || &file[0..4] != b"\x7fELF" {
        return Err("not an ELF file".into());
    }
    if file[4] != 1 {
        return Err("not a 32-bit ELF file".into());
    }
    let machine = u16::from_le_bytes([file[18], file[19]]);
    if machine != 40 {
        return Err(format!("not ARM code (machine {machine})"));
    }
    Ok(())
}

/// Address for a symbol a relocation refers to: the library's own
/// definition, another loaded game library's export, or a bridge stand-in.
pub(super) fn resolve_symbol(_uc: &mut Uc, library: &Library, symbol: &Symbol) -> u32 {
    if symbol.defined {
        return library.base + symbol.value;
    }
    if symbol.name.is_empty() {
        return 0;
    }
    if super::runtime::other_platform() {
        if let Some(import) = super::runtime::platform().library_import {
            return import(
                &symbol.name,
                symbol.kind == STT_OBJECT,
                symbol.weak,
                library.platform_abi,
            );
        }
    }
    // Each DSO needs its own unique `__dso_handle` even if another library exports one.
    if symbol.name == "__dso_handle" {
        return library.dso_handle;
    }
    if let Some(&address) = shared().guest_exports.get(&symbol.name) {
        return address;
    }
    // Data the bridge knows by name counts as data even when the import isn't marked as an object.
    if symbol.kind == STT_OBJECT || crate::android::system_calls::known_data_import(&symbol.name) {
        return crate::android::system_calls::data_import(&symbol.name);
    }
    // Like the real loader: a weak function nobody defines is NULL, and game
    // code checks for that (C++ thread_local init hooks, optional features).
    if symbol.weak && crate::android::system_calls::handler_for(&symbol.name).is_none() {
        return 0;
    }
    stub_for(&symbol.name)
}
