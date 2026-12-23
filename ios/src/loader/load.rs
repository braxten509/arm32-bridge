//! Maps 64-bit iPhone Mach-O binaries into memory, applies fixups, and binds Apple imports.
//!
//! Used by `super::run` (to launch games), `super::report` / `super::trap` (for address names
//! and import counts), and `crate::fw` / `crate::iphone_32bit` (for app folder and program paths).
//! Uses `super::{cxx, macho, symbols, trap}`, `crate::apple_objects`, and `crate::fw`.
//!
//! Main parts, in order: `Loaded` and `LoadReport` state, app-folder and address-naming queries,
//! `load` image mapper, store-barrier strengthening, system-library passthrough, import resolver,
//! and unit tests.

use std::collections::{BTreeSet, HashSet};
use std::sync::{Mutex, OnceLock};

use arm32_bridge::engine::missing_list::{self, State};

use super::macho::{Bind, BindKind, Image};
use super::symbols::{self, Kind};
use super::trap::StubPage;

static LOADED: OnceLock<Loaded> = OnceLock::new();
static METHOD_NAMES: OnceLock<Vec<(usize, String)>> = OnceLock::new();

/// A 32-bit game's program path and .app folder (its code runs on the
/// translator, so there is no 64-bit `Loaded`).
static GUEST32_APP: OnceLock<(String, String)> = OnceLock::new();

pub static LOAD_REPORT: Mutex<Option<LoadReport>> = Mutex::new(None);

extern "C" {
    fn __clear_cache(start: *mut libc::c_char, end: *mut libc::c_char);
}

pub struct Loaded {
    pub image: Image,
    pub slide: u64,
    pub start: usize,
    pub end: usize,
    pub path: String,
    pub app_folder: String,
}

#[derive(Default)]
pub struct LoadReport {
    pub functions_found: usize,
    pub functions_missing: BTreeSet<String>,
    pub data_found: usize,
    pub data_missing: BTreeSet<String>,
    pub weak_left_empty: BTreeSet<String>,
    pub data_named: BTreeSet<String>,
    pub classes_missing: BTreeSet<String>,
}

impl LoadReport {
    /// Adds what nothing provides to the lasting list of missing functions.
    fn note_missing(&self) {
        for (kind, state, names) in [
            ("function", State::Needed, &self.functions_missing),
            ("data", State::Needed, &self.data_missing),
            ("class", State::Needed, &self.classes_missing),
            ("import", State::Optional, &self.weak_left_empty),
        ] {
            missing_list::needed(kind, state, names.iter().cloned());
        }
    }
}

pub fn loaded() -> &'static Loaded {
    LOADED.get().expect("no game loaded")
}

pub fn try_loaded() -> Option<&'static Loaded> {
    LOADED.get()
}

pub fn set_guest32_app(program_path: &str, app_folder: &str) {
    let _ = GUEST32_APP.set((program_path.to_string(), app_folder.to_string()));
}

/// The game's .app folder (64-bit or 32-bit game).
pub fn app_folder() -> String {
    try_app_folder().expect("no game loaded")
}

pub fn try_app_folder() -> Option<String> {
    match (try_loaded(), GUEST32_APP.get()) {
        (Some(loaded), _) => Some(loaded.app_folder.clone()),
        (None, Some((_, app_folder))) => Some(app_folder.clone()),
        (None, None) => None,
    }
}

/// The game's program file (64-bit or 32-bit game).
pub fn program_path() -> String {
    match (try_loaded(), GUEST32_APP.get()) {
        (Some(loaded), _) => loaded.path.clone(),
        (None, Some((path, _))) => path.clone(),
        (None, None) => panic!("no game loaded"),
    }
}

pub fn clear_cache(start: usize, end: usize) {
    unsafe { __clear_cache(start as *mut _, end as *mut _) }
}

/// Names a code address: "SwordGame!function+0x10", or a plain number.
pub fn describe_address(address: usize) -> String {
    let Some(loaded) = try_loaded() else {
        return describe_host_address(address);
    };
    if address < loaded.start || address >= loaded.end {
        return describe_host_address(address);
    }
    let original = (address as u64).wrapping_sub(loaded.slide);
    let symbols = &loaded.image.symbols;
    let index = symbols.partition_point(|symbol| symbol.address <= original);
    let program = loaded.path.rsplit('/').next().unwrap_or("game");
    let mut best: Option<(u64, String)> =
        (index > 0).then(|| (symbols[index - 1].address, symbols[index - 1].name.clone()));
    let methods = METHOD_NAMES.get_or_init(crate::apple_objects::runtime::game_method_names);
    let method_index = methods.partition_point(|(imp, _)| *imp <= address);
    if method_index > 0 {
        let (imp, name) = &methods[method_index - 1];
        let method_original = (*imp as u64).wrapping_sub(loaded.slide);
        if best.as_ref().map(|(at, _)| method_original > *at).unwrap_or(true) {
            best = Some((method_original, name.clone()));
        }
    }
    match best {
        Some((at, name)) => format!("{program}!{name}+{:#x} ({original:#x})", original - at),
        None => format!("{program}+{original:#x}"),
    }
}

pub fn load(app_folder: &str, program_path: &str) -> Result<&'static Loaded, String> {
    let file = std::fs::read(program_path).map_err(|error| format!("can't read {program_path}: {error}"))?;
    let image = Image::parse(&file).map_err(|error| error.to_string())?;
    if image.encrypted {
        return Err("this program is still encrypted by the App Store".into());
    }
    let base = image.base_address();
    let top = image
        .segments
        .iter()
        .filter(|segment| segment.name != "__PAGEZERO")
        .map(|segment| segment.vm_address + segment.vm_size)
        .max()
        .ok_or("program has no segments")?;
    let span = (top - base) as usize;
    let memory = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            span,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    if memory == libc::MAP_FAILED {
        return Err(format!("can't reserve {span} bytes for the program"));
    }
    let start = memory as usize;
    let slide = (start as u64).wrapping_sub(base);
    for segment in image.segments.iter().filter(|segment| segment.name != "__PAGEZERO") {
        let from = segment.file_offset as usize;
        let size = segment.file_size.min(segment.vm_size) as usize;
        let bytes = image
            .data
            .get(from..from + size)
            .ok_or_else(|| format!("segment {} lies outside the file", segment.name))?;
        let to = (segment.vm_address - base) as usize;
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (start + to) as *mut u8, size) };
    }
    let strengthened = strengthen_store_barriers(&image, start, base, span);
    if strengthened > 0 {
        crate::log!("{strengthened} store-only memory barriers made full barriers");
    }
    for &address in &image.rebases {
        let place = address.wrapping_add(slide) as *mut u64;
        unsafe { *place = (*place).wrapping_add(slide) };
    }

    let lazy_names: HashSet<&str> = image
        .binds
        .iter()
        .filter(|bind| bind.kind == BindKind::Lazy)
        .map(|bind| bind.symbol.as_str())
        .collect();
    let mut stubs = StubPage::new(4096);
    let mut report = LoadReport::default();
    let mut resolved: std::collections::HashMap<String, usize> = Default::default();
    for bind in image.binds.iter().filter(|bind| bind.kind != BindKind::Weak) {
        let value = match resolved.get(&bind.symbol) {
            Some(&value) => value,
            None => {
                let value = resolve(&image, slide, bind, &lazy_names, &mut stubs, &mut report);
                resolved.insert(bind.symbol.clone(), value);
                value
            }
        };
        let place = bind.address.wrapping_add(slide) as *mut u64;
        unsafe { *place = (value as u64).wrapping_add(bind.addend as u64) };
    }
    stubs.seal();

    let loaded = Loaded {
        image,
        slide,
        start,
        end: start + span,
        path: program_path.to_string(),
        app_folder: app_folder.to_string(),
    };
    LOADED.set(loaded).map_err(|_| "a game is already loaded")?;
    let loaded = self::loaded();
    super::cxx::add_image(loaded);

    crate::apple_objects::runtime::load_image(loaded)?;

    for segment in loaded
        .image
        .segments
        .iter()
        .filter(|segment| segment.name != "__PAGEZERO")
    {
        let at = start + (segment.vm_address - base) as usize;
        let size = segment.vm_size as usize;
        let protection = segment.initial_protection as i32;
        let mut flags = 0;
        if protection & 1 != 0 {
            flags |= libc::PROT_READ;
        }
        if protection & 2 != 0 {
            flags |= libc::PROT_WRITE;
        }
        if protection & 4 != 0 {
            flags |= libc::PROT_EXEC;
            clear_cache(at, at + size);
        }
        if unsafe { libc::mprotect(at as *mut _, size, flags) } != 0 {
            return Err(format!("can't set access for segment {}", segment.name));
        }
    }
    report.note_missing();
    *LOAD_REPORT.lock().unwrap() = Some(report);
    Ok(loaded)
}

/// Names an address in our own program or a system library ("file+offset"),
/// so `llvm-symbolizer --obj=<file> <offset>` can find the line.
fn describe_host_address(address: usize) -> String {
    let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
    if address != 0 && unsafe { libc::dladdr(address as *const _, &mut info) } != 0 && !info.dli_fname.is_null() {
        let file = unsafe { std::ffi::CStr::from_ptr(info.dli_fname) }
            .to_string_lossy()
            .into_owned();
        let name = file.rsplit('/').next().unwrap_or(&file).to_string();
        return format!("{name}+{:#x}", address - info.dli_fbase as usize);
    }
    format!("{address:#x}")
}

fn looks_like_string_constant(name: &str) -> bool {
    const ENDINGS: &[&str] = &[
        "Notification",
        "NotificationName",
        "Key",
        "Domain",
        "Mode",
        "Identifier",
        "Name",
        "Scope",
    ];
    name.chars()
        .next()
        .map(|first| first.is_ascii_uppercase() || first == 'k')
        .unwrap_or(false)
        && ENDINGS.iter().any(|ending| name.ends_with(ending))
}

/// Upgrades store-only memory barriers in game code to full barriers.
///
/// Some games (such as Unreal Engine 3's render queue) place `dsb st` or
/// `dmb ishst` on the reader side of thread hand-offs. Store-only barriers do
/// not order reads, so Android cores can read half-written commands.
///
/// Replacing each store-only barrier with a full barrier orders both reads and
/// writes safely at a small speed cost.
fn strengthen_store_barriers(image: &Image, start: usize, base: u64, span: usize) -> usize {
    const PURE_INSTRUCTIONS: u32 = 0x8000_0000;
    let mut count = 0;
    for section in image
        .segments
        .iter()
        .flat_map(|segment| &segment.sections)
        .filter(|section| section.flags & PURE_INSTRUCTIONS != 0)
    {
        // Only whole, aligned words inside the program's memory.
        let Some(offset) = section.address.checked_sub(base) else {
            continue;
        };
        let (at, size) = (start + offset as usize, section.size as usize / 4 * 4);
        if at % 4 != 0 || offset as usize + size > span {
            continue;
        }
        let words = unsafe { std::slice::from_raw_parts_mut(at as *mut u32, size / 4) };
        count += strengthen_barriers_in(words);
    }
    count
}

/// DSB/DMB with an ST option (OSHST, NSHST, ISHST, ST) become the same
/// barrier with the full option (OSH, NSH, ISH, SY). Returns how many.
fn strengthen_barriers_in(words: &mut [u32]) -> usize {
    let mut count = 0;
    for word in words.iter_mut() {
        let kind = *word & 0xFFFF_F0FF;
        let option = (*word >> 8) & 0xF;
        if (kind == 0xD503_309F || kind == 0xD503_30BF) && option & 0b11 == 0b10 {
            *word |= 1 << 8;
            count += 1;
        }
    }
    count
}

/// Apple libraries whose functions are the same on Linux and Android (same
/// layouts, no extra arguments), so the system's own copy is used.
fn same_library_function(library: &str, name: &str) -> Option<usize> {
    // gzprintf takes extra arguments, which Apple passes differently.
    let (system_names, excluded): (&[&str], &[&str]) = match library.rsplit('/').next()? {
        "libz.1.dylib" | "libz.dylib" => (&["libz.so", "libz.so.1"], &["gzprintf"]),
        _ => return None,
    };
    if excluded.contains(&name) {
        return None;
    }
    let symbol = std::ffi::CString::new(name).ok()?;
    for system in system_names {
        let file = std::ffi::CString::new(*system).unwrap();
        let handle = unsafe { libc::dlopen(file.as_ptr(), libc::RTLD_NOW) };
        if !handle.is_null() {
            let found = unsafe { libc::dlsym(handle, symbol.as_ptr()) } as usize;
            return (found != 0).then_some(found);
        }
    }
    None
}

fn resolve(
    image: &Image,
    slide: u64,
    bind: &Bind,
    lazy_names: &HashSet<&str>,
    stubs: &mut StubPage,
    report: &mut LoadReport,
) -> usize {
    let name = bind.symbol.as_str();
    if bind.library_ordinal == 0 || bind.library_ordinal == -1 {
        if let Some(symbol) = image.symbols.iter().find(|symbol| symbol.name == name) {
            return symbol.address.wrapping_add(slide) as usize;
        }
    }
    if let Some((address, kind)) = symbols::lookup(name) {
        match kind {
            Kind::Function => report.functions_found += 1,
            Kind::Data => report.data_found += 1,
        }
        return address;
    }
    if let Some(address) = name
        .strip_prefix('_')
        .and_then(crate::apple::graphics::opengl::core_function)
    {
        report.functions_found += 1;
        return address;
    }
    let library = usize::try_from(bind.library_ordinal)
        .ok()
        .and_then(|ordinal| image.libraries.get(ordinal.wrapping_sub(1)));
    if let Some(address) =
        library.and_then(|library_name| same_library_function(library_name, name.strip_prefix('_').unwrap_or(name)))
    {
        report.functions_found += 1;
        return address;
    }
    let class_ref = name
        .strip_prefix("_OBJC_CLASS_$_")
        .map(|class_name| (class_name, false))
        .or_else(|| {
            name.strip_prefix("_OBJC_METACLASS_$_")
                .map(|class_name| (class_name, true))
        });
    if let Some((class_name, meta)) = class_ref {
        match crate::apple_objects::runtime::existing_class(class_name, meta) {
            Some(_) => report.data_found += 1,
            None => {
                report.classes_missing.insert(class_name.to_string());
            }
        }
        return crate::apple_objects::runtime::placeholder_class(class_name, meta);
    }
    let pretty = name.strip_prefix('_').unwrap_or(name).to_string();
    let is_function = lazy_names.contains(name) || name == "dyld_stub_binder";
    if !is_function && looks_like_string_constant(&pretty) {
        // Apple's NSString constants (notification names, keys, domains)
        // nearly always hold their own name as their text.
        report.data_named.insert(pretty.clone());
        return symbols::leak(crate::apple::core_data::string::make(&pretty));
    }
    if bind.weak_import {
        report.weak_left_empty.insert(pretty);
        return 0;
    }
    if is_function {
        report.functions_missing.insert(pretty.clone());
        return stubs.stub(&pretty);
    }
    report.data_missing.insert(pretty);
    // Zeroed room: reads see 0/null instead of crashing on a bad address.
    symbols::leak([0u64; 64])
}

#[cfg(test)]
mod tests {
    use super::strengthen_barriers_in;

    #[test]
    fn store_only_barriers_become_full_barriers() {
        let dsb_st = 0xD503_3E9F;
        let dmb_ishst = 0xD503_3ABF;
        let dmb_ishld = 0xD503_39BF;
        let dsb_sy = 0xD503_3F9F;
        let nop = 0xD503_201F;
        let mut code = [dsb_st, dmb_ishst, dmb_ishld, dsb_sy, nop, 0x9100_0400];
        assert_eq!(strengthen_barriers_in(&mut code), 2);
        assert_eq!(code, [0xD503_3F9F, 0xD503_3BBF, dmb_ishld, dsb_sy, nop, 0x9100_0400]);
    }
}
