//! Which of Apple's libraries a built-in method or function belongs to, by its address.
//!
//! On an iPhone every built-in function lies in some library file, and `dladdr` names it. Ours all
//! lie in Game Bridge itself, so the answer is told by the method's class or the function's name.
//!
//! Used by `dladdr` (`crate::apple_system::mach::dynamic_loader`). Uses `super::image_names`,
//! `super::super::runtime` and `crate::loader::symbols`.
//!
//! Main parts, in order: function-name beginnings, `SystemCode`, and `system_code_at`.

use super::super::runtime::lock;
use super::image_names::{library_of, system_path};
use crate::loader::symbols;

const SYSTEM_LIBRARY: &str = "/usr/lib/libSystem.B.dylib";
/// Beginnings of C function names and the library that has such functions. Others are in `SYSTEM_LIBRARY`.
const FUNCTION_PREFIXES: &[(&str, &str)] = &[
    ("objc_", "/usr/lib/libobjc.A.dylib"),
    ("class_", "/usr/lib/libobjc.A.dylib"),
    ("method_", "/usr/lib/libobjc.A.dylib"),
    ("object_", "/usr/lib/libobjc.A.dylib"),
    ("sel_", "/usr/lib/libobjc.A.dylib"),
    ("protocol_", "/usr/lib/libobjc.A.dylib"),
    ("property_", "/usr/lib/libobjc.A.dylib"),
    ("ivar_", "/usr/lib/libobjc.A.dylib"),
    (
        "CF",
        "/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation",
    ),
    ("CG", "/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics"),
    ("CC", "/usr/lib/system/libcommonCrypto.dylib"),
    ("Sec", "/System/Library/Frameworks/Security.framework/Security"),
    (
        "Audio",
        "/System/Library/Frameworks/AudioToolbox.framework/AudioToolbox",
    ),
    ("AU", "/System/Library/Frameworks/AudioToolbox.framework/AudioToolbox"),
    ("al", "/System/Library/Frameworks/OpenAL.framework/OpenAL"),
    ("sqlite3_", "/usr/lib/libsqlite3.dylib"),
    ("NS", "/System/Library/Frameworks/Foundation.framework/Foundation"),
    ("UI", "/System/Library/Frameworks/UIKit.framework/UIKit"),
    (
        "SCNetwork",
        "/System/Library/Frameworks/SystemConfiguration.framework/SystemConfiguration",
    ),
];

/// A built-in method or function: C strings that last for the run.
pub(crate) struct SystemCode {
    /// The library's path.
    pub(crate) library: usize,
    /// Its name, like `-[NSFileManager fileExistsAtPath:]` or `fopen` (0: only the library is known).
    pub(crate) name: usize,
}

/// What is at `address`, when it is code of ours that stands for Apple's.
pub(crate) fn system_code_at(address: usize) -> Option<SystemCode> {
    if let Some(name) = symbols::with(|table| table.function_at(address)) {
        return Some(SystemCode {
            library: system_path(library_of_function(&name)),
            name: symbols::lasting_text(&name),
        });
    }
    if let Some((class, method)) = method_at(address) {
        return Some(SystemCode {
            library: system_path(&library_of(&class)),
            name: symbols::lasting_text(&method),
        });
    }
    let mut host: libc::Dl_info = unsafe { std::mem::zeroed() };
    let known = unsafe { libc::dladdr(address as *const libc::c_void, &mut host) } != 0;
    known.then(|| SystemCode {
        library: system_path(SYSTEM_LIBRARY),
        name: 0,
    })
}

fn library_of_function(name: &str) -> &'static str {
    let begins = |prefix: &str| {
        // "alarm" is not OpenAL's: its names go on with a capital letter, like most of these.
        name.strip_prefix(prefix).is_some_and(|rest| {
            prefix.ends_with('_') || rest.starts_with(|next: char| next.is_ascii_uppercase() || next == '_')
        })
    };
    FUNCTION_PREFIXES
        .iter()
        .find(|(prefix, _)| begins(prefix))
        .map_or(SYSTEM_LIBRARY, |(_, library)| library)
}

/// The class and full name of the built-in method whose code is at `address`. Several methods may
/// share one piece of code; the first by name is taken, so the answer never changes.
fn method_at(address: usize) -> Option<(String, String)> {
    let runtime = lock();
    let mut found: Vec<(String, String)> = Vec::new();
    for record in runtime.classes.values().filter(|record| !record.from_game) {
        for (&selector, _) in record.methods.iter().filter(|(_, &code)| code == address) {
            let sign = if record.meta { '+' } else { '-' };
            let method = format!("{sign}[{} {}]", record.name, runtime.sel_name(selector));
            found.push((record.name.clone(), method));
        }
    }
    found.into_iter().min()
}
