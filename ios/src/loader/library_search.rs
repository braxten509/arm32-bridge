//! Finding the file a library name stands for, by dyld's rules.
//!
//! Used by `super::mapping` (names in load commands) and `super::load` (names given to
//! `dlopen`). Uses `super::swift_libraries`.
//!
//! "@executable_path", "@loader_path" and "@rpath" are replaced, and each candidate is
//! looked for inside the app folder. Names of Apple's own libraries are never files here:
//! their functions come from the symbol registry. Swift's are, where we built them ourselves.
//!
//! Main parts, in order: Apple library names, `Place` and `Asker`, `search`, `expand`,
//! `is_apple_library`.

use std::path::Path;

/// The Apple libraries directly in /usr/lib that a program may open by name.
const USR_LIB_NAMES: &[&str] = &[
    "libSystem.",
    "libc.",
    "libm.",
    "libdl.",
    "libpthread.",
    "libinfo.",
    "libobjc.",
    "libc++.",
    "libc++abi.",
    "libstdc++.",
    "libz.",
    "libbz2.",
    "liblzma.",
    "libsqlite3.",
    "libxml2.",
    "libiconv.",
    "libicucore.",
    "libresolv.",
    "libarchive.",
    "libcompression.",
    "libcharset.",
    "libcommonCrypto.",
    "libnetwork.",
    "libMobileGestalt.",
    "dyld",
];

/// Where a library name leads.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Place {
    /// A file to load: one inside the app (its full, real path), or our own build of one of
    /// Swift's libraries (its path on an iPhone).
    Library(String),
    /// One of Apple's libraries (the path it is known by).
    System(String),
    Nowhere,
}

/// Who asks: what "@loader_path" and "@rpath" stand for.
pub(super) struct Asker<'a> {
    pub executable_path: &'a str,
    pub loader_path: &'a str,
    /// Already expanded, nearest first.
    pub search_folders: &'a [String],
    pub app_folder: &'a str,
}

/// Finds `name`. One that is no full path ("libc.dylib", "thing.framework/thing") is also looked
/// for in the search folders, and a bare file name in /usr/lib, as `dlopen` does.
pub(super) fn search(name: &str, asker: &Asker) -> Place {
    let candidates: Vec<String> = if let Some(rest) = name.strip_prefix("@rpath/") {
        asker
            .search_folders
            .iter()
            .map(|folder| format!("{}/{rest}", folder.trim_end_matches('/')))
            .collect()
    } else if !name.starts_with(['/', '@', '.']) {
        let last = if name.contains('/') {
            name.to_string()
        } else {
            format!("/usr/lib/{name}")
        };
        asker
            .search_folders
            .iter()
            .map(|folder| format!("{}/{name}", folder.trim_end_matches('/')))
            .chain([last])
            .collect()
    } else {
        vec![expand(name, asker.executable_path, asker.loader_path)]
    };
    if let Some(path) = super::swift_libraries::replacement(name) {
        return Place::Library(path);
    }
    let app = std::fs::canonicalize(asker.app_folder).unwrap_or_else(|_| asker.app_folder.into());
    let mut apple = None;
    for candidate in candidates {
        // In the order of the folders, as on an iPhone: a program made with Swift 5 looks at the
        // phone's own libraries before those it brings for older phones.
        if super::swift_libraries::have(&candidate) {
            return Place::Library(candidate);
        }
        if is_apple_library(&candidate) {
            apple.get_or_insert(candidate);
            continue;
        }
        let Ok(real) = std::fs::canonicalize(&candidate) else {
            continue;
        };
        // iOS only runs code signed with the app, so only files inside it.
        if real.is_file() && real.starts_with(&app) {
            return Place::Library(real.to_string_lossy().into_owned());
        }
    }
    apple.map_or(Place::Nowhere, Place::System)
}

/// Replaces a leading "@executable_path" or "@loader_path" with that file's folder.
pub(super) fn expand(name: &str, executable_path: &str, loader_path: &str) -> String {
    for (marker, file) in [("@executable_path", executable_path), ("@loader_path", loader_path)] {
        if let Some(rest) = name.strip_prefix(marker) {
            if rest.is_empty() || rest.starts_with('/') {
                let folder = Path::new(file)
                    .parent()
                    .map(|parent| parent.to_string_lossy().into_owned())
                    .unwrap_or_default();
                return format!("{folder}{rest}");
            }
        }
    }
    name.to_string()
}

/// Whether `path` is where one of Apple's libraries lives on an iPhone.
pub(super) fn is_apple_library(path: &str) -> bool {
    if path.starts_with("/System/Library/") || path.starts_with("/System/iOSSupport/") {
        return true;
    }
    let Some(rest) = path.strip_prefix("/usr/lib/") else {
        return false;
    };
    rest.starts_with("system/") || rest.starts_with("swift/") || USR_LIB_NAMES.iter().any(|name| rest.starts_with(name))
}
