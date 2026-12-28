//! Loading the 64-bit iPhone program and, later, the libraries it opens.
//!
//! Used by `super::run` (to launch games), `dlopen` (`open`), `super::report` (import
//! counts), and `crate::fw` / `crate::iphone_32bit` (for app folder and program paths).
//! Uses `super::{mapping, binding, images, thread_variables, cxx}` and `crate::apple_objects`.
//!
//! A file and the app libraries it needs are mapped, bound, registered with the C++
//! unwinder and the Objective-C runtime, protected, and only then listed as loaded. No
//! game code runs here: `super::start_up` does that afterwards.
//!
//! Main parts, in order: `LoadReport` state, app-folder queries, `load` (the program),
//! `open` (`dlopen`), the shared linking steps, store-barrier strengthening, and its test.

use std::collections::BTreeSet;
use std::sync::{Mutex, OnceLock};

use arm32_bridge::engine::missing_list::{self, State};

use super::images::{self, Loaded as Image64};
use super::library_search::{self, Asker, Place};
use super::macho::Image;
use super::mapping::{self, Mapper};

pub use super::address_names::describe_address;
pub(crate) use super::address_names::nearest_symbol;
pub use super::images::Loaded;

/// The main program.
static LOADED: OnceLock<&'static Image64> = OnceLock::new();
/// Held while files are added, so each is loaded once.
static LINKING: Mutex<()> = Mutex::new(());

/// A 32-bit game's program path and .app folder (its code runs on the
/// translator, so there is no 64-bit `Loaded`).
static GUEST32_APP: OnceLock<(String, String)> = OnceLock::new();

pub static LOAD_REPORT: Mutex<Option<LoadReport>> = Mutex::new(None);

extern "C" {
    fn __clear_cache(start: *mut libc::c_char, end: *mut libc::c_char);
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

/// What `open` found.
pub enum Opened {
    /// One of the game's own files, by number.
    Image(usize),
    /// One of Apple's libraries, by path.
    System(String),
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
    try_loaded().expect("no game loaded")
}

pub fn try_loaded() -> Option<&'static Loaded> {
    LOADED.get().copied()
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

/// What file `number` offers as a linker name: (address, whether it is a thread-local
/// variable's descriptor).
pub(crate) fn find_export(images: &[&Loaded], number: usize, name: &str) -> Option<(usize, bool)> {
    super::binding::find_export(images, number, name).map(|found| (found.address, found.thread_local))
}

pub fn clear_cache(start: usize, end: usize) {
    unsafe { __clear_cache(start as *mut _, end as *mut _) }
}

/// Loads the game's program and every library of its own that it is linked with.
pub fn load(app_folder: &str, program_path: &str) -> Result<&'static Loaded, String> {
    if try_loaded().is_some() {
        return Err("a game is already loaded".into());
    }
    let (new, callbacks) = {
        let _linking = LINKING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        link(program_path, app_folder, &[], true)?
    };
    let program = new[0];
    LOADED.set(program).map_err(|_| "a game is already loaded")?;
    tell(&callbacks, &new);
    Ok(program)
}

/// `dlopen`'s search: the file `name` stands for when asked from the code at `caller`,
/// loaded now if it is not yet (unless `only_loaded`, when `None` means it is not).
pub fn open(name: &str, caller: usize, only_loaded: bool) -> Result<Option<Opened>, String> {
    let program = try_loaded();
    let asking = images::image_containing(caller).or(program);
    let (opened, new, callbacks) = {
        let _linking = LINKING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let present = images::all_images();
        let by_name = |wanted: &str| {
            present
                .iter()
                .find(|file| file.path == wanted || file.image.install_name.as_deref() == Some(wanted))
                .map(|file| file.number)
        };
        if let Some(number) = by_name(name) {
            return Ok(Some(Opened::Image(number)));
        }
        let asker = Asker {
            executable_path: program.map_or("", |program| program.path.as_str()),
            loader_path: asking.map_or("", |asking| asking.path.as_str()),
            search_folders: asking.map_or(&[], |asking| asking.search_folders.as_slice()),
            app_folder: program.map_or("", |program| program.app_folder.as_str()),
        };
        let path = match library_search::search(name, &asker) {
            Place::System(path) => return Ok(Some(Opened::System(path))),
            Place::Library(path) if program.is_some() => path,
            _ if only_loaded => return Ok(None),
            _ => return Err(format!("tried: '{name}' (no such file)")),
        };
        let real_program = program.and_then(|program| std::fs::canonicalize(&program.path).ok());
        if real_program.is_some_and(|real| real.as_os_str() == path.as_str()) {
            return Ok(Some(Opened::Image(0)));
        }
        if let Some(number) = by_name(&path) {
            return Ok(Some(Opened::Image(number)));
        }
        if only_loaded {
            return Ok(None);
        }
        let (new, callbacks) = link(&path, asker.app_folder, asker.search_folders, false)?;
        (Opened::Image(new[0].number), new, callbacks)
    };
    tell(&callbacks, &new);
    Ok(Some(opened))
}

impl LoadReport {
    fn merge(&mut self, other: LoadReport) {
        self.functions_found += other.functions_found;
        self.functions_missing.extend(other.functions_missing);
        self.data_found += other.data_found;
        self.data_missing.extend(other.data_missing);
        self.weak_left_empty.extend(other.weak_left_empty);
        self.data_named.extend(other.data_named);
        self.classes_missing.extend(other.classes_missing);
    }
}

fn tell(callbacks: &[usize], new: &[&Loaded]) {
    for &callback in callbacks {
        for file in new {
            images::call_add_callback(callback, file);
        }
    }
}

/// Maps the file at `path` with what it needs, fixes them up and lists them. Gives the
/// new files (the asked one first) and the callbacks to tell. `LINKING` must be held.
fn link(
    path: &str,
    app_folder: &str,
    search_folders: &[String],
    at_launch: bool,
) -> Result<(Vec<&'static Loaded>, Vec<usize>), String> {
    let present = images::all_images();
    let mut mapper = Mapper {
        loaded: &present,
        app_folder,
        executable_path: present.first().map(|file| file.path.clone()).unwrap_or_default(),
        at_launch,
        mapped: Vec::new(),
    };
    if let Err(error) = mapper.add(path, search_folders) {
        mapper.drop_from(0);
        return Err(error);
    }
    let new: Vec<&'static Loaded> = mapper
        .mapped
        .into_iter()
        .map(|file| &*Box::leak(Box::new(file)))
        .collect();
    let all: Vec<&Loaded> = present.iter().chain(&new).copied().collect();
    for file in &new {
        let base = file.image.base_address();
        let strengthened = strengthen_store_barriers(&file.image, file.start, base, file.end - file.start);
        if strengthened > 0 {
            crate::log!("{strengthened} store-only memory barriers made full barriers");
        }
        super::swift_addresses::widen(file);
        super::thread_storage_reads::redirect(file);
    }
    let mut report = LoadReport::default();
    super::binding::bind(&all, &new, &mut report);
    for file in &new {
        super::thread_variables::set_up(file);
        super::cxx::add_image(file);
    }
    crate::apple_objects::runtime::load_images(&new)?;
    for file in &new {
        mapping::protect(file)?;
        if file.number != 0 {
            crate::log!("loaded library {} at {:#x}..{:#x}", file.path, file.start, file.end);
        }
    }
    report.note_missing();
    LOAD_REPORT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(LoadReport::default)
        .merge(report);
    let callbacks = images::publish(&new);
    Ok((new, callbacks))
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
        if at % 4 != 0 || (offset as usize).checked_add(size).is_none_or(|past| past > span) {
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

#[cfg(feature = "own_tests")]
mod tests {
    use super::strengthen_barriers_in;

    #[own_test]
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
