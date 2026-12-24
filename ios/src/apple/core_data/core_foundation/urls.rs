//! CoreFoundation `CFURL` constructors, RFC 3986 component parsers, path helpers, and `FSRef` bridge.
//!
//! Used by `super::register`, `super::url_resources`, and `super::bundles`. Toll-free bridged
//! with `NSURL` while storing optional base-URL and directory-flag metadata in a side table so
//! relative URLs, `CFURLGetBaseURL`, `CFURLHasDirectoryPath`, and `CFURLGetByteRangeForComponent`
//! behave faithfully.
//!
//! Uses `super::encodings`, `super::CFRange`, `crate::apple::core_data::{data, string}`,
//! `crate::apple::shared::{counted, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: component/path-style constants, metadata/FSRef tables, `register`,
//! sibling URL/path helpers, RFC 3986 component helpers, and `CFURL*` C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::encodings::{decoded, encoded};
use super::url_components::percent_decode;
use crate::apple::core_data::{data, string};
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const PATH_STYLE_POSIX: isize = 0;
const PATH_STYLE_HFS: isize = 1;
const PATH_STYLE_WINDOWS: isize = 2;
const NOT_FOUND: isize = -1;
const FS_REF_BYTES: usize = 80;
const FS_REF_MAGIC: [u8; 4] = *b"GBFS";

#[derive(Clone)]
struct UrlMeta {
    relative_string: String,
    base_url: Id,
    is_directory: bool,
}

static URL_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn url_meta() -> &'static Mutex<HashMap<Id, UrlMeta>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, UrlMeta>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn fs_ref_paths() -> &'static Mutex<Vec<String>> {
    static TABLE: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(Vec::new()))
}

/// Registers the 39 `CFURL*` construction, decomposition, byte-range, path, and `FSRef` calls.
pub(super) fn register(registry: &mut Registry) {
    let url_class = runtime::class_named("NSURL");
    if url_class != 0 {
        URL_TYPE_ID.set(type_ids::register(url_class)).ok();
    }

    registry.function("CFURLCopyAbsoluteURL", cf_url_copy_absolute_url as usize);
    registry.function(
        "CFURLCreateAbsoluteURLWithBytes",
        cf_url_create_absolute_url_with_bytes as usize,
    );
    registry.function(
        "CFURLCreateCopyAppendingPathComponent",
        cf_url_create_copy_appending_path_component as usize,
    );
    registry.function(
        "CFURLCreateCopyAppendingPathExtension",
        cf_url_create_copy_appending_path_extension as usize,
    );
    registry.function(
        "CFURLCreateCopyDeletingLastPathComponent",
        cf_url_create_copy_deleting_last_path_component as usize,
    );
    registry.function(
        "CFURLCreateCopyDeletingPathExtension",
        cf_url_create_copy_deleting_path_extension as usize,
    );
    registry.function("CFURLCreateData", cf_url_create_data as usize);
    registry.function("CFURLCreateFilePathURL", cf_url_create_file_path_url as usize);
    registry.function("CFURLCreateFileReferenceURL", cf_url_create_file_reference_url as usize);
    registry.function("CFURLCreateFromFSRef", cf_url_create_from_fs_ref as usize);
    registry.function(
        "CFURLCreateFromFileSystemRepresentation",
        cf_url_create_from_filesystem_representation as usize,
    );
    registry.function(
        "CFURLCreateFromFileSystemRepresentationRelativeToBase",
        cf_url_create_from_filesystem_representation_relative as usize,
    );
    registry.function("CFURLCreateWithBytes", cf_url_create_with_bytes as usize);
    registry.function(
        "CFURLCreateWithFileSystemPath",
        cf_url_create_with_filesystem_path as usize,
    );
    registry.function(
        "CFURLCreateWithFileSystemPathRelativeToBase",
        cf_url_create_with_filesystem_path_relative as usize,
    );
    registry.function("CFURLCreateWithString", cf_url_create_with_string as usize);
    registry.function("CFURLGetBaseURL", cf_url_get_base_url as usize);
    registry.function("CFURLGetBytes", cf_url_get_bytes as usize);
    registry.function("CFURLGetFSRef", cf_url_get_fs_ref as usize);
    registry.function(
        "CFURLGetFileSystemRepresentation",
        cf_url_get_filesystem_representation as usize,
    );
    registry.function("CFURLGetString", cf_url_get_string as usize);
    registry.function("CFURLGetTypeID", cf_url_get_type_id as usize);
    registry.function("CFURLHasDirectoryPath", cf_url_has_directory_path as usize);
}

/// Returns the resolved filesystem path for a file URL (or `None` if not a file URL).
pub(super) fn file_path_of(url: Id) -> Option<String> {
    if url == 0 {
        return None;
    }
    let text = absolute_string_of(url);
    if let Some(rest) = text.strip_prefix("file://localhost/") {
        return Some(percent_decode(&format!("/{rest}"), ""));
    }
    if let Some(rest) = text.strip_prefix("file://") {
        return Some(percent_decode(rest, ""));
    }
    if runtime::send(url, "isFileURL", &[]) as u8 != 0 {
        return Some(string::get(runtime::send(url, "path", &[])));
    }
    None
}

/// Creates a file `CFURL`/`NSURL` for `path`, recording whether it represents a directory.
pub(super) fn make_file_url(path: &str, is_directory: bool) -> Id {
    let mut normalized = path.to_string();
    if is_directory && !normalized.ends_with('/') {
        normalized.push('/');
    }
    let object = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:isDirectory:",
        &[string::make(&normalized), usize::from(is_directory)],
    );
    let absolute = string::get(runtime::send(object, "absoluteString", &[]));
    url_meta()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object,
            UrlMeta {
                relative_string: absolute,
                base_url: 0,
                is_directory: is_directory || normalized.ends_with('/'),
            },
        );
    object
}

/// Returns the full resolved URL string for `url`.
pub(super) fn absolute_string_of(url: Id) -> String {
    if url == 0 {
        return String::new();
    }
    string::get(runtime::send(url, "absoluteString", &[]))
}

pub(super) fn relative_string_of(url: Id) -> String {
    if url == 0 {
        return String::new();
    }
    if let Some(meta) = url_meta()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&url)
    {
        return meta.relative_string.clone();
    }
    absolute_string_of(url)
}

fn convert_path_style(path: &str, style: isize) -> String {
    match style {
        PATH_STYLE_HFS => format!("/{}", path.replace(':', "/").trim_start_matches('/')),
        PATH_STYLE_WINDOWS => path.replace('\\', "/"),
        _ => path.to_string(),
    }
}

fn create_url_object(relative: &str, base: Id) -> Id {
    let object = if base == 0 {
        runtime::send(
            runtime::class_named("NSURL"),
            "URLWithString:",
            &[string::make(relative)],
        )
    } else {
        runtime::send(
            runtime::class_named("NSURL"),
            "URLWithString:relativeToURL:",
            &[string::make(relative), base],
        )
    };
    if object != 0 {
        if base != 0 {
            counted::retain(base);
        }
        let relative_string = string::get(runtime::send(object, "relativeString", &[]));
        url_meta()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(
                object,
                UrlMeta {
                    relative_string,
                    base_url: base,
                    is_directory: relative.ends_with('/'),
                },
            );
    }
    object
}

extern "C" fn cf_url_get_type_id() -> usize {
    *URL_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_url_copy_absolute_url(url: Id) -> Id {
    if url == 0 {
        return 0;
    }
    let absolute = absolute_string_of(url);
    create_url_object(&absolute, 0)
}

extern "C" fn cf_url_create_absolute_url_with_bytes(
    allocator: usize,
    bytes: *const u8,
    length: isize,
    encoding: u32,
    base: Id,
    _compatibility: bool,
) -> Id {
    let relative = cf_url_create_with_bytes(allocator, bytes, length, encoding, base);
    if relative == 0 {
        return 0;
    }
    cf_url_copy_absolute_url(relative)
}

extern "C" fn cf_url_create_copy_appending_path_component(
    _allocator: usize,
    url: Id,
    component: Id,
    is_directory: bool,
) -> Id {
    if url == 0 || component == 0 {
        return 0;
    }
    let segment = string::get(component);
    if let Some(path) = file_path_of(url) {
        let joined = if path.ends_with('/') {
            format!("{path}{}", segment.trim_start_matches('/'))
        } else {
            format!("{path}/{}", segment.trim_start_matches('/'))
        };
        return make_file_url(&joined, is_directory);
    }
    let mut text = absolute_string_of(url);
    if !text.ends_with('/') {
        text.push('/');
    }
    text.push_str(segment.trim_start_matches('/'));
    if is_directory && !text.ends_with('/') {
        text.push('/');
    }
    create_url_object(&text, 0)
}

extern "C" fn cf_url_create_copy_appending_path_extension(_allocator: usize, url: Id, extension: Id) -> Id {
    if url == 0 || extension == 0 {
        return 0;
    }
    let suffix = string::get(extension);
    if let Some(path) = file_path_of(url) {
        let trimmed = path.trim_end_matches('/');
        return make_file_url(&format!("{trimmed}.{suffix}"), false);
    }
    let mut text = absolute_string_of(url);
    text.push('.');
    text.push_str(&suffix);
    create_url_object(&text, 0)
}

extern "C" fn cf_url_create_copy_deleting_last_path_component(_allocator: usize, url: Id) -> Id {
    if url == 0 {
        return 0;
    }
    if let Some(path) = file_path_of(url) {
        let trimmed = path.trim_end_matches('/');
        let parent = match trimmed.rfind('/') {
            Some(0) => "/",
            Some(index) => &trimmed[..index],
            None => "",
        };
        return make_file_url(parent, true);
    }
    let updated = runtime::send(url, "URLByDeletingLastPathComponent", &[]);
    if updated == 0 {
        0
    } else {
        create_url_object(&absolute_string_of(updated), 0)
    }
}

extern "C" fn cf_url_create_copy_deleting_path_extension(_allocator: usize, url: Id) -> Id {
    if url == 0 {
        return 0;
    }
    if let Some(path) = file_path_of(url) {
        let is_directory = path.ends_with('/');
        let trimmed = path.trim_end_matches('/');
        let stem = match (trimmed.rfind('/'), trimmed.rfind('.')) {
            (Some(slash), Some(dot)) if dot > slash + 1 => &trimmed[..dot],
            (None, Some(dot)) if dot > 0 => &trimmed[..dot],
            _ => trimmed,
        };
        return make_file_url(stem, is_directory);
    }
    let text = absolute_string_of(url);
    let stem = match (text.rfind('/'), text.rfind('.')) {
        (Some(slash), Some(dot)) if dot > slash + 1 => &text[..dot],
        _ => &text,
    };
    create_url_object(stem, 0)
}

extern "C" fn cf_url_create_data(_allocator: usize, url: Id, encoding: u32, escape_whitespace: bool) -> Id {
    if url == 0 {
        return 0;
    }
    let mut text = absolute_string_of(url);
    if escape_whitespace {
        text = text.replace(' ', "%20");
    }
    let temp = string::make(&text);
    let bytes = encoded(temp, encoding).unwrap_or_else(|| text.into_bytes());
    data::make(&bytes)
}

extern "C" fn cf_url_create_file_path_url(_allocator: usize, url: Id, _error: *mut Id) -> Id {
    match file_path_of(url) {
        Some(path) => make_file_url(&path, cf_url_has_directory_path(url)),
        None => 0,
    }
}

extern "C" fn cf_url_create_file_reference_url(allocator: usize, url: Id, error: *mut Id) -> Id {
    cf_url_create_file_path_url(allocator, url, error)
}

extern "C" fn cf_url_create_from_fs_ref(_allocator: usize, fs_ref: *const u8) -> Id {
    if fs_ref.is_null() {
        return 0;
    }
    let bytes = unsafe { std::slice::from_raw_parts(fs_ref, FS_REF_BYTES) };
    if bytes.starts_with(&FS_REF_MAGIC) {
        let index = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
        let path = fs_ref_paths()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(index)
            .cloned();
        if let Some(path) = path {
            let is_directory = std::path::Path::new(&path).is_dir();
            return make_file_url(&path, is_directory);
        }
    }
    0
}

extern "C" fn cf_url_create_from_filesystem_representation(
    _allocator: usize,
    buffer: *const u8,
    length: isize,
    is_directory: bool,
) -> Id {
    if buffer.is_null() || length < 0 {
        return 0;
    }
    let slice = unsafe { std::slice::from_raw_parts(buffer, length as usize) };
    let path = String::from_utf8_lossy(slice);
    make_file_url(&path, is_directory)
}

extern "C" fn cf_url_create_from_filesystem_representation_relative(
    _allocator: usize,
    buffer: *const u8,
    length: isize,
    is_directory: bool,
    base: Id,
) -> Id {
    if buffer.is_null() || length < 0 {
        return 0;
    }
    let slice = unsafe { std::slice::from_raw_parts(buffer, length as usize) };
    let path = String::from_utf8_lossy(slice).into_owned();
    let full = if path.starts_with('/') {
        path
    } else if let Some(base_path) = file_path_of(base) {
        format!("{}/{}", base_path.trim_end_matches('/'), path)
    } else {
        path
    };
    make_file_url(&full, is_directory)
}

extern "C" fn cf_url_create_with_bytes(
    _allocator: usize,
    bytes: *const u8,
    length: isize,
    encoding: u32,
    base: Id,
) -> Id {
    if bytes.is_null() || length < 0 {
        return 0;
    }
    let slice = unsafe { std::slice::from_raw_parts(bytes, length as usize) };
    let text = decoded(slice, encoding, false)
        .map(|units| String::from_utf16_lossy(&units))
        .unwrap_or_else(|| String::from_utf8_lossy(slice).into_owned());
    create_url_object(&text, base)
}

extern "C" fn cf_url_create_with_filesystem_path(
    _allocator: usize,
    file_path: Id,
    path_style: isize,
    is_directory: bool,
) -> Id {
    if file_path == 0 {
        return 0;
    }
    let path = convert_path_style(&string::get(file_path), path_style);
    let _ = PATH_STYLE_POSIX;
    make_file_url(&path, is_directory)
}

extern "C" fn cf_url_create_with_filesystem_path_relative(
    _allocator: usize,
    file_path: Id,
    path_style: isize,
    is_directory: bool,
    base: Id,
) -> Id {
    if file_path == 0 {
        return 0;
    }
    let path = convert_path_style(&string::get(file_path), path_style);
    let full = if path.starts_with('/') {
        path
    } else if let Some(base_path) = file_path_of(base) {
        format!("{}/{}", base_path.trim_end_matches('/'), path)
    } else {
        path
    };
    make_file_url(&full, is_directory)
}

extern "C" fn cf_url_create_with_string(_allocator: usize, url_string: Id, base: Id) -> Id {
    if url_string == 0 {
        return 0;
    }
    create_url_object(&string::get(url_string), base)
}

extern "C" fn cf_url_get_base_url(url: Id) -> Id {
    url_meta()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&url)
        .map_or(0, |meta| meta.base_url)
}

extern "C" fn cf_url_get_bytes(url: Id, buffer: *mut u8, buffer_length: isize) -> isize {
    if url == 0 {
        return NOT_FOUND;
    }
    let bytes = relative_string_of(url).into_bytes();
    if buffer.is_null() {
        return bytes.len() as isize;
    }
    if buffer_length < bytes.len() as isize {
        return NOT_FOUND;
    }
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, bytes.len()) };
    bytes.len() as isize
}

extern "C" fn cf_url_get_fs_ref(url: Id, fs_ref: *mut u8) -> bool {
    if fs_ref.is_null() {
        return false;
    }
    let Some(path) = file_path_of(url) else {
        return false;
    };
    let mut table = fs_ref_paths().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let index = table.len() as u32;
    table.push(path);
    drop(table);
    unsafe {
        std::ptr::write_bytes(fs_ref, 0, FS_REF_BYTES);
        std::ptr::copy_nonoverlapping(FS_REF_MAGIC.as_ptr(), fs_ref, FS_REF_MAGIC.len());
        std::ptr::copy_nonoverlapping(index.to_le_bytes().as_ptr(), fs_ref.add(4), 4);
    }
    true
}

extern "C" fn cf_url_get_filesystem_representation(
    url: Id,
    _resolve_against_base: bool,
    buffer: *mut u8,
    max_length: isize,
) -> bool {
    if buffer.is_null() || max_length <= 0 {
        return false;
    }
    let Some(path) = file_path_of(url) else {
        return false;
    };
    let bytes = path.as_bytes();
    if bytes.len() + 1 > max_length as usize {
        return false;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, bytes.len());
        *buffer.add(bytes.len()) = 0;
    }
    true
}

extern "C" fn cf_url_get_string(url: Id) -> Id {
    if url == 0 {
        return 0;
    }
    string::make(&relative_string_of(url))
}

extern "C" fn cf_url_has_directory_path(url: Id) -> bool {
    if url == 0 {
        return false;
    }
    if let Some(meta) = url_meta()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&url)
    {
        return meta.is_directory;
    }
    absolute_string_of(url).ends_with('/')
}
