//! Putting a Mach-O file and the app libraries it needs into memory.
//!
//! Used by `super::load` while linking. Uses `super::{images, library_search, macho,
//! export_trie}`. Nothing is bound here: `super::binding` does that once all are mapped.
//!
//! Main parts, in order: `Mapper` (follows load commands, each file once), mapping one
//! file, `protect` (final memory access) and export lists for files without one.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicUsize};

use super::export_trie::{Export, WEAK_DEFINITION};
use super::images::{Dependency, Loaded};
use super::library_search::{self, Asker, Place};
use super::macho::{Image, LibraryKind, FILE_TYPE_EXECUTABLE};
use super::swift_libraries;

/// How every name made by Swift 5 and later starts in a program.
const SWIFT_NAME_START: &str = "_$s";
/// Symbol-table bits: a name seen outside the file, one hidden again, a weak definition.
const SYMBOL_EXTERNAL: u8 = 0x01;
const SYMBOL_PRIVATE_EXTERNAL: u8 = 0x10;
const SYMBOL_WEAK_DEFINITION: u16 = 0x80;

/// Maps one group of files: the one asked for and what it needs that is not loaded yet.
pub(super) struct Mapper<'a> {
    pub(super) loaded: &'a [&'static Loaded],
    pub(super) app_folder: &'a str,
    pub(super) executable_path: String,
    /// Before `main` a missing library is only logged; `dlopen` fails instead.
    pub(super) at_launch: bool,
    pub(super) mapped: Vec<Loaded>,
}

impl Mapper<'_> {
    /// Maps the file at `path` and, in turn, its libraries; gives its number.
    /// `inherited` are the "@rpath" folders of the files that need it.
    pub(super) fn add(&mut self, path: &str, inherited: &[String]) -> Result<usize, String> {
        let number = self.loaded.len() + self.mapped.len();
        let mut file = map_file(path, self.app_folder)?;
        let is_program = number == 0;
        if !is_program && file.image.file_type == FILE_TYPE_EXECUTABLE {
            unmap(&file);
            return Err(format!("{path} is a program, not a library"));
        }
        file.number = number;
        file.at_launch = self.at_launch;
        if is_program {
            self.executable_path = file.path.clone();
        }
        let mut search_folders: Vec<String> = file
            .image
            .search_folders
            .iter()
            .map(|folder| library_search::expand(folder, &self.executable_path, &file.path))
            .collect();
        search_folders.extend(inherited.iter().cloned());
        file.search_folders = search_folders.clone();
        let libraries: Vec<(String, LibraryKind)> = file
            .image
            .libraries
            .iter()
            .cloned()
            .zip(file.image.library_kinds.iter().copied())
            .collect();
        let asked_for_swift: HashSet<i64> = file
            .image
            .binds
            .iter()
            .filter(|bind| bind.symbol.starts_with(SWIFT_NAME_START))
            .map(|bind| bind.library_ordinal)
            .collect();
        let loader_path = file.path.clone();
        let index = self.mapped.len();
        self.mapped.push(file);
        let mut dependencies = Vec::with_capacity(libraries.len());
        for (index, (name, kind)) in libraries.into_iter().enumerate() {
            let needed = self.need(&name, kind, &loader_path, &search_folders)?;
            dependencies.push(match needed {
                Dependency::System(path) if asked_for_swift.contains(&(index as i64 + 1)) => {
                    self.layered(path, &loader_path, &search_folders)?
                }
                needed => needed,
            });
        }
        self.mapped[index].dependencies = dependencies;
        Ok(number)
    }

    /// One of Apple's libraries that is asked for Swift names: with our layer over it, if there is one.
    fn layered(&mut self, path: String, loader_path: &str, folders: &[String]) -> Result<Dependency, String> {
        let Some(layer) = swift_libraries::layer_over(&path) else {
            return Ok(Dependency::System(path));
        };
        Ok(match self.need(&layer, LibraryKind::Normal, loader_path, folders)? {
            Dependency::Image(number) => Dependency::Layered(path, number),
            _ => Dependency::System(path),
        })
    }

    /// The number of a mapped or loaded file with this path or install name.
    ///
    /// Where one of Swift's libraries is already loaded from the app, it also stands for the
    /// phone's: two copies would not know each other's types.
    pub(super) fn find(&self, path: &str, install_name: &str) -> Option<usize> {
        let swift = swift_libraries::swift_name(path);
        self.loaded
            .iter()
            .copied()
            .chain(self.mapped.iter())
            .find(|file| {
                file.path == path
                    || (file.number == 0
                        && std::fs::canonicalize(&file.path).is_ok_and(|real| real.as_os_str() == path))
                    || file.image.install_name.as_deref() == Some(install_name)
                    || swift.is_some_and(|name| file.path.rsplit('/').next() == Some(name))
            })
            .map(|file| file.number)
    }

    /// Takes back everything mapped from the `keep`th file on.
    pub(super) fn drop_from(&mut self, keep: usize) {
        for file in self.mapped.drain(keep..) {
            unmap(&file);
        }
    }

    fn need(
        &mut self,
        name: &str,
        kind: LibraryKind,
        loader_path: &str,
        search_folders: &[String],
    ) -> Result<Dependency, String> {
        // Apple's libraries are named by where they are on the phone.
        let apples = name.starts_with("/usr/lib/") || name.starts_with("/System/");
        if apples && !swift_libraries::have(name) {
            return Ok(Dependency::System(name.to_string()));
        }
        if let Some(number) = self.find(name, name) {
            return Ok(Dependency::Image(number));
        }
        let asker = Asker {
            executable_path: &self.executable_path,
            loader_path,
            search_folders,
            app_folder: self.app_folder,
        };
        let problem = match library_search::search(name, &asker) {
            Place::System(path) => return Ok(Dependency::System(path)),
            Place::Nowhere => format!("Library not loaded: {name}, referenced from {loader_path}"),
            Place::Library(path) => {
                if let Some(number) = self.find(&path, name) {
                    return Ok(Dependency::Image(number));
                }
                let keep = self.mapped.len();
                match self.add(&path, search_folders) {
                    Ok(number) => return Ok(Dependency::Image(number)),
                    Err(error) => {
                        self.drop_from(keep);
                        format!("Library not loaded: {name}, referenced from {loader_path}: {error}")
                    }
                }
            }
        };
        if kind != LibraryKind::Weak {
            if !self.at_launch {
                return Err(problem);
            }
            crate::log!("{problem}; its names are answered by the stand-ins");
        }
        Ok(Dependency::Missing(name.to_string()))
    }
}

/// Gives each segment the access the file asks for (never writable and runnable).
pub(super) fn protect(loaded: &Loaded) -> Result<(), String> {
    let base = loaded.image.base_address();
    for segment in loaded
        .image
        .segments
        .iter()
        .filter(|segment| segment.name != "__PAGEZERO")
    {
        let at = loaded.start + (segment.vm_address - base) as usize;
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
            super::load::clear_cache(at, at + size);
        }
        if unsafe { libc::mprotect(at as *mut _, size, flags) } != 0 {
            return Err(format!("can't set access for segment {}", segment.name));
        }
    }
    Ok(())
}

pub(super) fn unmap(loaded: &Loaded) {
    unsafe { libc::munmap(loaded.start as *mut _, loaded.end - loaded.start) };
}

/// Reads a file and copies its segments into new memory, not yet fixed up.
fn map_file(path: &str, app_folder: &str) -> Result<Loaded, String> {
    let file = swift_libraries::read(path).map_err(|error| format!("can't read {path}: {error}"))?;
    let mut image = Image::parse(&file).map_err(|error| error.to_string())?;
    if image.encrypted {
        return Err("this program is still encrypted by the App Store".into());
    }
    if image.exports.is_empty() {
        image.exports = exports_from_symbols(&image);
    }
    let base = image.base_address();
    let top = image
        .segments
        .iter()
        .filter(|segment| segment.name != "__PAGEZERO")
        .map(|segment| segment.vm_address.saturating_add(segment.vm_size))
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
        let Some(bytes) = from.checked_add(size).and_then(|past| image.data.get(from..past)) else {
            unsafe { libc::munmap(memory, span) };
            return Err(format!("segment {} lies outside the file", segment.name));
        };
        let to = (segment.vm_address - base) as usize;
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (start + to) as *mut u8, size) };
    }
    Ok(Loaded {
        slide,
        start,
        end: start + span,
        path: path.to_string(),
        app_folder: app_folder.to_string(),
        number: 0,
        dependencies: Vec::new(),
        search_folders: Vec::new(),
        path_address: super::symbols::leak_cstr(path),
        at_launch: false,
        opens: AtomicUsize::new(0),
        hidden: AtomicBool::new(false),
        image,
    })
}

/// For a file without an export list: its symbol table's outside names.
fn exports_from_symbols(image: &Image) -> std::collections::HashMap<String, Export> {
    let base = image.base_address();
    image
        .symbols
        .iter()
        .filter(|symbol| symbol.kind & SYMBOL_EXTERNAL != 0 && symbol.kind & SYMBOL_PRIVATE_EXTERNAL == 0)
        .filter(|symbol| symbol.address >= base)
        .map(|symbol| {
            let flags = if symbol.description & SYMBOL_WEAK_DEFINITION != 0 {
                WEAK_DEFINITION
            } else {
                0
            };
            let export = Export {
                flags,
                offset: symbol.address - base,
                reexport: None,
            };
            (symbol.name.clone(), export)
        })
        .collect()
}
