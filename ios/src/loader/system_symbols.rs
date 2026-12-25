//! What a name from one of Apple's libraries stands for here.
//!
//! Used by `super::binding` (imports) and `crate::apple_system`'s `dlsym`. Uses the symbol
//! registry, the missing-function trap, `crate::apple_objects` (classes) and
//! `crate::apple::core_data::string` (name constants).
//!
//! Main parts, in order: `find` (what we really have), `Binder` (the same, plus stand-ins
//! for what we lack: traps, name constants, empty data), and the zlib passthrough.

use std::collections::HashMap;

use super::load::LoadReport;
use super::symbols::{self, Kind};
use super::trap::StubPage;

/// Name beginnings that belong to zlib, the one host library passed through.
const ZLIB_NAMES: &[&str] = &[
    "inflate",
    "deflate",
    "gz",
    "compress",
    "uncompress",
    "crc32",
    "adler32",
    "zlib",
    "zError",
    "get_crc_table",
];

/// How the names begin that Swift's compiler asks for only so that a library is loaded.
const LAYER_MARK: &str = "__swift_FORCE_LOAD_$_";

/// The address of a linker name ("_malloc") that one of Apple's libraries offers, if we
/// have it. `library` is the library it is wanted from.
pub fn find(name: &str, library: Option<&str>) -> Option<(usize, Kind)> {
    if let Some(found) = symbols::lookup(name) {
        return Some(found);
    }
    if name.starts_with(LAYER_MARK) {
        static NOTHING: [u64; 1] = [0];
        return Some((NOTHING.as_ptr() as usize, Kind::Data));
    }
    let plain = name.strip_prefix('_').unwrap_or(name);
    if let Some(address) = name
        .strip_prefix('_')
        .and_then(crate::apple::graphics::opengl::core_function)
    {
        return Some((address, Kind::Function));
    }
    if let Some(address) = library.and_then(|library| same_library_function(library, plain)) {
        return Some((address, Kind::Function));
    }
    let (class_name, meta) = class_reference(name)?;
    crate::apple_objects::runtime::existing_class(class_name, meta).map(|class| (class, Kind::Data))
}

/// What a name was given.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Given {
    /// Something a weak import may have too: ours, or a class or name constant.
    Present(usize),
    /// A trap standing for a function we lack.
    Trap(usize),
    /// Zeroed room standing for data we lack.
    Empty(usize),
}

/// Gives imports their values, remembering what each name was given so that every file
/// sharing a name shares it.
#[derive(Default)]
pub(super) struct Binder {
    given: HashMap<String, Given>,
}

impl Binder {
    /// The value of an import from Apple's libraries, standing in for what we lack: a
    /// missing function traps, a string constant holds its own name, other data is zero.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn value(
        &mut self,
        name: &str,
        library: Option<&str>,
        is_function: bool,
        weak_import: bool,
        stubs: &mut StubPage,
        report: &mut LoadReport,
    ) -> usize {
        let pretty = name.strip_prefix('_').unwrap_or(name).to_string();
        match self.given.get(name) {
            Some(&Given::Present(value)) => return value,
            // A weak import never gets a stand-in another file was given.
            Some(Given::Trap(_) | Given::Empty(_)) if weak_import => {
                report.weak_left_empty.insert(pretty);
                return 0;
            }
            Some(&Given::Trap(value)) => return value,
            // A name first taken for data that turns out to be a function gets a trap.
            Some(&Given::Empty(value)) if !is_function => return value,
            _ => {}
        }
        let given = if let Some((address, kind)) = find(name, library) {
            match kind {
                Kind::Function => report.functions_found += 1,
                Kind::Data => report.data_found += 1,
            }
            Given::Present(address)
        } else if let Some((class_name, meta)) = class_reference(name) {
            report.classes_missing.insert(class_name.to_string());
            Given::Present(crate::apple_objects::runtime::placeholder_class(class_name, meta))
        } else if !is_function && looks_like_string_constant(&pretty) {
            // Apple's NSString constants (notification names, keys, domains)
            // nearly always hold their own name as their text.
            report.data_named.insert(pretty.clone());
            Given::Present(symbols::leak(crate::apple::core_data::string::make(&pretty)))
        } else if weak_import {
            // Not remembered: another file may need the same name for real.
            report.weak_left_empty.insert(pretty);
            return 0;
        } else if is_function {
            report.functions_missing.insert(pretty.clone());
            Given::Trap(stubs.stub(&pretty))
        } else {
            report.data_missing.insert(pretty);
            // Zeroed room: reads see 0/null instead of crashing on a bad address.
            Given::Empty(symbols::leak([0u64; 64]))
        };
        self.given.insert(name.to_string(), given);
        match given {
            Given::Present(value) | Given::Trap(value) | Given::Empty(value) => value,
        }
    }
}

/// The class (and whether its metaclass) an "_OBJC_CLASS_$_" name asks for.
fn class_reference(name: &str) -> Option<(&str, bool)> {
    name.strip_prefix("_OBJC_CLASS_$_")
        .map(|class_name| (class_name, false))
        .or_else(|| {
            name.strip_prefix("_OBJC_METACLASS_$_")
                .map(|class_name| (class_name, true))
        })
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

/// Apple libraries whose functions are the same on Linux and Android (same
/// layouts, no extra arguments), so the system's own copy is used.
fn same_library_function(library: &str, name: &str) -> Option<usize> {
    // gzprintf takes extra arguments, which Apple passes differently.
    let (system_names, excluded): (&[&str], &[&str]) = match library.rsplit('/').next()? {
        "libz.1.dylib" | "libz.dylib" => (&["libz.so", "libz.so.1"], &["gzprintf"]),
        _ => return None,
    };
    // The host's search also sees what zlib itself needs, so only zlib's own names.
    if excluded.contains(&name) || !ZLIB_NAMES.iter().any(|beginning| name.starts_with(beginning)) {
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
