//! Path lists (`AAPathList*`), writing what they name into an archive, and headers made from a file.
//!
//! Used by `super::register` and `super::archive_streams`' callers. Uses
//! `super::{archive_streams, directory_archive, headers, keyed_blobs, metadata}` and host filesystem APIs.
//!
//! Main parts, in order: `register`, the list and its nodes, searching a directory,
//! `AAArchiveStreamWritePathList`, and the header of one file.

use super::archive_streams::{
    archive_stream_write_blob, archive_stream_write_header, ArchiveStream, FilterHook, MessageProc,
};
use super::directory_archive::{
    KEY_CRC32, KEY_CREATION_TIME, KEY_DATA, KEY_EXTENDED_ATTRIBUTES, KEY_FLAGS, KEY_GROUP_ID, KEY_LINK, KEY_MODE,
    KEY_MODIFIED_TIME, KEY_PATH, KEY_SHA1, KEY_SHA256, KEY_SHA384, KEY_SHA512, KEY_SIZE, KEY_TYPE, KEY_USER_ID,
};
use super::headers::{into_header_pointer, ArchiveHeaderData, HeaderValue};
use super::keyed_blobs::{joined_path, ExtendedAttributeBlobData};
use super::metadata::FieldKeySetData;
use super::{
    compute_hash, host_path_from_pointer, pack_field_key, safe_join_relative, text_from_pointer, ENTRY_BLOCK_SPECIAL,
    ENTRY_CHARACTER_SPECIAL, ENTRY_DIRECTORY, ENTRY_FIFO, ENTRY_LINK, ENTRY_REGULAR_FILE, ENTRY_SOCKET, HASH_CRC32,
    HASH_SHA1, HASH_SHA256, HASH_SHA384, HASH_SHA512, MESSAGE_ENCODE_SCANNING, MESSAGE_SEARCH_EXCLUDE,
    MESSAGE_SEARCH_FAIL, MESSAGE_SEARCH_PRUNE_DIRECTORY, MESSAGE_STATUS_CANCEL, MESSAGE_STATUS_SKIP, STATUS_ERROR,
    STATUS_OK,
};
use crate::apple_system::user_accounts::{apple_group_id, apple_user_id};
use crate::loader::symbols::Registry;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;
use std::time::UNIX_EPOCH;

const KEY_DEVICE: u32 = pack_field_key(b"DEV");
const KEY_INODE: u32 = pack_field_key(b"INO");
const KEY_DISK_USAGE: u32 = pack_field_key(b"DUZ");
/// The hashes a header may hold of a file's data.
const HASH_KEYS: [(u32, u32); 5] = [
    (KEY_CRC32, HASH_CRC32),
    (KEY_SHA1, HASH_SHA1),
    (KEY_SHA256, HASH_SHA256),
    (KEY_SHA384, HASH_SHA384),
    (KEY_SHA512, HASH_SHA512),
];
/// The number that stands for no node.
const NO_NODE: u64 = u64::MAX;

/// Registers the `AAPathList*` calls, `AAArchiveStreamWritePathList` and `AAHeaderCreateWithPath`.
pub(super) fn register(registry: &mut Registry) {
    registry.function(
        "AAPathListCreateWithDirectoryContents",
        path_list_create_with_directory_contents as usize,
    );
    registry.function("AAPathListCreateWithPath", path_list_create_with_path as usize);
    registry.function("AAPathListDestroy", path_list_destroy as usize);
    registry.function("AAPathListNodeFirst", path_list_node_first as usize);
    registry.function("AAPathListNodeNext", path_list_node_next as usize);
    registry.function("AAPathListNodeGetPath", path_list_node_get_path as usize);
    registry.function("AAArchiveStreamWritePathList", archive_stream_write_path_list as usize);
    registry.function("AAHeaderCreateWithPath", header_create_with_path as usize);
}

/// The names a list holds, in the order they are walked, and the numbers of their nodes.
///
/// Apple numbers the nodes of the tree of names level by level, from 0 for the directory itself.
struct PathListData {
    paths: Vec<String>,
    numbers: Vec<u64>,
    /// Where in `paths` the node of each number is, for the nodes that are listed.
    places: Vec<Option<usize>>,
}

impl PathListData {
    fn new(paths: Vec<String>) -> Self {
        fn parts(path: &str) -> Vec<&str> {
            path.split('/').filter(|part| !part.is_empty()).collect()
        }
        let mut tree = BTreeMap::new();
        for path in &paths {
            let parts = parts(path);
            for depth in 0..=parts.len() {
                tree.insert((depth, parts[..depth].to_vec()), 0u64);
            }
        }
        for (number, node) in tree.values_mut().zip(0u64..) {
            *number = node;
        }
        let mut places = vec![None; tree.len()];
        let mut numbers = Vec::with_capacity(paths.len());
        for (place, path) in paths.iter().enumerate() {
            let parts = parts(path);
            let number = tree.get(&(parts.len(), parts)).copied().unwrap_or(NO_NODE);
            if let Some(slot) = usize::try_from(number).ok().and_then(|number| places.get_mut(number)) {
                *slot = Some(place);
            }
            numbers.push(number);
        }
        Self { paths, numbers, places }
    }

    /// Where in the list the node of that number is.
    fn place_of(&self, node: u64) -> Option<usize> {
        self.places.get(usize::try_from(node).ok()?).copied().flatten()
    }
}

/// A path without empty parts or parts that name the directory they are in.
fn plain_path(path: &str) -> String {
    let parts = path.split('/').filter(|part| !part.is_empty() && *part != ".");
    parts.collect::<Vec<_>>().join("/")
}

unsafe extern "C" fn path_list_create_with_directory_contents(
    directory: *const libc::c_char,
    subpath: *const libc::c_char,
    context: *mut libc::c_void,
    callback: Option<MessageProc>,
    _flags: u64,
    _threads: i32,
) -> *mut PathListData {
    let Some(base) = host_path_from_pointer(directory) else {
        return std::ptr::null_mut();
    };
    let start_relative = plain_path(&text_from_pointer(subpath).unwrap_or_default());
    let filter = FilterHook { context, callback };
    let mut paths = Vec::new();
    if !collect_directory_paths(&base, &start_relative, filter, &mut paths) {
        return std::ptr::null_mut();
    }
    Box::into_raw(Box::new(PathListData::new(paths)))
}

/// Lists `relative` and what is under it; the empty path is the directory itself.
unsafe fn collect_directory_paths(base: &Path, relative: &str, filter: FilterHook, output: &mut Vec<String>) -> bool {
    let Some(full_path) = safe_join_relative(base, relative) else {
        return false;
    };
    let metadata = match fs::symlink_metadata(&full_path) {
        Ok(value) => value,
        Err(_) => {
            let decision = filter.send(MESSAGE_SEARCH_FAIL, relative, std::ptr::null_mut());
            return decision != MESSAGE_STATUS_CANCEL;
        }
    };
    let decision = filter.send(MESSAGE_SEARCH_EXCLUDE, relative, std::ptr::null_mut());
    if decision == MESSAGE_STATUS_CANCEL {
        return false;
    }
    if decision != MESSAGE_STATUS_SKIP {
        output.push(relative.to_string());
    } else if !relative.is_empty() {
        return true;
    }
    if metadata.file_type().is_dir() {
        let prune = filter.send(MESSAGE_SEARCH_PRUNE_DIRECTORY, relative, std::ptr::null_mut());
        if prune == MESSAGE_STATUS_CANCEL {
            return false;
        }
        if prune == MESSAGE_STATUS_SKIP {
            return true;
        }
        let entries = match fs::read_dir(&full_path) {
            Ok(iter) => iter,
            Err(_) => {
                let decision = filter.send(MESSAGE_SEARCH_FAIL, relative, std::ptr::null_mut());
                return decision != MESSAGE_STATUS_CANCEL;
            }
        };
        let mut children: Vec<String> = entries
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect();
        children.sort();
        for name in children {
            let child = if relative.is_empty() {
                name
            } else {
                format!("{relative}/{name}")
            };
            if !collect_directory_paths(base, &child, filter, output) {
                return false;
            }
        }
    }
    true
}

unsafe extern "C" fn path_list_create_with_path(
    directory: *const libc::c_char,
    path: *const libc::c_char,
) -> *mut PathListData {
    let (Some(found), Some(name)) = (joined_path(directory, path), text_from_pointer(path)) else {
        return std::ptr::null_mut();
    };
    if found.symlink_metadata().is_err() {
        return std::ptr::null_mut();
    }
    Box::into_raw(Box::new(PathListData::new(vec![plain_path(&name)])))
}

/// The number of the node at a place in the list.
unsafe fn node_at(list: *const PathListData, place: usize) -> u64 {
    let number = list.as_ref().and_then(|list| list.numbers.get(place).copied());
    number.unwrap_or(NO_NODE)
}

unsafe extern "C" fn path_list_node_first(list: *const PathListData) -> u64 {
    node_at(list, 0)
}

unsafe extern "C" fn path_list_node_next(list: *const PathListData, node: u64) -> u64 {
    let place = list.as_ref().and_then(|list| list.place_of(node));
    place.map_or(NO_NODE, |place| node_at(list, place + 1))
}

/// A capacity of 0 asks for the room the path takes. Where it takes more than there is, the call
/// fails and gives the length of the last whole names that would fit.
unsafe extern "C" fn path_list_node_get_path(
    list: *const PathListData,
    node: u64,
    capacity: usize,
    buffer: *mut libc::c_char,
    length: *mut usize,
) -> i32 {
    let found = list
        .as_ref()
        .and_then(|list| list.place_of(node).and_then(|place| list.paths.get(place)));
    let Some(path) = found else {
        return STATUS_ERROR;
    };
    let (status, told) = if capacity == 0 {
        (STATUS_OK, path.len() + 1)
    } else if buffer.is_null() {
        return STATUS_ERROR;
    } else if capacity > path.len() {
        std::ptr::copy_nonoverlapping(path.as_ptr(), buffer.cast::<u8>(), path.len());
        *buffer.add(path.len()) = 0;
        (STATUS_OK, path.len())
    } else {
        let tails = path.match_indices('/').map(|(slash, _)| path.len() - slash - 1);
        (
            STATUS_ERROR,
            tails.into_iter().find(|&tail| tail < capacity).unwrap_or(0),
        )
    };
    if !length.is_null() {
        *length = told;
    }
    status
}

unsafe extern "C" fn path_list_destroy(list: *mut PathListData) {
    if !list.is_null() {
        drop(Box::from_raw(list));
    }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn archive_stream_write_path_list(
    stream: *mut ArchiveStream,
    list: *const PathListData,
    key_set: *const FieldKeySetData,
    directory: *const libc::c_char,
    context: *mut libc::c_void,
    callback: Option<MessageProc>,
    _flags: u64,
    _threads: i32,
) -> i32 {
    if stream.is_null() || list.is_null() || key_set.is_null() {
        return STATUS_ERROR;
    }
    let Some(base) = host_path_from_pointer(directory) else {
        return STATUS_ERROR;
    };
    let filter = FilterHook { context, callback };
    let keys = &*key_set;
    for relative in &(*list).paths {
        let Some(full_path) = safe_join_relative(&base, relative) else {
            return STATUS_ERROR;
        };
        let Ok(metadata) = fs::symlink_metadata(&full_path) else {
            continue;
        };
        let Some(entry) = build_entry_from_disk(&full_path, relative, &metadata, keys) else {
            return STATUS_ERROR;
        };
        let (mut header, file_bytes, xat_bytes) = (entry.header, entry.data, entry.attributes);
        let scan = filter.send(
            MESSAGE_ENCODE_SCANNING,
            relative,
            (&mut header as *mut ArchiveHeaderData).cast(),
        );
        if scan == MESSAGE_STATUS_CANCEL {
            return STATUS_ERROR;
        }
        if scan == MESSAGE_STATUS_SKIP {
            continue;
        }
        if archive_stream_write_header(stream, &mut header) < 0 {
            return STATUS_ERROR;
        }
        for (blob_key, _) in header.blob_fields() {
            if blob_key == KEY_DATA && !file_bytes.is_empty() {
                if archive_stream_write_blob(stream, KEY_DATA, file_bytes.as_ptr(), file_bytes.len()) < 0 {
                    return STATUS_ERROR;
                }
            } else if blob_key == KEY_EXTENDED_ATTRIBUTES
                && !xat_bytes.is_empty()
                && archive_stream_write_blob(stream, KEY_EXTENDED_ATTRIBUTES, xat_bytes.as_ptr(), xat_bytes.len()) < 0
            {
                return STATUS_ERROR;
            }
        }
    }
    STATUS_OK
}

/// One file as an archive holds it: its header, its data and its encoded extended attributes.
struct DiskEntry {
    header: ArchiveHeaderData,
    data: Vec<u8>,
    attributes: Vec<u8>,
}

fn time_value(seconds: i64, nanoseconds: i64) -> HeaderValue {
    HeaderValue::Timespec { seconds, nanoseconds }
}

/// When the file was made; where the host doesn't tell, when its state last changed.
fn creation_time(metadata: &fs::Metadata) -> HeaderValue {
    match metadata
        .created()
        .ok()
        .and_then(|made| made.duration_since(UNIX_EPOCH).ok())
    {
        Some(since) => time_value(since.as_secs() as i64, i64::from(since.subsec_nanos())),
        None => time_value(metadata.ctime(), metadata.ctime_nsec()),
    }
}

/// The fields of `keys` that the file has; `None` when its data is needed and can't be read.
fn build_entry_from_disk(
    full_path: &Path,
    relative: &str,
    metadata: &fs::Metadata,
    keys: &FieldKeySetData,
) -> Option<DiskEntry> {
    let file_type = metadata.file_type();
    let entry_type = if file_type.is_dir() {
        ENTRY_DIRECTORY
    } else if file_type.is_symlink() {
        ENTRY_LINK
    } else if file_type.is_fifo() {
        ENTRY_FIFO
    } else if file_type.is_char_device() {
        ENTRY_CHARACTER_SPECIAL
    } else if file_type.is_block_device() {
        ENTRY_BLOCK_SPECIAL
    } else if file_type.is_socket() {
        ENTRY_SOCKET
    } else {
        ENTRY_REGULAR_FILE
    };
    let wants_data = keys.contains(KEY_DATA) || HASH_KEYS.iter().any(|&(key, _)| keys.contains(key));
    let data = if file_type.is_file() && wants_data {
        fs::read(full_path).ok()?
    } else {
        Vec::new()
    };
    let mut header = ArchiveHeaderData::new();
    let mut attributes = Vec::new();
    let mut add = |key: u32, value: HeaderValue| {
        if keys.contains(key) {
            header.set_field(u32::MAX, key, value);
        }
    };
    add(KEY_TYPE, HeaderValue::Unsigned(entry_type));
    add(KEY_PATH, HeaderValue::String(relative.as_bytes().to_vec()));
    if file_type.is_symlink() {
        if let Ok(target) = fs::read_link(full_path) {
            add(KEY_LINK, HeaderValue::String(target.as_os_str().as_bytes().to_vec()));
        }
    }
    if file_type.is_char_device() || file_type.is_block_device() {
        add(KEY_DEVICE, HeaderValue::Unsigned(metadata.rdev()));
    }
    // The user and group the app is told it has, as `stat` gives them.
    add(
        KEY_USER_ID,
        HeaderValue::Unsigned(u64::from(apple_user_id(metadata.uid()))),
    );
    add(
        KEY_GROUP_ID,
        HeaderValue::Unsigned(u64::from(apple_group_id(metadata.gid()))),
    );
    // Darwin makes links with the usual mask; Linux's have every permission.
    let permitted = if file_type.is_symlink() { 0o7755 } else { 0o7777 };
    add(KEY_MODE, HeaderValue::Unsigned(u64::from(metadata.mode() & permitted)));
    // Linux keeps none of Darwin's file flags.
    add(KEY_FLAGS, HeaderValue::Unsigned(0));
    add(KEY_CREATION_TIME, creation_time(metadata));
    add(KEY_MODIFIED_TIME, time_value(metadata.mtime(), metadata.mtime_nsec()));
    add(KEY_INODE, HeaderValue::Unsigned(metadata.ino()));
    if file_type.is_file() {
        add(KEY_SIZE, HeaderValue::Unsigned(metadata.len()));
    }
    // Apple counts a whole block for a directory or a link, where Linux's file systems may count none.
    let used = if file_type.is_dir() || file_type.is_symlink() {
        metadata.len().max(1).saturating_add(4095) / 4096 * 4096
    } else {
        metadata.blocks().saturating_mul(512)
    };
    add(KEY_DISK_USAGE, HeaderValue::Unsigned(used));
    if file_type.is_file() {
        add(
            KEY_DATA,
            HeaderValue::Blob {
                size: data.len() as u64,
            },
        );
    }
    if keys.contains(KEY_EXTENDED_ATTRIBUTES) {
        if let Some(mut blob) = ExtendedAttributeBlobData::read_from_path(full_path) {
            if !blob.entries.is_empty() {
                attributes = blob.encoded_bytes().to_vec();
                add(
                    KEY_EXTENDED_ATTRIBUTES,
                    HeaderValue::Blob {
                        size: attributes.len() as u64,
                    },
                );
            }
        }
    }
    for (key, function) in HASH_KEYS {
        if file_type.is_file() && keys.contains(key) {
            let bytes = compute_hash(function, &data)?;
            add(key, HeaderValue::Hash { function, bytes });
        }
    }
    Some(DiskEntry {
        header,
        data,
        attributes,
    })
}

/// A header of the file under `directory`: always its type, path and what it points to or stands
/// for, and of the other fields those in `key_set` that describe a file without holding its data.
/// Their order is Apple's, whatever the set's.
unsafe extern "C" fn header_create_with_path(
    key_set: *const FieldKeySetData,
    directory: *const libc::c_char,
    path: *const libc::c_char,
    _flags: u64,
) -> *mut ArchiveHeaderData {
    let (Some(asked), Some(full_path)) = (key_set.as_ref(), joined_path(directory, path)) else {
        return std::ptr::null_mut();
    };
    let Ok(metadata) = fs::symlink_metadata(&full_path) else {
        return std::ptr::null_mut();
    };
    let mut keys = asked.clone();
    keys.keys
        .retain(|&key| key != KEY_DATA && key != KEY_EXTENDED_ATTRIBUTES);
    for key in [KEY_TYPE, KEY_PATH, KEY_LINK, KEY_DEVICE] {
        keys.insert(key);
    }
    let relative = text_from_pointer(path).unwrap_or_default();
    build_entry_from_disk(&full_path, &relative, &metadata, &keys)
        .map_or(std::ptr::null_mut(), |entry| into_header_pointer(entry.header))
}
