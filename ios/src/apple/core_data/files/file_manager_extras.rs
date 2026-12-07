//! Extended URL, symlink, attribute, traversal, and offline iCloud methods for `NSFileManager`.
//!
//! Companion module called by `super::file_manager::register` so `file_manager.rs` stays concise
//! while exposing Apple's full iOS 6.1 `NSFileManager` selector surface.
//!
//! Uses `super::file_manager`, `crate::apple::core_data::{collections, foundation, string}`,
//! `crate::apple::services::extras`, `crate::apple::shared::{object, properties, stubs}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: enumeration flag constants, `register`, recursive copy/equality/walk
//! helpers, URL-based file operations, legacy path operations, and offline iCloud stubs.

use std::ffi::CString;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};

use super::file_manager::{attributes_from_metadata, path_of, set_error};
use crate::apple::core_data::{collections, foundation, string};
use crate::apple::services::extras;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const APPLE_EPOCH_OFFSET_SECONDS: f64 = 978_307_200.0;
const SKIP_SUBDIRECTORY_DESCENDANTS: usize = 1 << 0;
const SKIP_HIDDEN_FILES: usize = 1 << 2;

/// Attaches extended `NSFileManager` URL, link, attribute, and offline iCloud methods.
pub(super) fn register(manager: Class) {
    methods(
        manager,
        &[
            (
                "contentsOfDirectoryAtURL:includingPropertiesForKeys:options:error:",
                contents_of_directory_url as usize,
            ),
            (
                "createDirectoryAtURL:withIntermediateDirectories:attributes:error:",
                create_directory_url as usize,
            ),
            ("copyItemAtURL:toURL:error:", copy_item_url as usize),
            ("moveItemAtURL:toURL:error:", move_item_url as usize),
            ("removeItemAtURL:error:", remove_item_url as usize),
            ("URLsForDirectory:inDomains:", urls_for_directory as usize),
            (
                "URLForDirectory:inDomain:appropriateForURL:create:error:",
                url_for_directory as usize,
            ),
            (
                "replaceItemAtURL:withItemAtURL:backupItemName:options:resultingItemURL:error:",
                replace_item_url as usize,
            ),
            (
                "createSymbolicLinkAtURL:withDestinationURL:error:",
                create_symlink_url as usize,
            ),
            ("linkItemAtURL:toURL:error:", link_item_url as usize),
            (
                "enumeratorAtURL:includingPropertiesForKeys:options:errorHandler:",
                enumerator_at_url as usize,
            ),
            ("trashItemAtURL:resultingItemURL:error:", trash_item_url as usize),
            ("subpathsOfDirectoryAtPath:error:", subpaths_of_directory as usize),
            ("subpathsAtPath:", subpaths_at_path as usize),
            ("directoryContentsAtPath:", directory_contents as usize),
            ("contentsEqualAtPath:andPath:", contents_equal as usize),
            ("setAttributes:ofItemAtPath:error:", set_attributes as usize),
            ("changeFileAttributes:atPath:", change_file_attributes as usize),
            ("fileAttributesAtPath:traverseLink:", file_attributes_traverse as usize),
            ("fileSystemAttributesAtPath:", file_system_attributes as usize),
            ("createDirectoryAtPath:attributes:", create_directory_legacy as usize),
            ("displayNameAtPath:", display_name as usize),
            ("componentsToDisplayForPath:", components_to_display as usize),
            ("changeCurrentDirectoryPath:", change_current_directory as usize),
            ("isExecutableFileAtPath:", is_executable as usize),
            (
                "createSymbolicLinkAtPath:withDestinationPath:error:",
                create_symlink_path as usize,
            ),
            ("createSymbolicLinkAtPath:pathContent:", create_symlink_legacy as usize),
            (
                "destinationOfSymbolicLinkAtPath:error:",
                destination_of_symlink as usize,
            ),
            ("pathContentOfSymbolicLinkAtPath:", path_content_of_symlink as usize),
            ("linkItemAtPath:toPath:error:", link_item_path as usize),
            ("delegate", manager_delegate as usize),
            ("setDelegate:", manager_set_delegate as usize),
            ("isUbiquitousItemAtURL:", stubs::return_false as usize),
            ("ubiquityIdentityToken", stubs::return_nil as usize),
            (
                "setUbiquitous:itemAtURL:destinationURL:error:",
                ubiquitous_unavailable_bool as usize,
            ),
            (
                "startDownloadingUbiquitousItemAtURL:error:",
                ubiquitous_download_unavailable as usize,
            ),
            (
                "evictUbiquitousItemAtURL:error:",
                ubiquitous_download_unavailable as usize,
            ),
            (
                "URLForPublishingUbiquitousItemAtURL:expirationDate:error:",
                ubiquitous_publish_unavailable as usize,
            ),
            (
                "mountedVolumeURLsIncludingResourceValuesForKeys:options:",
                mounted_volume_urls as usize,
            ),
        ],
    );
}

/// Copies a file, symlink, or directory tree from `source` to `destination`.
pub(super) fn copy_tree(source: &Path, destination: &Path) -> std::io::Result<()> {
    let metadata = fs::symlink_metadata(source)?;
    if metadata.file_type().is_symlink() {
        let target = fs::read_link(source)?;
        symlink(target, destination)
    } else if metadata.is_dir() {
        if let Ok(canonical_source) = fs::canonicalize(source) {
            if let Some(parent) = destination.parent() {
                if let Ok(canonical_parent) = fs::canonicalize(parent) {
                    if canonical_parent.starts_with(&canonical_source) {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            "cannot copy a directory into itself",
                        ));
                    }
                }
            }
        }
        let children: Vec<_> = fs::read_dir(source)?.collect::<std::io::Result<_>>()?;
        fs::create_dir(destination)?;
        for entry in children {
            copy_tree(&entry.path(), &destination.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(source, destination).map(|_| ())
    }
}

fn url_path_id(url: Id) -> Id {
    if url == 0 || runtime::send(url, "isFileURL", &[]) & 0xFF == 0 {
        0
    } else {
        runtime::send(url, "path", &[])
    }
}

fn file_url(path: &str) -> Id {
    runtime::send(runtime::class_named("NSURL"), "fileURLWithPath:", &[string::make(path)])
}

fn is_hidden_name(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().starts_with('.')
}

fn collect_relative_subpaths(base: &Path, current: &Path, output: &mut Vec<String>) -> std::io::Result<()> {
    let mut entries: Vec<_> = fs::read_dir(current)?.filter_map(|entry| entry.ok()).collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let full = entry.path();
        if let Ok(relative) = full.strip_prefix(base) {
            output.push(relative.to_string_lossy().into_owned());
        }
        if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            let _ = collect_relative_subpaths(base, &full, output);
        }
    }
    Ok(())
}

fn paths_equal_contents(first: &Path, second: &Path) -> bool {
    let (Ok(first_meta), Ok(second_meta)) = (fs::symlink_metadata(first), fs::symlink_metadata(second)) else {
        return false;
    };
    if first_meta.file_type().is_symlink() && second_meta.file_type().is_symlink() {
        return fs::read_link(first).ok() == fs::read_link(second).ok();
    }
    if first_meta.is_file() && second_meta.is_file() {
        if first_meta.len() != second_meta.len() {
            return false;
        }
        return fs::read(first).ok() == fs::read(second).ok();
    }
    if first_meta.is_dir() && second_meta.is_dir() {
        let (Ok(first_read), Ok(second_read)) = (fs::read_dir(first), fs::read_dir(second)) else {
            return false;
        };
        let mut first_names: Vec<_> = first_read
            .filter_map(|entry| entry.ok().map(|item| item.file_name()))
            .collect();
        let mut second_names: Vec<_> = second_read
            .filter_map(|entry| entry.ok().map(|item| item.file_name()))
            .collect();
        first_names.sort();
        second_names.sort();
        if first_names != second_names {
            return false;
        }
        return first_names
            .iter()
            .all(|name| paths_equal_contents(&first.join(name), &second.join(name)));
    }
    false
}

extern "C" fn contents_of_directory_url(_this: Id, _: Sel, url: Id, _keys: Id, options: usize, error: *mut Id) -> Id {
    let path = path_of(url_path_id(url));
    if path.is_empty() {
        set_error(error, "contentsOfDirectoryAtURL: missing file URL".into());
        return 0;
    }
    let skip_hidden = options & SKIP_HIDDEN_FILES != 0;
    match fs::read_dir(&path) {
        Ok(entries) => {
            let mut children: Vec<PathBuf> = entries
                .filter_map(|entry| entry.ok())
                .filter(|entry| !skip_hidden || !is_hidden_name(&entry.file_name()))
                .map(|entry| entry.path())
                .collect();
            children.sort();
            let urls: Vec<Id> = children
                .iter()
                .map(|child| file_url(&child.to_string_lossy()))
                .collect();
            collections::array_from(&urls)
        }
        Err(io_error) => {
            set_error(error, format!("can't list {path}: {io_error}"));
            0
        }
    }
}

extern "C" fn create_directory_url(
    this: Id,
    _: Sel,
    url: Id,
    intermediate: u8,
    attributes: Id,
    error: *mut Id,
) -> bool {
    let path = url_path_id(url);
    if path == 0 {
        set_error(error, "createDirectoryAtURL: missing file URL".into());
        return false;
    }
    runtime::send(
        this,
        "createDirectoryAtPath:withIntermediateDirectories:attributes:error:",
        &[path, intermediate as usize, attributes, error as usize],
    ) & 0xFF
        != 0
}

extern "C" fn copy_item_url(_this: Id, _: Sel, source_url: Id, destination_url: Id, error: *mut Id) -> bool {
    let (source, destination) = (path_of(url_path_id(source_url)), path_of(url_path_id(destination_url)));
    if source.is_empty() || destination.is_empty() {
        set_error(error, "copyItemAtURL: missing file URL".into());
        return false;
    }
    match copy_tree(Path::new(&source), Path::new(&destination)) {
        Ok(()) => true,
        Err(io_error) => {
            set_error(error, format!("can't copy {source}: {io_error}"));
            false
        }
    }
}

extern "C" fn move_item_url(this: Id, _: Sel, source_url: Id, destination_url: Id, error: *mut Id) -> bool {
    let (source, destination) = (url_path_id(source_url), url_path_id(destination_url));
    if source == 0 || destination == 0 {
        set_error(error, "moveItemAtURL: missing file URL".into());
        return false;
    }
    runtime::send(
        this,
        "moveItemAtPath:toPath:error:",
        &[source, destination, error as usize],
    ) & 0xFF
        != 0
}

extern "C" fn remove_item_url(this: Id, _: Sel, url: Id, error: *mut Id) -> bool {
    let path = url_path_id(url);
    if path == 0 {
        set_error(error, "removeItemAtURL: missing file URL".into());
        return false;
    }
    runtime::send(this, "removeItemAtPath:error:", &[path, error as usize]) & 0xFF != 0
}

extern "C" fn urls_for_directory(_this: Id, _: Sel, directory: usize, _domains: usize) -> Id {
    let urls: Vec<Id> = foundation::search_paths_for_directory(directory)
        .iter()
        .map(|path| file_url(path))
        .collect();
    collections::array_from(&urls)
}

extern "C" fn url_for_directory(
    _this: Id,
    _: Sel,
    directory: usize,
    _domain: usize,
    _appropriate_url: Id,
    should_create: u8,
    error: *mut Id,
) -> Id {
    let Some(path) = foundation::search_paths_for_directory(directory).into_iter().next() else {
        set_error(error, format!("unknown search path directory {directory}"));
        return 0;
    };
    if should_create != 0 {
        if let Err(io_error) = fs::create_dir_all(&path) {
            set_error(error, format!("can't create folder {path}: {io_error}"));
            return 0;
        }
    }
    file_url(&path)
}

extern "C" fn replace_item_url(
    _this: Id,
    _: Sel,
    original_url: Id,
    new_url: Id,
    backup_name: Id,
    options: usize,
    resulting_url: *mut Id,
    error: *mut Id,
) -> bool {
    let (original, replacement) = (path_of(url_path_id(original_url)), path_of(url_path_id(new_url)));
    if original.is_empty() || replacement.is_empty() {
        set_error(error, "replaceItemAtURL: missing file URL".into());
        return false;
    }
    let (original_path, replacement_path) = (Path::new(&original), Path::new(&replacement));
    if fs::symlink_metadata(replacement_path).is_err() {
        set_error(error, format!("can't replace {original}: missing {replacement}"));
        return false;
    }
    let keep_named = options & (1 << 1) != 0;
    let backup_path = stage_backup_path(original_path, backup_name, keep_named);
    if let Some((ref staged, _)) = backup_path {
        let same = staged == replacement_path
            || fs::canonicalize(staged)
                .ok()
                .zip(fs::canonicalize(replacement_path).ok())
                .is_some_and(|(left, right)| left == right);
        if same {
            set_error(error, "replaceItemAtURL: backup path collides with replacement".into());
            return false;
        }
        if let Err(io_error) = fs::rename(original_path, staged) {
            set_error(error, format!("can't stage original {original}: {io_error}"));
            return false;
        }
    }
    if let Err(io_error) = fs::rename(replacement_path, original_path) {
        if let Some((staged, _)) = backup_path {
            let _ = fs::rename(staged, original_path);
        }
        set_error(error, format!("can't replace {original}: {io_error}"));
        return false;
    }
    if let Some((staged, false)) = backup_path {
        let _ = fs::remove_dir_all(&staged).or_else(|_| fs::remove_file(&staged));
    }
    if !resulting_url.is_null() {
        unsafe { *resulting_url = original_url };
    }
    true
}

fn stage_backup_path(original: &Path, backup_name: Id, keep_named: bool) -> Option<(std::path::PathBuf, bool)> {
    let metadata = fs::symlink_metadata(original).ok()?;
    let parent = original.parent()?;
    if backup_name != 0 {
        let name = string::get(backup_name);
        return (!name.is_empty()).then(|| (parent.join(name), keep_named));
    }
    if metadata.is_dir() {
        static SEQUENCE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
        let id = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        return Some((
            parent.join(format!(".gamebridge-replace-{}-{id}", std::process::id())),
            false,
        ));
    }
    None
}

extern "C" fn create_symlink_url(_this: Id, _: Sel, link_url: Id, destination_url: Id, error: *mut Id) -> bool {
    let (link, destination) = (path_of(url_path_id(link_url)), path_of(url_path_id(destination_url)));
    match symlink(&destination, &link) {
        Ok(()) => true,
        Err(io_error) => {
            set_error(error, format!("can't symlink {link}: {io_error}"));
            false
        }
    }
}

extern "C" fn link_item_url(_this: Id, _: Sel, source_url: Id, destination_url: Id, error: *mut Id) -> bool {
    let (source, destination) = (path_of(url_path_id(source_url)), path_of(url_path_id(destination_url)));
    match fs::hard_link(&source, &destination) {
        Ok(()) => true,
        Err(io_error) => {
            set_error(error, format!("can't hard link {source}: {io_error}"));
            false
        }
    }
}

extern "C" fn enumerator_at_url(_this: Id, _: Sel, url: Id, _keys: Id, options: usize, _error_handler: usize) -> Id {
    fn walk(current: &Path, skip_hidden: bool, recurse: bool, output: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(current) else {
            return;
        };
        let mut sorted: Vec<_> = entries.filter_map(|entry| entry.ok()).collect();
        sorted.sort_by_key(|entry| entry.file_name());
        for entry in sorted {
            if skip_hidden && is_hidden_name(&entry.file_name()) {
                continue;
            }
            let full = entry.path();
            let is_directory = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);
            output.push(full.clone());
            if recurse && is_directory {
                walk(&full, skip_hidden, recurse, output);
            }
        }
    }
    let root = path_of(url_path_id(url));
    if root.is_empty() {
        return collections::enumerator(Vec::new());
    }
    let mut found = Vec::new();
    walk(
        Path::new(&root),
        options & SKIP_HIDDEN_FILES != 0,
        options & SKIP_SUBDIRECTORY_DESCENDANTS == 0,
        &mut found,
    );
    collections::enumerator(found.iter().map(|path| file_url(&path.to_string_lossy())).collect())
}

extern "C" fn trash_item_url(this: Id, _: Sel, url: Id, resulting_url: *mut Id, error: *mut Id) -> bool {
    let removed = remove_item_url(this, 0, url, error);
    if removed && !resulting_url.is_null() {
        unsafe { *resulting_url = 0 };
    }
    removed
}

extern "C" fn subpaths_of_directory(_this: Id, _: Sel, path: Id, error: *mut Id) -> Id {
    let root = path_of(path);
    let mut names = Vec::new();
    match collect_relative_subpaths(Path::new(&root), Path::new(&root), &mut names) {
        Ok(()) => {
            let items: Vec<Id> = names.iter().map(|name| string::make(name)).collect();
            collections::array_from(&items)
        }
        Err(io_error) => {
            set_error(error, format!("can't list {root}: {io_error}"));
            0
        }
    }
}

extern "C" fn subpaths_at_path(this: Id, selector: Sel, path: Id) -> Id {
    subpaths_of_directory(this, selector, path, std::ptr::null_mut())
}

extern "C" fn directory_contents(this: Id, _: Sel, path: Id) -> Id {
    runtime::send(this, "contentsOfDirectoryAtPath:error:", &[path, 0])
}

extern "C" fn contents_equal(_this: Id, _: Sel, first: Id, second: Id) -> bool {
    if first == 0 || second == 0 {
        return false;
    }
    paths_equal_contents(Path::new(&path_of(first)), Path::new(&path_of(second)))
}

extern "C" fn set_attributes(_this: Id, _: Sel, attributes: Id, path: Id, error: *mut Id) -> bool {
    let target = path_of(path);
    if !Path::new(&target).exists() {
        set_error(error, format!("can't update attributes of missing path {target}"));
        return false;
    }
    if attributes == 0 {
        return true;
    }
    let permissions = collections::dictionary_get(attributes, string::make("NSFilePosixPermissions"));
    if permissions != 0 {
        let mode = collections::number_as_i64(permissions) as u32 & 0o7777;
        if let Err(io_error) = fs::set_permissions(&target, fs::Permissions::from_mode(mode)) {
            set_error(error, format!("can't chmod {target}: {io_error}"));
            return false;
        }
    }
    let modified = collections::dictionary_get(attributes, string::make("NSFileModificationDate"));
    if modified != 0 {
        let unix_seconds = extras::date_value(modified) + APPLE_EPOCH_OFFSET_SECONDS;
        let whole = unix_seconds.floor() as libc::time_t;
        let micros = ((unix_seconds - whole as f64) * 1_000_000.0).round() as libc::suseconds_t;
        let times = [
            libc::timeval {
                tv_sec: whole,
                tv_usec: micros,
            },
            libc::timeval {
                tv_sec: whole,
                tv_usec: micros,
            },
        ];
        if let Ok(cstring) = CString::new(target.as_str()) {
            let _ = unsafe { libc::utimes(cstring.as_ptr(), times.as_ptr()) };
        }
    }
    true
}

extern "C" fn change_file_attributes(this: Id, selector: Sel, attributes: Id, path: Id) -> bool {
    set_attributes(this, selector, attributes, path, std::ptr::null_mut())
}

extern "C" fn file_attributes_traverse(_this: Id, _: Sel, path: Id, traverse: u8) -> Id {
    let target = path_of(path);
    let metadata = if traverse != 0 {
        fs::metadata(&target)
    } else {
        fs::symlink_metadata(&target)
    };
    metadata.map(|info| attributes_from_metadata(&info)).unwrap_or(0)
}

extern "C" fn file_system_attributes(this: Id, _: Sel, path: Id) -> Id {
    runtime::send(this, "attributesOfFileSystemForPath:error:", &[path, 0])
}

extern "C" fn create_directory_legacy(this: Id, _: Sel, path: Id, attributes: Id) -> bool {
    runtime::send(
        this,
        "createDirectoryAtPath:withIntermediateDirectories:attributes:error:",
        &[path, 0, attributes, 0],
    ) & 0xFF
        != 0
}

extern "C" fn display_name(_this: Id, _: Sel, path: Id) -> Id {
    if path == 0 {
        string::make("")
    } else {
        runtime::send(path, "lastPathComponent", &[])
    }
}

extern "C" fn components_to_display(_this: Id, _: Sel, path: Id) -> Id {
    if path == 0 {
        0
    } else {
        runtime::send(path, "pathComponents", &[])
    }
}

extern "C" fn change_current_directory(_this: Id, _: Sel, path: Id) -> bool {
    path != 0 && std::env::set_current_dir(path_of(path)).is_ok()
}

extern "C" fn is_executable(_this: Id, _: Sel, path: Id) -> bool {
    let target = CString::new(path_of(path)).unwrap_or_default();
    unsafe { libc::access(target.as_ptr(), libc::X_OK) == 0 }
}

extern "C" fn create_symlink_path(_this: Id, _: Sel, path: Id, destination: Id, error: *mut Id) -> bool {
    let (link, target) = (path_of(path), path_of(destination));
    match symlink(&target, &link) {
        Ok(()) => true,
        Err(io_error) => {
            set_error(error, format!("can't symlink {link}: {io_error}"));
            false
        }
    }
}

extern "C" fn create_symlink_legacy(this: Id, selector: Sel, path: Id, content: Id) -> bool {
    create_symlink_path(this, selector, path, content, std::ptr::null_mut())
}

extern "C" fn destination_of_symlink(_this: Id, _: Sel, path: Id, error: *mut Id) -> Id {
    let link = path_of(path);
    match fs::read_link(&link) {
        Ok(target) => string::make(&target.to_string_lossy()),
        Err(io_error) => {
            set_error(error, format!("can't read symlink {link}: {io_error}"));
            0
        }
    }
}

extern "C" fn path_content_of_symlink(this: Id, selector: Sel, path: Id) -> Id {
    destination_of_symlink(this, selector, path, std::ptr::null_mut())
}

extern "C" fn link_item_path(_this: Id, _: Sel, source: Id, destination: Id, error: *mut Id) -> bool {
    let (from, to) = (path_of(source), path_of(destination));
    match fs::hard_link(&from, &to) {
        Ok(()) => true,
        Err(io_error) => {
            set_error(error, format!("can't hard link {from}: {io_error}"));
            false
        }
    }
}

extern "C" fn manager_delegate(this: Id, _: Sel) -> Id {
    property_get(this, "delegate").unwrap_or(0) as Id
}

extern "C" fn manager_set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "delegate", delegate as u64);
}

extern "C" fn ubiquitous_unavailable_bool(
    _this: Id,
    _: Sel,
    _flag: u8,
    _url: Id,
    _destination: Id,
    error: *mut Id,
) -> bool {
    set_error(error, "iCloud ubiquity storage is unavailable offline".into());
    false
}

extern "C" fn ubiquitous_download_unavailable(_this: Id, _: Sel, _url: Id, error: *mut Id) -> bool {
    set_error(error, "iCloud ubiquity storage is unavailable offline".into());
    false
}

extern "C" fn ubiquitous_publish_unavailable(_this: Id, _: Sel, _url: Id, _expiration: *mut Id, error: *mut Id) -> Id {
    set_error(error, "iCloud ubiquity storage is unavailable offline".into());
    0
}

extern "C" fn mounted_volume_urls(_this: Id, _: Sel, _keys: Id, _options: usize) -> Id {
    collections::array_from(&[])
}
