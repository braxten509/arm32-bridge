//! Apple Archive directory extraction (`ExtractState`) and directory scanning (`AAPathList*`).
//!
//! Used by `super::archive_streams`. Uses `super::{headers, metadata}` and host filesystem APIs.
//!
//! Main parts, in order: `register`, field key constants, `ExtractState` extraction engine,
//! directory scanning (`AAPathList*`), and `AAArchiveStreamWritePathList`.

use super::archive_streams::{
    archive_stream_write_blob, archive_stream_write_header, ArchiveStream, FilterHook, MessageProc,
};
use super::headers::{ArchiveHeaderData, HeaderValue};
use super::metadata::{ExtendedAttributeBlobData, FieldKeySetData};
use super::{
    compute_hash, host_path_from_pointer, pack_field_key, safe_join_relative, text_from_pointer, ENTRY_BLOCK_SPECIAL,
    ENTRY_CHARACTER_SPECIAL, ENTRY_DIRECTORY, ENTRY_FIFO, ENTRY_LINK, ENTRY_METADATA, ENTRY_REGULAR_FILE, ENTRY_SOCKET,
    FLAG_IGNORE_NOT_PERMITTED, HASH_CRC32, HASH_SHA1, HASH_SHA256, HASH_SHA384, HASH_SHA512, MESSAGE_ENCODE_SCANNING,
    MESSAGE_EXTRACT_ATTRIBUTES, MESSAGE_EXTRACT_BEGIN, MESSAGE_EXTRACT_END, MESSAGE_EXTRACT_EXTENDED_ATTRIBUTES,
    MESSAGE_EXTRACT_FAIL, MESSAGE_SEARCH_EXCLUDE, MESSAGE_SEARCH_FAIL, MESSAGE_SEARCH_PRUNE_DIRECTORY,
    MESSAGE_STATUS_CANCEL, MESSAGE_STATUS_OK, MESSAGE_STATUS_SKIP, STATUS_ERROR, STATUS_OK,
};
use crate::loader::symbols::Registry;
use std::ffi::CString;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

const KEY_TYPE: u32 = pack_field_key(b"TYP");
pub(super) const KEY_PATH: u32 = pack_field_key(b"PAT");
const KEY_LINK: u32 = pack_field_key(b"LNK");
const KEY_DATA: u32 = pack_field_key(b"DAT");
const KEY_SIZE: u32 = pack_field_key(b"SIZ");
const KEY_USER_ID: u32 = pack_field_key(b"UID");
const KEY_GROUP_ID: u32 = pack_field_key(b"GID");
const KEY_MODE: u32 = pack_field_key(b"MOD");
const KEY_FLAGS: u32 = pack_field_key(b"FLG");
const KEY_MODIFIED_TIME: u32 = pack_field_key(b"MTM");
const KEY_CHANGED_TIME: u32 = pack_field_key(b"CTM");
const KEY_BIRTH_TIME: u32 = pack_field_key(b"BTM");
const KEY_EXTENDED_ATTRIBUTES: u32 = pack_field_key(b"XAT");
const KEY_CRC32: u32 = pack_field_key(b"CKS");
const KEY_SHA1: u32 = pack_field_key(b"SH1");
const KEY_SHA256: u32 = pack_field_key(b"SH2");
const KEY_SHA384: u32 = pack_field_key(b"SH3");
const KEY_SHA512: u32 = pack_field_key(b"SH5");

/// Registers `AAPathList*` and `AAArchiveStreamWritePathList` C entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function(
        "AAPathListCreateWithDirectoryContents",
        path_list_create_with_directory_contents as usize,
    );
    registry.function("AAPathListDestroy", path_list_destroy as usize);
    registry.function("AAArchiveStreamWritePathList", archive_stream_write_path_list as usize);
}

pub(super) struct ExtractState {
    directory: PathBuf,
    filter: FilterHook,
    flags: u64,
    active_path: Option<PathBuf>,
    active_relative: String,
    active_header: Option<ArchiveHeaderData>,
    active_file: Option<File>,
    pending_xat: Vec<u8>,
    expected_xat_size: usize,
    skip_current: bool,
}

impl ExtractState {
    /// Creates a fresh extraction target state rooted at `directory`.
    pub(super) fn new(directory: PathBuf, filter: FilterHook, flags: u64) -> Self {
        Self {
            directory,
            filter,
            flags,
            active_path: None,
            active_relative: String::new(),
            active_header: None,
            active_file: None,
            pending_xat: Vec::new(),
            expected_xat_size: 0,
            skip_current: false,
        }
    }

    /// Finalizes the currently open file, applies metadata and xattrs, and sends `extractEnd`.
    pub(super) fn finish_active(&mut self) -> i32 {
        self.active_file = None;
        let Some(full_path) = self.active_path.take() else {
            self.active_header = None;
            self.pending_xat.clear();
            self.expected_xat_size = 0;
            self.skip_current = false;
            return STATUS_OK;
        };
        if let Some(header) = self.active_header.take() {
            if !self.skip_current {
                let mut attributes = extract_attributes_header(&header);
                let decision = unsafe {
                    self.filter.send(
                        MESSAGE_EXTRACT_ATTRIBUTES,
                        &self.active_relative,
                        (&mut attributes as *mut ArchiveHeaderData).cast(),
                    )
                };
                if decision == MESSAGE_STATUS_CANCEL {
                    return STATUS_ERROR;
                }
                if decision == MESSAGE_STATUS_OK {
                    apply_attributes(&full_path, &attributes, self.flags);
                }
                if !self.pending_xat.is_empty() {
                    if let Some(mut blob) = ExtendedAttributeBlobData::decode(&self.pending_xat) {
                        let xat_decision = unsafe {
                            self.filter.send(
                                MESSAGE_EXTRACT_EXTENDED_ATTRIBUTES,
                                &self.active_relative,
                                (&mut blob as *mut ExtendedAttributeBlobData).cast(),
                            )
                        };
                        if xat_decision == MESSAGE_STATUS_CANCEL {
                            return STATUS_ERROR;
                        }
                        if xat_decision == MESSAGE_STATUS_OK {
                            let _ = blob.apply_to_path(&full_path, self.flags);
                        }
                    }
                }
                let mut cloned = header;
                let end_decision = unsafe {
                    self.filter.send(
                        MESSAGE_EXTRACT_END,
                        &self.active_relative,
                        (&mut cloned as *mut ArchiveHeaderData).cast(),
                    )
                };
                if end_decision == MESSAGE_STATUS_CANCEL {
                    return STATUS_ERROR;
                }
            }
        }
        self.pending_xat.clear();
        self.expected_xat_size = 0;
        self.skip_current = false;
        STATUS_OK
    }

    /// Starts extracting the entry described by `header` into `directory`.
    pub(super) fn begin_entry(&mut self, header: &ArchiveHeaderData) -> i32 {
        if self.finish_active() < 0 {
            return STATUS_ERROR;
        }
        let relative = header.string_for_key(KEY_PATH).unwrap_or_default();
        let entry_type = header.unsigned_for_key(KEY_TYPE).unwrap_or(ENTRY_REGULAR_FILE);
        if entry_type == ENTRY_METADATA {
            self.skip_current = true;
            return STATUS_OK;
        }
        let mut copy = header.clone();
        let decision = unsafe {
            self.filter.send(
                MESSAGE_EXTRACT_BEGIN,
                &relative,
                (&mut copy as *mut ArchiveHeaderData).cast(),
            )
        };
        if decision == MESSAGE_STATUS_CANCEL {
            return STATUS_ERROR;
        }
        if decision == MESSAGE_STATUS_SKIP {
            self.skip_current = true;
            return STATUS_OK;
        }
        let Some(full_path) = safe_join_relative(&self.directory, &relative) else {
            let _ = unsafe {
                self.filter.send(
                    MESSAGE_EXTRACT_FAIL,
                    &relative,
                    (&mut copy as *mut ArchiveHeaderData).cast(),
                )
            };
            return STATUS_ERROR;
        };
        if let Some(parent) = full_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let create_result = match entry_type {
            ENTRY_DIRECTORY => fs::create_dir_all(&full_path),
            ENTRY_LINK => {
                let target = header.string_for_key(KEY_LINK).unwrap_or_default();
                let _ = fs::remove_file(&full_path);
                std::os::unix::fs::symlink(target, &full_path)
            }
            ENTRY_REGULAR_FILE => File::create(&full_path).map(|file| {
                self.active_file = Some(file);
            }),
            _ => Ok(()),
        };
        if create_result.is_err() {
            let fail = unsafe {
                self.filter.send(
                    MESSAGE_EXTRACT_FAIL,
                    &relative,
                    (&mut copy as *mut ArchiveHeaderData).cast(),
                )
            };
            if fail == MESSAGE_STATUS_SKIP {
                self.skip_current = true;
                return STATUS_OK;
            }
            return STATUS_ERROR;
        }
        self.expected_xat_size = header
            .blob_fields()
            .into_iter()
            .find_map(|(key, size)| (key == KEY_EXTENDED_ATTRIBUTES).then_some(size as usize))
            .unwrap_or(0);
        self.active_path = Some(full_path);
        self.active_relative = relative;
        self.active_header = Some(header.clone());
        STATUS_OK
    }

    /// Writes `DAT` or `XAT` blob bytes for the active entry being extracted.
    pub(super) fn write_blob(&mut self, key: u32, bytes: &[u8]) -> i32 {
        if self.skip_current {
            return STATUS_OK;
        }
        if key == KEY_DATA {
            if let Some(file) = self.active_file.as_mut() {
                if file.write_all(bytes).is_err() {
                    return STATUS_ERROR;
                }
            }
        } else if key == KEY_EXTENDED_ATTRIBUTES && self.pending_xat.len() < self.expected_xat_size {
            self.pending_xat.extend_from_slice(bytes);
        }
        STATUS_OK
    }
}

fn extract_attributes_header(source: &ArchiveHeaderData) -> ArchiveHeaderData {
    let mut output = ArchiveHeaderData::new();
    for key in [
        KEY_USER_ID,
        KEY_GROUP_ID,
        KEY_FLAGS,
        KEY_MODE,
        KEY_MODIFIED_TIME,
        KEY_CHANGED_TIME,
        KEY_BIRTH_TIME,
    ] {
        if let Some(field) = source.fields.iter().find(|item| item.key == key) {
            output.fields.push(field.clone());
        }
    }
    output
}

fn apply_attributes(path: &Path, attributes: &ArchiveHeaderData, flags: u64) {
    if let Some(mode) = attributes.unsigned_for_key(KEY_MODE) {
        let permissions = fs::Permissions::from_mode((mode as u32) & 0o7777);
        if fs::set_permissions(path, permissions).is_err() && (flags & FLAG_IGNORE_NOT_PERMITTED == 0) {
            // Symlinks and restricted filesystems may refuse chmod; keep extraction moving.
        }
    }
    if let Some((seconds, nanoseconds)) = attributes.timespec_for_key(KEY_MODIFIED_TIME) {
        if let Ok(path_text) = CString::new(path.as_os_str().as_bytes()) {
            let times = [
                libc::timespec {
                    tv_sec: seconds as libc::time_t,
                    tv_nsec: nanoseconds as libc::c_long,
                },
                libc::timespec {
                    tv_sec: seconds as libc::time_t,
                    tv_nsec: nanoseconds as libc::c_long,
                },
            ];
            unsafe {
                libc::utimensat(
                    libc::AT_FDCWD,
                    path_text.as_ptr(),
                    times.as_ptr(),
                    libc::AT_SYMLINK_NOFOLLOW,
                );
            }
        }
    }
}

struct PathListData {
    paths: Vec<String>,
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
    let start_relative = text_from_pointer(subpath).unwrap_or_default();
    let filter = FilterHook { context, callback };
    let mut paths = Vec::new();
    if !collect_directory_paths(&base, &start_relative, filter, &mut paths) {
        return std::ptr::null_mut();
    }
    Box::into_raw(Box::new(PathListData { paths }))
}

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
    if !relative.is_empty() {
        let decision = filter.send(MESSAGE_SEARCH_EXCLUDE, relative, std::ptr::null_mut());
        if decision == MESSAGE_STATUS_CANCEL {
            return false;
        }
        if decision == MESSAGE_STATUS_SKIP {
            return true;
        }
        output.push(relative.to_string());
    }
    if metadata.file_type().is_dir() {
        if !relative.is_empty() {
            let prune = filter.send(MESSAGE_SEARCH_PRUNE_DIRECTORY, relative, std::ptr::null_mut());
            if prune == MESSAGE_STATUS_CANCEL {
                return false;
            }
            if prune == MESSAGE_STATUS_SKIP {
                return true;
            }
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
        let (mut header, file_bytes, xat_bytes) = build_entry_from_disk(&full_path, relative, &metadata, keys);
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

fn build_entry_from_disk(
    full_path: &Path,
    relative: &str,
    metadata: &fs::Metadata,
    keys: &FieldKeySetData,
) -> (ArchiveHeaderData, Vec<u8>, Vec<u8>) {
    let mut header = ArchiveHeaderData::new();
    let file_type = metadata.file_type();
    let entry_type = if file_type.is_file() {
        ENTRY_REGULAR_FILE
    } else if file_type.is_dir() {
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
    let file_bytes = if file_type.is_file() {
        fs::read(full_path).unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut xat_bytes = Vec::new();
    if keys.contains(KEY_TYPE) {
        header.set_field(u32::MAX, KEY_TYPE, HeaderValue::Unsigned(entry_type));
    }
    if keys.contains(KEY_PATH) {
        header.set_field(u32::MAX, KEY_PATH, HeaderValue::String(relative.as_bytes().to_vec()));
    }
    if file_type.is_symlink() && keys.contains(KEY_LINK) {
        if let Ok(target) = fs::read_link(full_path) {
            header.set_field(
                u32::MAX,
                KEY_LINK,
                HeaderValue::String(target.as_os_str().as_bytes().to_vec()),
            );
        }
    }
    if keys.contains(KEY_USER_ID) {
        header.set_field(u32::MAX, KEY_USER_ID, HeaderValue::Unsigned(u64::from(metadata.uid())));
    }
    if keys.contains(KEY_GROUP_ID) {
        header.set_field(u32::MAX, KEY_GROUP_ID, HeaderValue::Unsigned(u64::from(metadata.gid())));
    }
    if keys.contains(KEY_MODE) {
        header.set_field(
            u32::MAX,
            KEY_MODE,
            HeaderValue::Unsigned(u64::from(metadata.mode() & 0o7777)),
        );
    }
    if keys.contains(KEY_MODIFIED_TIME) {
        header.set_field(
            u32::MAX,
            KEY_MODIFIED_TIME,
            HeaderValue::Timespec {
                seconds: metadata.mtime(),
                nanoseconds: metadata.mtime_nsec(),
            },
        );
    }
    if keys.contains(KEY_CHANGED_TIME) {
        header.set_field(
            u32::MAX,
            KEY_CHANGED_TIME,
            HeaderValue::Timespec {
                seconds: metadata.ctime(),
                nanoseconds: metadata.ctime_nsec(),
            },
        );
    }
    if file_type.is_file() && keys.contains(KEY_SIZE) {
        header.set_field(u32::MAX, KEY_SIZE, HeaderValue::Unsigned(file_bytes.len() as u64));
    }
    if file_type.is_file() && keys.contains(KEY_DATA) {
        header.set_field(
            u32::MAX,
            KEY_DATA,
            HeaderValue::Blob {
                size: file_bytes.len() as u64,
            },
        );
    }
    if keys.contains(KEY_EXTENDED_ATTRIBUTES) {
        if let Some(mut blob) = ExtendedAttributeBlobData::read_from_path(full_path) {
            if !blob.entries.is_empty() {
                xat_bytes = blob.encoded_bytes().to_vec();
                header.set_field(
                    u32::MAX,
                    KEY_EXTENDED_ATTRIBUTES,
                    HeaderValue::Blob {
                        size: xat_bytes.len() as u64,
                    },
                );
            }
        }
    }
    for (key, function) in [
        (KEY_CRC32, HASH_CRC32),
        (KEY_SHA1, HASH_SHA1),
        (KEY_SHA256, HASH_SHA256),
        (KEY_SHA384, HASH_SHA384),
        (KEY_SHA512, HASH_SHA512),
    ] {
        if file_type.is_file() && keys.contains(key) {
            if let Some(digest) = compute_hash(function, &file_bytes) {
                header.set_field(
                    u32::MAX,
                    key,
                    HeaderValue::Hash {
                        function,
                        bytes: digest,
                    },
                );
            }
        }
    }
    (header, file_bytes, xat_bytes)
}
