//! `NSFileManager` file-system inspection, directory traversal, and file copy/move/remove hooks.
//!
//! Used by `super::register` at startup. Uses `crate::apple::core_data::{collections, data,
//! string}`, `crate::apple::services::extras`, `crate::apple::shared::{counted, object}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: epoch/fallback constants and singleton storage, `register`, path and
//! error helpers, and `NSFileManager` Objective-C class and instance methods.

use std::io;
use std::path::Path;
use std::sync::OnceLock;

use super::file_errors::{file_error, give, Doing};
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::{extras, paths};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

/// Seconds between Unix epoch (1970-01-01) and Apple `NSDate` epoch (2001-01-01).
const APPLE_EPOCH_OFFSET_SECONDS: f64 = 978_307_200.0;
/// `NSFileNoSuchFileError` code inside `NSCocoaErrorDomain`.
const FILE_ERROR_CODE: isize = 4;
/// Fallback free space reported when `statvfs` fails (8 GiB).
const FALLBACK_FREE_BYTES: i64 = 8 << 30;
/// Fallback total filesystem size reported when `statvfs` fails (16 GiB).
const FALLBACK_TOTAL_BYTES: i64 = 16 << 30;
/// Byte offset of the timestamp `f64` inside an `NSDate` instance.
const DATE_VALUE_OFFSET: usize = 8;

static MANAGER: OnceLock<Id> = OnceLock::new();

/// Registers the `NSFileModificationDate` constant and the `NSFileManager` class methods.
pub(super) fn register(registry: &mut Registry) {
    // The attribute key for a file's modification date.
    registry.data("NSFileModificationDate", leak(string::make("NSFileModificationDate")));
    let manager = define_class("NSFileManager", "NSObject", 8);
    class_methods(manager, &[("defaultManager", default_manager as usize)]);
    methods(
        manager,
        &[
            ("fileExistsAtPath:", file_exists as usize),
            ("fileExistsAtPath:isDirectory:", file_exists_is_directory as usize),
            (
                "createDirectoryAtPath:withIntermediateDirectories:attributes:error:",
                create_directory as usize,
            ),
            ("removeItemAtPath:error:", remove_item as usize),
            ("moveItemAtPath:toPath:error:", move_item as usize),
            ("copyItemAtPath:toPath:error:", copy_item as usize),
            ("contentsOfDirectoryAtPath:error:", contents_of_directory as usize),
            ("attributesOfItemAtPath:error:", attributes_of_item as usize),
            (
                "attributesOfFileSystemForPath:error:",
                attributes_of_file_system as usize,
            ),
            ("createFileAtPath:contents:attributes:", create_file as usize),
            ("contentsAtPath:", contents_at_path as usize),
            ("isReadableFileAtPath:", is_readable as usize),
            ("isWritableFileAtPath:", is_writable as usize),
            ("isDeletableFileAtPath:", is_writable as usize),
            ("currentDirectoryPath", current_directory as usize),
            ("URLForUbiquityContainerIdentifier:", ubiquity_container as usize),
            // An app without the App Group permission gets nil; no group is shared here.
            (
                "containerURLForSecurityApplicationGroupIdentifier:",
                ubiquity_container as usize,
            ),
            ("enumeratorAtPath:", enumerator_at_path as usize),
            (
                "stringWithFileSystemRepresentation:length:",
                string_with_file_system_representation as usize,
            ),
            (
                "fileSystemRepresentationWithPath:",
                file_system_representation_with_path as usize,
            ),
        ],
    );
    super::file_manager_extras::register(manager);
    super::standard_folders::register(manager);
}

pub(super) fn path_of(object: Id) -> String {
    string::get(object)
}

pub(super) fn set_error(error: *mut Id, message: String) {
    crate::log!("file manager: {message}");
    if !error.is_null() {
        unsafe { *error = extras::error_autoreleased("NSCocoaErrorDomain", FILE_ERROR_CODE, &message) };
    }
}

/// Answers yes, or no with the reason in `error`.
pub(super) fn answered(result: io::Result<()>, doing: Doing, path: &str, error: *mut Id) -> bool {
    match result {
        Ok(()) => true,
        Err(problem) => {
            give(error, file_error(doing, path, &problem));
            false
        }
    }
}

/// Converts Unix filesystem metadata into an `NSFileAttributes` dictionary.
pub(super) fn attributes_from_metadata(metadata: &std::fs::Metadata) -> Id {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let kind = if metadata.file_type().is_symlink() {
        "NSFileTypeSymbolicLink"
    } else if metadata.is_dir() {
        "NSFileTypeDirectory"
    } else {
        "NSFileTypeRegular"
    };
    let timestamp = |result: std::io::Result<std::time::SystemTime>| -> Id {
        let unix = result
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs_f64())
            .unwrap_or(0.0);
        let date = runtime::send(runtime::class_named("NSDate"), "alloc", &[]);
        unsafe { *((date + DATE_VALUE_OFFSET) as *mut f64) = unix - APPLE_EPOCH_OFFSET_SECONDS };
        date
    };
    let modified = timestamp(metadata.modified());
    let created = timestamp(metadata.created().or_else(|_| metadata.modified()));
    collections::dictionary_from(&[
        (
            string::hand_out("NSFileSize"),
            collections::number_int(metadata.len() as i64),
        ),
        (string::hand_out("NSFileType"), string::hand_out(kind)),
        (string::hand_out("NSFileModificationDate"), modified),
        (string::hand_out("NSFileCreationDate"), created),
        (
            string::hand_out("NSFilePosixPermissions"),
            collections::number_int((metadata.permissions().mode() & 0o7777) as i64),
        ),
        (
            string::hand_out("NSFileOwnerAccountID"),
            collections::number_int(metadata.uid() as i64),
        ),
        (
            string::hand_out("NSFileGroupOwnerAccountID"),
            collections::number_int(metadata.gid() as i64),
        ),
        // The account all apps run as on an iPhone.
        (
            string::hand_out("NSFileGroupOwnerAccountName"),
            string::hand_out("mobile"),
        ),
        (
            string::hand_out("NSFileExtensionHidden"),
            collections::number_bool(false),
        ),
        (
            string::hand_out("NSFileReferenceCount"),
            collections::number_int(metadata.nlink() as i64),
        ),
        (
            string::hand_out("NSFileSystemNumber"),
            collections::number_int(metadata.dev() as i64),
        ),
        (
            string::hand_out("NSFileSystemFileNumber"),
            collections::number_int(metadata.ino() as i64),
        ),
    ])
}

extern "C" fn default_manager(_class: Class, _selector: Sel) -> Id {
    *MANAGER.get_or_init(|| runtime::alloc_instance(runtime::class_named("NSFileManager")))
}

extern "C" fn file_exists(_this: Id, _selector: Sel, path: Id) -> bool {
    path != 0 && Path::new(&paths::host_path_string(&path_of(path))).exists()
}

extern "C" fn file_exists_is_directory(_this: Id, _selector: Sel, path: Id, is_directory: *mut u8) -> bool {
    if path == 0 {
        return false;
    }
    match std::fs::metadata(paths::host_path_string(&path_of(path))) {
        Ok(metadata) => {
            if !is_directory.is_null() {
                unsafe { *is_directory = metadata.is_dir() as u8 };
            }
            true
        }
        Err(_) => false,
    }
}

extern "C" fn create_directory(
    _this: Id,
    _selector: Sel,
    path: Id,
    intermediate: u8,
    _attributes: Id,
    error: *mut Id,
) -> bool {
    let path = path_of(path);
    let result = if intermediate != 0 {
        std::fs::create_dir_all(&path)
    } else {
        std::fs::create_dir(&path)
    };
    answered(result, Doing::Saving, &path, error)
}

extern "C" fn remove_item(_this: Id, _selector: Sel, path: Id, error: *mut Id) -> bool {
    let path = path_of(path);
    let result = match std::fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.is_dir() => std::fs::remove_dir_all(&path),
        Ok(_) => std::fs::remove_file(&path),
        Err(io_error) => Err(io_error),
    };
    answered(result, Doing::Removing, &path, error)
}

extern "C" fn move_item(_this: Id, _selector: Sel, from: Id, to: Id, error: *mut Id) -> bool {
    let (source, destination) = (path_of(from), path_of(to));
    let result = moved(Path::new(&source), Path::new(&destination));
    answered(result, Doing::Moving(&destination), &source, error)
}

/// The destination check and move are one operation, even with concurrent writers.
fn moved(source: &Path, destination: &Path) -> io::Result<()> {
    if source == destination {
        return std::fs::symlink_metadata(source).map(|_| ());
    }
    super::replacing::rename_with_flags(source, destination, super::replacing::KEEP_WHAT_IS_THERE)
}

extern "C" fn copy_item(_this: Id, _selector: Sel, from: Id, to: Id, error: *mut Id) -> bool {
    copied(&path_of(from), &path_of(to), error)
}

/// Copies a file or folder; Apple never copies over another item.
pub(super) fn copied(source: &str, destination: &str, error: *mut Id) -> bool {
    if let Err(problem) = std::fs::symlink_metadata(source) {
        return answered(Err(problem), Doing::Reading, source, error);
    }
    let (from, to) = (Path::new(source), Path::new(destination));
    let result = if std::fs::symlink_metadata(to).is_ok() {
        Err(io::Error::from_raw_os_error(libc::EEXIST))
    } else {
        super::file_manager_extras::copy_tree(from, to)
    };
    answered(result, Doing::Copying(destination), source, error)
}

extern "C" fn contents_of_directory(_this: Id, _selector: Sel, path: Id, error: *mut Id) -> Id {
    match std::fs::read_dir(path_of(path)) {
        Ok(entries) => {
            let mut names: Vec<String> = entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            let list: Vec<Id> = names.iter().map(|name| string::hand_out(name)).collect();
            collections::array_from(&list)
        }
        Err(problem) => {
            give(error, file_error(Doing::ListingFolder, &path_of(path), &problem));
            0
        }
    }
}

extern "C" fn attributes_of_item(_this: Id, _selector: Sel, path: Id, error: *mut Id) -> Id {
    match std::fs::symlink_metadata(paths::host_path_string(&path_of(path))) {
        Ok(metadata) => attributes_from_metadata(&metadata),
        Err(problem) => {
            give(error, file_error(Doing::Reading, &path_of(path), &problem));
            0
        }
    }
}

extern "C" fn attributes_of_file_system(_this: Id, _selector: Sel, path: Id, _error: *mut Id) -> Id {
    let path = std::ffi::CString::new(path_of(path)).unwrap_or_default();
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    let (free, size) = if unsafe { libc::statvfs(path.as_ptr(), &mut stats) } == 0 {
        (
            stats.f_bavail as i64 * stats.f_frsize as i64,
            stats.f_blocks as i64 * stats.f_frsize as i64,
        )
    } else {
        (FALLBACK_FREE_BYTES, FALLBACK_TOTAL_BYTES)
    };
    collections::dictionary_from(&[
        (string::hand_out("NSFileSystemFreeSize"), collections::number_int(free)),
        (string::hand_out("NSFileSystemSize"), collections::number_int(size)),
    ])
}

extern "C" fn create_file(_this: Id, _selector: Sel, path: Id, contents: Id, attributes: Id) -> bool {
    let target = path_of(path);
    super::file_errors::stage_write(Path::new(&target), &data::bytes(contents), false, |temporary| {
        super::file_manager_extras::apply_attributes(attributes, temporary)
    })
    .is_ok()
}

extern "C" fn contents_at_path(_this: Id, _selector: Sel, path: Id) -> Id {
    match std::fs::read(paths::host_path_string(&path_of(path))) {
        Ok(bytes) => counted::autorelease(data::make(&bytes)),
        Err(_) => 0,
    }
}

extern "C" fn is_readable(_this: Id, _selector: Sel, path: Id) -> bool {
    let path = std::ffi::CString::new(paths::host_path_string(&path_of(path))).unwrap_or_default();
    unsafe { libc::access(path.as_ptr(), libc::R_OK) == 0 }
}

extern "C" fn is_writable(_this: Id, _selector: Sel, path: Id) -> bool {
    let path = std::ffi::CString::new(path_of(path)).unwrap_or_default();
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}

extern "C" fn current_directory(_this: Id, _selector: Sel) -> Id {
    string::make(
        &std::env::current_dir()
            .map(|directory| directory.to_string_lossy().into_owned())
            .unwrap_or_default(),
    )
}

extern "C" fn ubiquity_container(_this: Id, _selector: Sel, _identifier: Id) -> Id {
    0
}

extern "C" fn enumerator_at_path(_this: Id, _selector: Sel, path: Id) -> Id {
    fn walk(base: &Path, here: &Path, out: &mut Vec<String>) {
        if let Ok(entries) = std::fs::read_dir(here) {
            let mut entries: Vec<_> = entries.filter_map(|entry| entry.ok()).collect();
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                let full = entry.path();
                if let Ok(relative) = full.strip_prefix(base) {
                    out.push(relative.to_string_lossy().into_owned());
                }
                if entry.file_type().map(|file_type| file_type.is_dir()).unwrap_or(false) {
                    walk(base, &full, out);
                }
            }
        }
    }
    let base = std::path::PathBuf::from(path_of(path));
    let mut names = Vec::new();
    walk(&base, &base, &mut names);
    collections::enumerator(names.iter().map(|name| string::make(name)).collect())
}

/// Converts raw UTF-8 file-system path bytes into an `NSString`.
extern "C" fn string_with_file_system_representation(_this: Id, _selector: Sel, bytes: *const u8, length: usize) -> Id {
    if bytes.is_null() {
        return 0;
    }
    let raw = unsafe { std::slice::from_raw_parts(bytes, length) };
    string::make(&String::from_utf8_lossy(raw))
}

extern "C" fn file_system_representation_with_path(_this: Id, _selector: Sel, path: Id) -> usize {
    runtime::send(path, "fileSystemRepresentation", &[])
}
