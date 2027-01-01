//! Connecting each file's imports to the file or library that offers them.
//!
//! Used by `super::load` while linking and by `dlsym` (`find_export`). Uses
//! `super::{images, system_symbols, export_trie, macho, trap}`.
//!
//! Two-level lookup as dyld does it: an import names the library it comes from by number,
//! or asks for this file, the main program, a search of all files, or the one shared copy
//! of a weak definition (C++ templates). Apple's libraries are the symbol registry.
//!
//! Main parts, in order: `bind` (rebases are done first), `find_export` (a file's offered
//! names, with re-exports), and the lookups behind them.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::Mutex;

use super::export_trie::{KIND_ABSOLUTE, KIND_MASK, KIND_THREAD_LOCAL, WEAK_DEFINITION};
use super::images::{Dependency, Loaded};
use super::load::LoadReport;
use super::macho::{Bind, BindKind, LibraryKind};
use super::system_symbols::{self, Binder};
use super::trap::StubPage;

const SELF_LIBRARY: i64 = 0;
const MAIN_PROGRAM: i64 = -1;
const FLAT_LOOKUP: i64 = -2;
const WEAK_LOOKUP: i64 = -3;
const FEWEST_STUBS: usize = 4096;

/// The definition chosen for each weak name; files loaded later take the same one.
static CHOSEN_WEAK: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);
/// Stand-ins already given out for Apple names.
static BINDER: Mutex<Option<Binder>> = Mutex::new(None);

/// A name a file offers.
pub(super) struct Found {
    pub(super) address: usize,
    /// The address is a thread-local variable's descriptor.
    pub(super) thread_local: bool,
}

/// Moves each new file's own pointers, then fills its imports. `images` is every file in
/// load order, the new ones included.
pub(super) fn bind(images: &[&Loaded], new: &[&Loaded], report: &mut LoadReport) {
    for file in new {
        for &address in &file.image.rebases {
            let place = address.wrapping_add(file.slide) as *mut u64;
            unsafe { place.write_unaligned(place.read_unaligned().wrapping_add(file.slide)) };
        }
    }
    let names: HashSet<&str> = new
        .iter()
        .flat_map(|file| file.image.binds.iter().map(|bind| bind.symbol.as_str()))
        .collect();
    let mut stubs = StubPage::new(names.len().max(FEWEST_STUBS));
    let mut binder = BINDER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let binder = binder.get_or_insert_with(Binder::default);
    // Whether a name is a function: any of the new files calling it says so, and the answer
    // must be known before the first of them is given a stand-in.
    let functions: HashSet<&str> = new
        .iter()
        .flat_map(|file| {
            file.image
                .binds
                .iter()
                .filter(|bind| bind.kind == BindKind::Lazy)
                .map(|bind| bind.symbol.as_str())
                .chain(file.image.stub_names.iter().map(String::as_str))
        })
        .chain(["dyld_stub_binder"])
        .collect();
    for file in new {
        let superclass_slots = objc_superclass_slots(file);
        let mut chosen: HashMap<(i64, &str, bool, bool), usize> = HashMap::new();
        for bind in file.image.binds.iter().filter(|bind| bind.kind != BindKind::Weak) {
            let target_address = bind.address.wrapping_add(file.slide) as usize;
            let is_superclass = superclass_slots.contains(&target_address);
            let key = (
                bind.library_ordinal,
                bind.symbol.as_str(),
                bind.weak_import,
                is_superclass,
            );
            let value = *chosen.entry(key).or_insert_with(|| {
                let is_function = functions.contains(bind.symbol.as_str());
                resolve(
                    images,
                    file,
                    bind,
                    is_function,
                    is_superclass,
                    binder,
                    &mut stubs,
                    report,
                )
            });
            write(file, bind, value);
        }
    }
    // Weak definitions: all files use one. A lone program already uses its own, except C++
    // type_info (`__ZTI*`) that our C++ runtime also offers, so catching a runtime-thrown
    // exception (such as `std::out_of_range` in GNU-libstdc++ games) matches by address.
    for file in new {
        for bind in file.image.binds.iter().filter(|bind| bind.kind == BindKind::Weak) {
            let value = if bind.symbol.starts_with("__ZTI") {
                system_symbols::find(&bind.symbol, None)
                    .map(|(address, _)| address)
                    .or_else(|| (images.len() > 1).then(|| coalesced(images, &bind.symbol)).flatten())
            } else if images.len() > 1 {
                coalesced(images, &bind.symbol)
            } else {
                None
            };
            if let Some(value) = value {
                write(file, bind, value);
            }
        }
    }
    stubs.seal();
}

/// What file `number` offers as `name`, following what it passes on from other libraries.
pub(super) fn find_export(images: &[&Loaded], number: usize, name: &str) -> Option<Found> {
    find_in(images, number, name, &mut HashSet::new())
}

/// The first of all files (skipping ones opened privately) that offers `name`.
pub(super) fn find_anywhere<'a>(
    images: &[&Loaded],
    numbers: impl Iterator<Item = &'a usize>,
    name: &str,
) -> Option<Found> {
    let mut visited = HashSet::new();
    for &number in numbers {
        if images[number].hidden.load(Ordering::Relaxed) {
            continue;
        }
        if let Some(found) = find_in(images, number, name, &mut visited) {
            return Some(found);
        }
    }
    None
}

fn write(file: &Loaded, bind: &Bind, value: usize) {
    let place = bind.address.wrapping_add(file.slide) as *mut u64;
    let written = if bind.weak_import && value == 0 {
        0
    } else {
        (value as u64).wrapping_add(bind.addend as u64)
    };
    unsafe { place.write_unaligned(written) };
}

/// Collects the slid addresses of `superclass` fields on every Objective-C class and metaclass
/// defined in `file` (after rebases have resolved `__objc_classlist` and each class's `isa`).
fn objc_superclass_slots(file: &Loaded) -> HashSet<usize> {
    const DATA_SEGMENTS: &[&str] = &["__DATA", "__DATA_CONST", "__DATA_DIRTY"];
    const POINTER_BYTES: usize = 8;
    let mut slots = HashSet::new();
    for segment in DATA_SEGMENTS {
        let Some(section) = file.image.section(segment, "__objc_classlist") else {
            continue;
        };
        let start = section.address.wrapping_add(file.slide) as usize;
        let count = section.size as usize / POINTER_BYTES;
        for index in 0..count {
            let cell = start + index * POINTER_BYTES;
            let class = unsafe { (cell as *const usize).read_unaligned() };
            if class < file.start || class.saturating_add(2 * POINTER_BYTES) > file.end {
                continue;
            }
            slots.insert(class + POINTER_BYTES);
            let meta = unsafe { (class as *const usize).read_unaligned() };
            if meta >= file.start && meta.saturating_add(2 * POINTER_BYTES) <= file.end {
                slots.insert(meta + POINTER_BYTES);
            }
        }
    }
    slots
}

#[allow(clippy::too_many_arguments)]
fn resolve(
    images: &[&Loaded],
    file: &Loaded,
    bind: &Bind,
    is_function: bool,
    is_superclass: bool,
    binder: &mut Binder,
    stubs: &mut StubPage,
    report: &mut LoadReport,
) -> usize {
    let name = bind.symbol.as_str();
    let mut library = None;
    let found = match bind.library_ordinal {
        SELF_LIBRARY => own_name(images, file.number, name),
        MAIN_PROGRAM => own_name(images, 0, name),
        FLAT_LOOKUP => {
            let all: Vec<usize> = (0..images.len()).collect();
            find_anywhere(images, all.iter(), name).map(|found| found.address)
        }
        WEAK_LOOKUP => coalesced(images, name).or_else(|| own_name(images, file.number, name)),
        ordinal => match usize::try_from(ordinal - 1)
            .ok()
            .and_then(|index| file.dependencies.get(index))
        {
            Some(&Dependency::Image(number)) => {
                let found = find_export(images, number, name).map(|found| found.address);
                if found.is_none() && bind.weak_import {
                    report
                        .weak_left_empty
                        .insert(name.strip_prefix('_').unwrap_or(name).to_string());
                    return 0;
                }
                found
            }
            Some(Dependency::System(path)) => {
                library = Some(path.as_str());
                None
            }
            Some(Dependency::Layered(path, number)) => {
                library = Some(path.as_str());
                find_export(images, *number, name).map(|found| found.address)
            }
            Some(Dependency::Missing(path)) => {
                if bind.weak_import {
                    report
                        .weak_left_empty
                        .insert(name.strip_prefix('_').unwrap_or(name).to_string());
                    return 0;
                }
                library = Some(path.as_str());
                None
            }
            None => None,
        },
    };
    found.unwrap_or_else(|| {
        binder.value(
            name,
            library,
            is_function,
            bind.weak_import,
            is_superclass,
            stubs,
            report,
        )
    })
}

/// A name of the file itself: offered, or only in its symbol table.
fn own_name(images: &[&Loaded], number: usize, name: &str) -> Option<usize> {
    let file = images.get(number)?;
    find_export(images, number, name)
        .map(|found| found.address)
        .or_else(|| {
            file.image
                .symbols
                .iter()
                .find(|symbol| symbol.name == name)
                .map(|symbol| symbol.address.wrapping_add(file.slide) as usize)
        })
}

/// The one definition of a weak name for every file: a strong one if any file has it,
/// else the first in load order. `None` if no file of the game offers it.
fn coalesced(images: &[&Loaded], name: &str) -> Option<usize> {
    let mut chosen = CHOSEN_WEAK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let chosen = chosen.get_or_insert_with(HashMap::new);
    if let Some(&address) = chosen.get(name) {
        return Some(address);
    }
    let offers = |strong: bool| {
        images.iter().find_map(|file| {
            let export = file.image.exports.get(name)?;
            let weak = export.flags & WEAK_DEFINITION != 0;
            (export.reexport.is_none() && weak != strong).then(|| exported_address(file, export.flags, export.offset))
        })
    };
    let address = offers(true).or_else(|| offers(false))?;
    chosen.insert(name.to_string(), address);
    Some(address)
}

fn find_in(images: &[&Loaded], number: usize, name: &str, visited: &mut HashSet<(usize, String)>) -> Option<Found> {
    let file = images.get(number)?;
    if !visited.insert((number, name.to_string())) {
        return None;
    }
    if let Some(export) = file.image.exports.get(name) {
        if let Some((ordinal, imported)) = &export.reexport {
            let index = usize::try_from(*ordinal).ok()?.checked_sub(1)?;
            return from_dependency(images, file.dependencies.get(index)?, imported, visited);
        }
        return Some(Found {
            address: exported_address(file, export.flags, export.offset),
            thread_local: export.flags & KIND_MASK == KIND_THREAD_LOCAL,
        });
    }
    file.image
        .library_kinds
        .iter()
        .zip(&file.dependencies)
        .filter(|(kind, _)| **kind == LibraryKind::Reexport)
        .find_map(|(_, dependency)| from_dependency(images, dependency, name, visited))
}

fn from_dependency(
    images: &[&Loaded],
    dependency: &Dependency,
    name: &str,
    visited: &mut HashSet<(usize, String)>,
) -> Option<Found> {
    match dependency {
        &Dependency::Image(number) => find_in(images, number, name, visited),
        Dependency::System(path) => system_symbols::find(name, Some(path)).map(|(address, _)| Found {
            address,
            thread_local: false,
        }),
        Dependency::Layered(path, number) => find_in(images, *number, name, visited)
            .or_else(|| from_dependency(images, &Dependency::System(path.clone()), name, visited)),
        Dependency::Missing(_) => None,
    }
}

fn exported_address(file: &Loaded, flags: u64, offset: u64) -> usize {
    if flags & KIND_MASK == KIND_ABSOLUTE {
        offset as usize
    } else {
        file.start.wrapping_add(offset as usize)
    }
}
