//! Symbol registry mapping Apple import names to host function and data addresses.
//!
//! Used by `super::run` (during registration), `super::load` (to bind Mach-O imports), and
//! every stand-in module (`apple_objects`, `apple_system`, `fw`, `cxx`). Uses `std::collections::HashMap`.
//!
//! Main parts, in order: `Kind`, `Registry`, global `with` / `lookup`, and permanent `leak` / `leak_cstr` /
//! `lasting_text`.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const DARWIN_SYMBOL_SUFFIXES: &[&str] = &[
    "$UNIX2003",
    "$INODE64",
    "$NOCANCEL",
    "$DARWIN_EXTSN",
    "$DARWIN_EXTSN_NOCANCEL",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Function,
    Data,
}

#[derive(Default)]
pub struct Registry {
    entries: HashMap<String, (usize, Kind)>,
}

impl Registry {
    pub fn function(&mut self, name: &str, address: usize) {
        self.entries.insert(name.to_string(), (address, Kind::Function));
    }

    pub fn data(&mut self, name: &str, address: usize) {
        self.entries.insert(name.to_string(), (address, Kind::Data));
    }

    pub fn get(&self, name: &str) -> Option<(usize, Kind)> {
        self.entries.get(name).copied()
    }

    /// The name of the function at `address`: the first by name when several share it.
    pub fn function_at(&self, address: usize) -> Option<String> {
        self.entries
            .iter()
            .filter(|(_, &entry)| entry == (address, Kind::Function))
            .map(|(name, _)| name)
            .min()
            .cloned()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

pub fn with<R>(action: impl FnOnce(&mut Registry) -> R) -> R {
    action(&mut registry().lock().unwrap())
}

/// Looks up an Apple symbol name such as "_malloc" or "_OBJC_CLASS_$_NSObject".
pub fn lookup(apple_name: &str) -> Option<(usize, Kind)> {
    let name = apple_name.strip_prefix('_').unwrap_or(apple_name);
    with(|table| {
        table.get(name).or_else(|| {
            DARWIN_SYMBOL_SUFFIXES
                .iter()
                .find_map(|suffix| name.strip_suffix(suffix).and_then(|base| table.get(base)))
        })
    })
}

/// Gives the address of a value that lives for the rest of the run.
pub fn leak<T>(value: T) -> usize {
    Box::into_raw(Box::new(value)) as usize
}

/// A C string that lives for the rest of the run.
pub fn leak_cstr(text: &str) -> usize {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    Box::leak(bytes.into_boxed_slice()).as_ptr() as usize
}

/// Like `leak_cstr`, but one text is made only once however often it is asked for.
pub fn lasting_text(text: &str) -> usize {
    static TEXTS: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);
    *TEXTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(text.to_string())
        .or_insert_with(|| leak_cstr(text))
}

fn registry() -> &'static Mutex<Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(Registry::default()))
}
