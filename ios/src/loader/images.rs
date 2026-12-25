//! The list of loaded files: the main program and the libraries the game ships.
//!
//! Used by `super::load`, `super::binding`, `super::start_up`, `super::address_names`, and
//! everything that asks which file an address belongs to (`dlfcn`, `dyld`, Objective-C).
//! Uses `super::macho`.
//!
//! Main parts, in order: `Loaded` and `Dependency`, dependency order, the list and its
//! queries, `publish` and the "image added" callbacks of
//! `_dyld_register_func_for_add_image`.
//!
//! The list only grows: a file stays mapped for the rest of the run, as dyld keeps every
//! file that has Objective-C classes or thread-local variables.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Mutex, RwLock};

use super::macho::{Image, LibraryKind};

const LIST_TRIES: usize = 1000;
static IMAGES: RwLock<Vec<&'static Loaded>> = RwLock::new(Vec::new());
/// The game's "image added" callbacks. Held while the list grows, so each callback hears
/// of each file exactly once.
static ADD_CALLBACKS: Mutex<Vec<usize>> = Mutex::new(Vec::new());

/// One mapped Mach-O file.
pub struct Loaded {
    pub image: Image,
    pub slide: u64,
    /// The first mapped byte, which is the Mach-O header.
    pub start: usize,
    pub end: usize,
    pub path: String,
    pub app_folder: String,
    /// Its place in the list (0 is the main program).
    pub number: usize,
    /// What each of its library numbers stands for, in order.
    pub dependencies: Vec<Dependency>,
    /// The folders "@rpath" stands for here: its own, then those of the files that loaded it.
    pub search_folders: Vec<String>,
    /// `path` as a C string that lives as long as the run.
    pub path_address: usize,
    /// Loaded before `main`, so never counted or closed.
    pub at_launch: bool,
    /// How many `dlopen` calls have not been closed.
    pub opens: AtomicUsize,
    /// Opened with RTLD_LOCAL: left out of searches of all files.
    pub hidden: AtomicBool,
}

/// Where a library named by a load command was found.
#[derive(Clone, Debug)]
pub enum Dependency {
    /// Another loaded file, by number.
    Image(usize),
    /// One of Apple's libraries: its names come from the symbol registry.
    System(String),
    /// The same, with our build of Swift's layer over it (a loaded file, by number) asked first.
    Layered(String, usize),
    /// Not in the app.
    Missing(String),
}

impl Loaded {
    /// The game's files this one needs: those marked "upward" (two files that need each
    /// other) or the others.
    pub(super) fn needed(&self, upward: bool) -> impl Iterator<Item = usize> + '_ {
        self.dependencies
            .iter()
            .zip(&self.image.library_kinds)
            .filter(move |(_, kind)| (**kind == LibraryKind::Upward) == upward)
            .filter_map(|(dependency, _)| match dependency {
                Dependency::Image(number) | Dependency::Layered(_, number) => Some(*number),
                _ => None,
            })
    }
}

/// `files` with each one after those it needs, as dyld deals with them.
pub fn dependency_order<'a>(files: &[&'a Loaded]) -> Vec<&'a Loaded> {
    fn visit<'a>(file: &'a Loaded, files: &[&'a Loaded], seen: &mut HashSet<usize>, order: &mut Vec<&'a Loaded>) {
        if !seen.insert(file.number) {
            return;
        }
        let among = |number: usize| files.iter().copied().find(|other| other.number == number);
        for other in file.needed(false).filter_map(among) {
            visit(other, files, seen, order);
        }
        order.push(file);
        for other in file.needed(true).filter_map(among) {
            visit(other, files, seen, order);
        }
    }
    let mut seen = HashSet::new();
    let mut order = Vec::with_capacity(files.len());
    for &file in files {
        visit(file, files, &mut seen, &mut order);
    }
    order
}

/// Every loaded file, in load order.
pub fn all_images() -> Vec<&'static Loaded> {
    IMAGES.read().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
}

pub fn image_count() -> usize {
    IMAGES.read().unwrap_or_else(|poisoned| poisoned.into_inner()).len()
}

pub fn image_at(number: usize) -> Option<&'static Loaded> {
    IMAGES
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(number)
        .copied()
}

/// The file whose memory holds `address`. It waits only briefly, so crash reports may ask.
pub fn image_containing(address: usize) -> Option<&'static Loaded> {
    let holds = |image: &&Loaded| address >= image.start && address < image.end;
    for _ in 0..LIST_TRIES {
        match IMAGES.try_read() {
            Ok(images) => return images.iter().copied().find(holds),
            // The list is being added to.
            Err(_) => std::thread::yield_now(),
        }
    }
    super::load::try_loaded().filter(holds)
}

/// Whether `address` lies in any of the game's own files.
pub fn is_game_code(address: usize) -> bool {
    image_containing(address).is_some()
}

/// Adds newly linked files and gives the callbacks to tell about them.
pub(super) fn publish(new: &[&'static Loaded]) -> Vec<usize> {
    let callbacks = ADD_CALLBACKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    IMAGES
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .extend_from_slice(new);
    super::address_names::forget_method_names();
    callbacks.clone()
}

/// Keeps a callback for files loaded later, and calls it for those loaded already.
pub fn register_add_callback(callback: usize) {
    if callback == 0 {
        return;
    }
    let present = {
        let mut callbacks = ADD_CALLBACKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        callbacks.push(callback);
        all_images()
    };
    for image in present {
        call_add_callback(callback, image);
    }
}

pub(super) fn call_add_callback(callback: usize, image: &Loaded) {
    let handler: extern "C" fn(usize, isize) = unsafe { std::mem::transmute(callback) };
    handler(image.start, image.slide as isize);
}
