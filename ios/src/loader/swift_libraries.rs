//! Our own builds of Swift's open libraries, standing at Apple's /usr/lib/swift.
//!
//! Used by `super::library_search` (whether we have one), `super::mapping` (its bytes) and
//! `apple_objects::runtime` (whether a game runs on ours).
//! Uses the packed libraries that `build/swift_libraries.rs` put into this program.
//!
//! Games for iOS 12.2 and later expect Swift's library on the phone instead of bringing it.
//! `ios/swift_libraries/build.sh` builds the open source ones for the iPhone; a library we
//! have not built stays one of Apple's, answered by the symbol registry.
//!
//! Main parts, in order: the packed libraries, `is_our_swift`, `have`, `replacement`,
//! `layer_over`, `read`.

use std::io::{Error, ErrorKind};
use std::path::PathBuf;

/// Where an iPhone keeps them.
const APPLE_FOLDER: &str = "/usr/lib/swift/";
/// Names a folder of libraries to use instead of the packed ones, to try a new build of them.
const FOLDER_SETTING: &str = "IOS_SWIFT_LIBRARIES";
/// Each library's file name, its size, and its packed bytes.
const PACKED: &[(&str, usize, &[u8])] = include!(concat!(env!("OUT_DIR"), "/swift_libraries.rs"));

/// The async library counts an iPhone's clock ticks itself; only our build knows ours are
/// nanoseconds. It is newer than any an app brings, and works in place of them.
const REPLACED_NAME: &str = "libswift_Concurrency.dylib";

/// The parts Apple split its Swift layer over the C library into.
const DARWIN_PARTS: [&str; 8] = [
    "_Builtin_float",
    "_errno",
    "_math",
    "_signal",
    "_stdio",
    "_time",
    "sys_time",
    "unistd",
];

/// The name of a library that lies straight in Apple's Swift folder.
pub(super) fn swift_name(path: &str) -> Option<&str> {
    path.strip_prefix(APPLE_FOLDER).filter(|name| !name.contains('/'))
}

fn file_to_try(name: &str) -> Option<PathBuf> {
    // The engine with Unicorn never takes these libraries in: their licenses don't go together.
    if !cfg!(feature = "swift_libraries") {
        return None;
    }
    let file = PathBuf::from(std::env::var_os(FOLDER_SETTING)?).join(name);
    file.is_file().then_some(file)
}

fn packed(name: &str) -> Option<&'static (&'static str, usize, &'static [u8])> {
    PACKED.iter().find(|(known, ..)| *known == name)
}

/// Whether this file is our own build of Swift's main library.
pub(crate) fn is_our_swift(file: &super::Loaded) -> bool {
    swift_name(&file.path) == Some("libswiftCore.dylib")
}

/// Whether we have our own build of the library at `path` on an iPhone.
pub(super) fn have(path: &str) -> bool {
    swift_name(path).is_some_and(|name| packed(name).is_some() || file_to_try(name).is_some())
}

/// Our own build to use instead of a library an app brings, if `name` asks for such a one.
pub(super) fn replacement(name: &str) -> Option<String> {
    let path = format!("{APPLE_FOLDER}{REPLACED_NAME}");
    (name.rsplit('/').next() == Some(REPLACED_NAME) && have(&path)).then_some(path)
}

/// Our Swift layer over one of Apple's libraries, by the paths both have on an iPhone.
///
/// Since iOS 16 Apple keeps the layers inside its frameworks, and the C library's in several
/// small ones, so newer programs look for the same names there.
pub(crate) fn layer_over(path: &str) -> Option<String> {
    let name = match swift_name(path) {
        Some(small) if DARWIN_PARTS.iter().any(|part| small == format!("libswift{part}.dylib")) => "Darwin",
        // Programs that also run before iOS 26 look for its newer types here; ours are in the standard library.
        Some("libswiftCompatibilitySpan.dylib") => "Core",
        Some(_) => return None,
        None => path.strip_prefix("/System/Library/")?.rsplit('/').next()?,
    };
    // Since iOS 18 Apple keeps SwiftUI in two parts; ours is one.
    let name = if name == "SwiftUICore" { "SwiftUI" } else { name };
    let layer = format!("{APPLE_FOLDER}libswift{name}.dylib");
    have(&layer).then_some(layer)
}

/// The file at `path`: our own build of a Swift library, or a file of the app.
pub(super) fn read(path: &str) -> std::io::Result<Vec<u8>> {
    let Some(name) = swift_name(path) else {
        return std::fs::read(path);
    };
    if let Some(file) = file_to_try(name) {
        return std::fs::read(file);
    }
    let Some(&(_, size, bytes)) = packed(name) else {
        return Err(ErrorKind::NotFound.into());
    };
    miniz_oxide::inflate::decompress_to_vec_with_limit(bytes, size)
        .map_err(|error| Error::new(ErrorKind::InvalidData, error.to_string()))
}
