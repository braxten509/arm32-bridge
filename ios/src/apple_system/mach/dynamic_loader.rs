//! `dlopen`, `dlsym`, `dlclose`, `dlerror` and `dladdr`.
//!
//! Used by `super::register` when initializing Apple system symbols. Uses `crate::loader`
//! (the loaded files, their exported names and the loading of more) and
//! `crate::apple_objects` for C strings and for the names of our own code (`dladdr`).
//!
//! A handle is the address of our record of a file or of one of Apple's libraries; bit 0
//! marks RTLD_FIRST, as in Apple's dyld. `dlopen(NULL)` gives a special handle instead. Files stay mapped after `dlclose`: dyld keeps
//! every file with Objective-C classes or thread-local variables, and a game's libraries
//! have them.
//!
//! Main parts, in order: Apple's flags and special handles, `DynamicLinkInfo`, handles
//! and error text, `register`, the entry points, and the symbol searches.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::CString;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::apple_objects::reflect::system_code_at;
use crate::apple_objects::runtime::cstr;
use crate::apple_system::threads::lasting::Lasting;
use crate::loader::images::{self, Dependency};
use crate::loader::symbols::{leak_cstr, Registry};
use crate::loader::{program_loader_image, system_symbols, thread_variables, Loaded, Opened};

const RTLD_LOCAL: i32 = 0x4;
const RTLD_NOLOAD: i32 = 0x10;
const RTLD_FIRST: i32 = 0x100;
const RTLD_NEXT: isize = -1;
const RTLD_DEFAULT: isize = -2;
const RTLD_SELF: isize = -3;
const RTLD_MAIN_ONLY: isize = -5;
const FIRST_ONLY_BIT: usize = 1;
const LIBRARY_NOT_FOUND: i32 = -1;
/// Where zlib's names are found when no library is named.
const ZLIB_PATH: &str = "/usr/lib/libz.1.dylib";

#[repr(C)]
struct DynamicLinkInfo {
    file_name: usize,
    file_base: usize,
    symbol_name: usize,
    symbol_address: usize,
}

/// One of Apple's libraries that has been opened.
struct SystemLibrary {
    path: String,
    opens: AtomicUsize,
}

enum Target {
    File(&'static Loaded),
    System(&'static SystemLibrary),
}

static SYSTEM_LIBRARIES: Mutex<Vec<&'static SystemLibrary>> = Mutex::new(Vec::new());

/// Each thread's error not yet asked for, and the text last handed out.
static ERROR: Lasting<RefCell<(Option<CString>, CString)>> = Lasting::new();

extern "C" {
    fn gamebridge_dlopen();
    fn gamebridge_dlsym();
}

// Both need to know who asks: the return address is passed on.
std::arch::global_asm!(
    ".globl gamebridge_dlopen",
    ".p2align 2",
    "gamebridge_dlopen:",
    "mov x2, x30",
    "b gamebridge_dlopen_from",
    ".globl gamebridge_dlsym",
    ".p2align 2",
    "gamebridge_dlsym:",
    "mov x2, x30",
    "b gamebridge_dlsym_from",
);

/// The address of a C name asked of a bundle's code: file `number` and what it is linked
/// with first, then what `dlsym(RTLD_DEFAULT)` searches.
pub fn find_symbol(number: Option<usize>, name: &str) -> Option<usize> {
    let linker_name = format!("_{name}");
    let files = images::all_images();
    number
        .and_then(|number| search_with_dependencies(&files, number, &linker_name))
        .or_else(|| search_files(&files, 0, &linker_name))
}

/// Registers the dynamic loader's C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("dladdr", ios_dladdr as usize);
    registry.function("dlopen", gamebridge_dlopen as usize);
    registry.function("dlsym", gamebridge_dlsym as usize);
    registry.function("dlclose", ios_dlclose as usize);
    registry.function("dlerror", ios_dlerror as usize);
    registry.function("dyld_stub_binder", dyld_stub_binder as usize);
    registry.function("NSVersionOfLinkTimeLibrary", ns_version_of_link_time_library as usize);
}

#[no_mangle]
pub(super) extern "C" fn gamebridge_dlopen_from(path: *const libc::c_char, mode: i32, caller: usize) -> usize {
    clear_error();
    let first_only = if mode & RTLD_FIRST != 0 { FIRST_ONLY_BIT } else { 0 };
    if path.is_null() {
        // As dyld: the program's "handle" searches like RTLD_DEFAULT, or only the program.
        let handle = if first_only != 0 { RTLD_MAIN_ONLY } else { RTLD_DEFAULT };
        return handle as usize;
    }
    let path = unsafe { cstr(path as usize) };
    match crate::loader::open(&path, caller, mode & RTLD_NOLOAD != 0) {
        Ok(Some(Opened::Image(number))) => {
            let Some(file) = images::image_at(number) else {
                return 0;
            };
            let first_open = file.opens.fetch_add(1, Ordering::SeqCst) == 0;
            if mode & RTLD_LOCAL == 0 {
                file.hidden.store(false, Ordering::SeqCst);
            } else if first_open && !file.at_launch {
                file.hidden.store(true, Ordering::SeqCst);
            }
            // The program's own start-up code runs when it is its turn.
            if number != 0 {
                crate::loader::start_up::initialize(number);
            }
            file_handle(file) | first_only
        }
        Ok(Some(Opened::System(library))) => {
            let library = system_library(&library);
            library.opens.fetch_add(1, Ordering::SeqCst);
            library as *const SystemLibrary as usize | first_only
        }
        Ok(None) => fail(format!("dlopen({path}, {mode:#06x}): not already loaded")),
        Err(problem) => {
            crate::log!("dlopen {path}: {problem}");
            fail(format!("dlopen({path}, {mode:#06x}): {problem}"))
        }
    }
}

#[no_mangle]
extern "C" fn gamebridge_dlsym_from(handle: usize, name: *const libc::c_char, caller: usize) -> usize {
    clear_error();
    let name = unsafe { cstr(name as usize) };
    let linker_name = format!("_{name}");
    let files = images::all_images();
    let caller_number = images::image_containing(caller).map(|file| file.number);
    let found = match handle as isize {
        RTLD_DEFAULT => search_files(&files, 0, &linker_name),
        RTLD_SELF => search_with_dependencies(&files, caller_number.unwrap_or(0), &linker_name)
            .or_else(|| system_address(&linker_name, ZLIB_PATH)),
        RTLD_NEXT => search_files(&files, caller_number.map_or(1, |number| number + 1), &linker_name),
        RTLD_MAIN_ONLY => export_of(&files, 0, &linker_name),
        _ => match target(handle & !FIRST_ONLY_BIT) {
            Some(Target::File(file)) if handle & FIRST_ONLY_BIT != 0 => export_of(&files, file.number, &linker_name),
            Some(Target::File(file)) => search_with_dependencies(&files, file.number, &linker_name),
            Some(Target::System(library)) => system_address(&linker_name, &library.path)
                .or_else(|| address_in_layer(&files, &linker_name, &library.path)),
            None => return fail(format!("dlsym({handle:#x}, {name}): invalid handle")),
        },
    };
    match found {
        Some(address) => address,
        None => {
            crate::log!("dlsym {name}: not available");
            fail(format!("dlsym({handle:#x}, {name}): symbol not found"))
        }
    }
}

extern "C" fn ios_dlclose(handle: usize) -> i32 {
    clear_error();
    // What dlopen(NULL) gave.
    if matches!(handle as isize, RTLD_DEFAULT | RTLD_MAIN_ONLY) {
        return 0;
    }
    let (opens, at_launch) = match target(handle & !FIRST_ONLY_BIT) {
        Some(Target::File(file)) => (&file.opens, file.at_launch),
        // Apple's libraries are never unloaded.
        Some(Target::System(library)) => (&library.opens, true),
        None => {
            fail(format!("dlclose({handle:#x}): invalid handle"));
            return -1;
        }
    };
    let closed = opens.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |count| count.checked_sub(1));
    if closed.is_err() && !at_launch {
        fail(format!("dlclose({handle:#x}): not open"));
        return -1;
    }
    0
}

/// The last error of this thread, once (null if there was none).
extern "C" fn ios_dlerror() -> usize {
    ERROR.with(|error| {
        let (pending, shown) = &mut *error.borrow_mut();
        match pending.take() {
            Some(text) => {
                *shown = text;
                shown.as_ptr() as usize
            }
            None => 0,
        }
    })
}

extern "C" fn ios_dladdr(address: usize, info: *mut DynamicLinkInfo) -> i32 {
    if info.is_null() {
        return 0;
    }
    if program_loader_image::contains(address) {
        unsafe {
            info.write_unaligned(DynamicLinkInfo {
                file_name: program_loader_image::path_address(),
                file_base: program_loader_image::header(),
                symbol_name: 0,
                symbol_address: 0,
            });
        }
        return 1;
    }
    let Some(file) = images::image_containing(address) else {
        let Some(code) = system_code_at(address) else {
            return 0;
        };
        unsafe {
            info.write_unaligned(DynamicLinkInfo {
                file_name: code.library,
                file_base: program_loader_image::header(),
                symbol_name: code.name,
                symbol_address: if code.name == 0 { 0 } else { address },
            });
        }
        return 1;
    };
    let symbol = crate::loader::nearest_symbol(file, address)
        .filter(|(_, name)| !name.is_empty() && *name != "__mh_execute_header");
    let (symbol_name, symbol_address) = match symbol {
        Some((at, name)) => {
            let address = at.wrapping_add(file.slide) as usize;
            (symbol_text(address, name), address)
        }
        None => (0, 0),
    };
    unsafe {
        info.write_unaligned(DynamicLinkInfo {
            file_name: file.path_address,
            file_base: file.start,
            symbol_name,
            symbol_address,
        });
    }
    1
}

extern "C" fn dyld_stub_binder() -> ! {
    crate::log!("STOP: dyld_stub_binder called (an unbound lazy symbol stub was reached)");
    crate::loader::report::finish(1);
}

extern "C" fn ns_version_of_link_time_library(name: *const libc::c_char) -> i32 {
    let name = unsafe { cstr(name as usize) };
    crate::log!("NSVersionOfLinkTimeLibrary {name}: answered -1");
    LIBRARY_NOT_FOUND
}

fn clear_error() {
    ERROR.with(|error| error.borrow_mut().0 = None);
}

/// Keeps `message` for `dlerror` and gives the null handle.
fn fail(message: String) -> usize {
    ERROR.with(|error| error.borrow_mut().0 = CString::new(message).ok());
    0
}

fn file_handle(file: &'static Loaded) -> usize {
    file as *const Loaded as usize
}

fn system_library(path: &str) -> &'static SystemLibrary {
    let mut libraries = SYSTEM_LIBRARIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(&library) = libraries.iter().find(|library| library.path == path) {
        return library;
    }
    let library = Box::leak(Box::new(SystemLibrary {
        path: path.to_string(),
        opens: AtomicUsize::new(0),
    }));
    libraries.push(library);
    library
}

fn target(handle: usize) -> Option<Target> {
    if let Some(file) = images::all_images()
        .into_iter()
        .find(|&file| file_handle(file) == handle)
    {
        return Some(Target::File(file));
    }
    SYSTEM_LIBRARIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .find(|&&library| library as *const SystemLibrary as usize == handle)
        .map(|&library| Target::System(library))
}

/// What a `dlopen` handle stands for: one of the game's files, or the path of one of Apple's libraries.
pub(crate) fn image_of_handle(handle: usize) -> Option<Result<&'static Loaded, String>> {
    target(handle & !FIRST_ONLY_BIT).map(|target| match target {
        Target::File(file) => Ok(file),
        Target::System(library) => Err(library.path.clone()),
    })
}

/// The name without its leading "_", as a C string kept for the run.
fn symbol_text(address: usize, name: &str) -> usize {
    static TEXTS: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);
    *TEXTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(address)
        .or_insert_with(|| leak_cstr(name.strip_prefix('_').unwrap_or(name)))
}

/// What file `number` itself offers (a thread-local variable: this thread's copy).
/// A Swift name asked of one of Apple's libraries: it is in our layer over that one, if loaded.
fn address_in_layer(files: &[&'static Loaded], name: &str, library: &str) -> Option<usize> {
    let layer = crate::loader::layer_over(library)?;
    let number = files.iter().find(|file| file.path == layer)?.number;
    export_of(files, number, name)
}

fn export_of(files: &[&'static Loaded], number: usize, name: &str) -> Option<usize> {
    crate::loader::find_export(files, number, name).map(|(address, thread_local)| {
        if thread_local {
            thread_variables::address_of(address)
        } else {
            address
        }
    })
}

fn system_address(name: &str, library: &str) -> Option<usize> {
    system_symbols::find(name, Some(library)).map(|(address, _)| address)
}

/// The files from number `first` on in load order, then Apple's libraries.
fn search_files(files: &[&'static Loaded], first: usize, name: &str) -> Option<usize> {
    files
        .iter()
        .skip(first)
        .filter(|file| !file.hidden.load(Ordering::SeqCst))
        .find_map(|file| export_of(files, file.number, name))
        .or_else(|| system_address(name, ZLIB_PATH))
}

/// The file, then what it is linked with, nearest first.
fn search_with_dependencies(files: &[&'static Loaded], number: usize, name: &str) -> Option<usize> {
    let mut waiting = VecDeque::from([number]);
    let mut seen = vec![false; files.len()];
    let mut libraries = Vec::new();
    while let Some(number) = waiting.pop_front() {
        let Some(file) = files.get(number) else {
            continue;
        };
        if std::mem::replace(&mut seen[number], true) {
            continue;
        }
        if let Some(address) = export_of(files, number, name) {
            return Some(address);
        }
        for dependency in &file.dependencies {
            match dependency {
                &Dependency::Image(next) => waiting.push_back(next),
                Dependency::System(path) => libraries.push(path.as_str()),
                Dependency::Layered(path, layer) => {
                    libraries.push(path.as_str());
                    waiting.push_back(*layer);
                }
                Dependency::Missing(_) => {}
            }
        }
    }
    libraries.iter().find_map(|library| system_address(name, library))
}
