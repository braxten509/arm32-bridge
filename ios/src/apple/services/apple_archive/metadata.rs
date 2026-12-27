//! Apple Archive field key sets (`AAFieldKeySet*`) and extended attribute blobs (`AAEntryXATBlob*`).
//!
//! Used by `super::register` and `super::archive_streams`. Uses `super` path helpers and
//! `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: `register`, field key set struct and C entry points, extended attribute
//! blob struct and wire encoding, host xattr helpers, and the `AAEntryXATBlob*` C entry points.

use super::{
    host_path_from_pointer, safe_join_relative, text_from_pointer, FLAG_IGNORE_NOT_PERMITTED, STATUS_ERROR, STATUS_OK,
};
use crate::loader::symbols::Registry;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Registers all `AAFieldKeySet*` and `AAEntryXATBlob*` C entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("AAFieldKeySetCreate", key_set_create as usize);
    registry.function("AAFieldKeySetCreateWithString", key_set_create_with_string as usize);
    registry.function("AAFieldKeySetClone", key_set_clone as usize);
    registry.function("AAFieldKeySetDestroy", key_set_destroy as usize);
    registry.function("AAFieldKeySetGetKeyCount", key_set_get_key_count as usize);
    registry.function("AAFieldKeySetGetKey", key_set_get_key as usize);
    registry.function("AAFieldKeySetClear", key_set_clear as usize);
    registry.function("AAFieldKeySetInsertKey", key_set_insert_key as usize);
    registry.function("AAFieldKeySetRemoveKey", key_set_remove_key as usize);

    registry.function("AAEntryXATBlobCreate", extended_attributes_create as usize);
    registry.function(
        "AAEntryXATBlobCreateWithEncodedData",
        extended_attributes_create_with_encoded_data as usize,
    );
    registry.function(
        "AAEntryXATBlobCreateWithPath",
        extended_attributes_create_with_path as usize,
    );
    registry.function("AAEntryXATBlobDestroy", extended_attributes_destroy as usize);
    registry.function("AAEntryXATBlobClear", extended_attributes_clear as usize);
    registry.function("AAEntryXATBlobApplyToPath", extended_attributes_apply_to_path as usize);
    registry.function(
        "AAEntryXATBlobGetEntryCount",
        extended_attributes_get_entry_count as usize,
    );
    registry.function("AAEntryXATBlobGetEntry", extended_attributes_get_entry as usize);
    registry.function("AAEntryXATBlobAppendEntry", extended_attributes_append_entry as usize);
    registry.function(
        "AAEntryXATBlobGetEncodedSize",
        extended_attributes_get_encoded_size as usize,
    );
    registry.function(
        "AAEntryXATBlobGetEncodedData",
        extended_attributes_get_encoded_data as usize,
    );
}

#[derive(Clone, Debug, Default)]
pub(super) struct FieldKeySetData {
    pub(super) keys: Vec<u32>,
}

impl FieldKeySetData {
    /// Returns whether `key` is present in this set.
    pub(super) fn contains(&self, key: u32) -> bool {
        self.keys.contains(&key)
    }

    fn insert(&mut self, key: u32) {
        if key != 0 && !self.keys.contains(&key) {
            self.keys.push(key);
        }
    }
}

unsafe extern "C" fn key_set_create() -> *mut FieldKeySetData {
    Box::into_raw(Box::new(FieldKeySetData::default()))
}

unsafe extern "C" fn key_set_create_with_string(text: *const libc::c_char) -> *mut FieldKeySetData {
    let Some(list) = text_from_pointer(text) else {
        return std::ptr::null_mut();
    };
    let mut key_set = FieldKeySetData::default();
    for token in list.split(',') {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut code = 0u32;
        for (position, byte) in trimmed.as_bytes().iter().take(3).enumerate() {
            code |= u32::from(*byte) << (8 * position);
        }
        key_set.insert(code);
    }
    Box::into_raw(Box::new(key_set))
}

unsafe extern "C" fn key_set_clone(key_set: *const FieldKeySetData) -> *mut FieldKeySetData {
    if key_set.is_null() {
        return std::ptr::null_mut();
    }
    Box::into_raw(Box::new((*key_set).clone()))
}

unsafe extern "C" fn key_set_destroy(key_set: *mut FieldKeySetData) {
    if !key_set.is_null() {
        drop(Box::from_raw(key_set));
    }
}

unsafe extern "C" fn key_set_get_key_count(key_set: *const FieldKeySetData) -> u32 {
    if key_set.is_null() {
        return 0;
    }
    (*key_set).keys.len() as u32
}

unsafe extern "C" fn key_set_get_key(key_set: *const FieldKeySetData, index: u32) -> u32 {
    let Some(key_set) = key_set.as_ref() else {
        return 0;
    };
    key_set.keys.get(index as usize).copied().unwrap_or(0)
}

unsafe extern "C" fn key_set_clear(key_set: *mut FieldKeySetData) -> i32 {
    if key_set.is_null() {
        return STATUS_ERROR;
    }
    (*key_set).keys.clear();
    STATUS_OK
}

unsafe extern "C" fn key_set_insert_key(key_set: *mut FieldKeySetData, key: u32) -> i32 {
    if key_set.is_null() {
        return STATUS_ERROR;
    }
    (*key_set).insert(key);
    STATUS_OK
}

unsafe extern "C" fn key_set_remove_key(key_set: *mut FieldKeySetData, key: u32) -> i32 {
    if key_set.is_null() {
        return STATUS_ERROR;
    }
    (*key_set).keys.retain(|existing| *existing != key);
    STATUS_OK
}

#[derive(Clone, Debug)]
pub(super) struct ExtendedAttributeEntry {
    pub(super) key: Vec<u8>,
    pub(super) value: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ExtendedAttributeBlobData {
    pub(super) entries: Vec<ExtendedAttributeEntry>,
    encoded_cache: Vec<u8>,
    cache_dirty: bool,
}

impl ExtendedAttributeBlobData {
    /// Creates an empty extended attribute collection.
    pub(super) fn new() -> Self {
        Self {
            entries: Vec::new(),
            encoded_cache: Vec::new(),
            cache_dirty: true,
        }
    }

    /// Decodes an Apple Archive XAT blob (`[u32 entry_size][key NUL][value]` repeated).
    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        let mut offset = 0usize;
        let mut entries = Vec::new();
        while offset < bytes.len() {
            if offset + 4 > bytes.len() {
                return None;
            }
            let record_size = u32::from_le_bytes(bytes[offset..offset + 4].try_into().ok()?) as usize;
            if record_size < 5 || offset + record_size > bytes.len() {
                return None;
            }
            let payload = &bytes[offset + 4..offset + record_size];
            let nul_position = payload.iter().position(|&byte| byte == 0)?;
            let key = payload[..nul_position].to_vec();
            let value = payload[nul_position + 1..].to_vec();
            entries.push(ExtendedAttributeEntry { key, value });
            offset += record_size;
        }
        let mut blob = Self {
            entries,
            encoded_cache: Vec::new(),
            cache_dirty: true,
        };
        blob.refresh_encoded_cache();
        Some(blob)
    }

    /// Reads extended attributes from a host filesystem path.
    pub(super) fn read_from_path(full_path: &Path) -> Option<Self> {
        let path_text = CString::new(full_path.as_os_str().as_bytes()).ok()?;
        let mut blob = Self::new();
        let list_size = unsafe { libc::llistxattr(path_text.as_ptr(), std::ptr::null_mut(), 0) };
        if list_size <= 0 {
            return Some(blob);
        }
        let mut name_buffer = vec![0u8; list_size as usize];
        let actual = unsafe {
            libc::llistxattr(
                path_text.as_ptr(),
                name_buffer.as_mut_ptr() as *mut libc::c_char,
                name_buffer.len(),
            )
        };
        if actual <= 0 {
            return Some(blob);
        }
        for name in name_buffer[..actual as usize].split(|&byte| byte == 0) {
            if name.is_empty() {
                continue;
            }
            let Ok(name_text) = CString::new(name) else { continue };
            let value_size =
                unsafe { libc::lgetxattr(path_text.as_ptr(), name_text.as_ptr(), std::ptr::null_mut(), 0) };
            if value_size < 0 {
                continue;
            }
            let mut value = vec![0u8; value_size as usize];
            if value_size > 0 {
                let got = unsafe {
                    libc::lgetxattr(
                        path_text.as_ptr(),
                        name_text.as_ptr(),
                        value.as_mut_ptr() as *mut libc::c_void,
                        value.len(),
                    )
                };
                if got < 0 {
                    continue;
                }
                value.truncate(got as usize);
            }
            blob.entries.push(ExtendedAttributeEntry {
                key: name.to_vec(),
                value,
            });
        }
        blob.cache_dirty = true;
        Some(blob)
    }

    /// Writes stored extended attributes onto `full_path`, honoring `FLAG_IGNORE_NOT_PERMITTED`.
    pub(super) fn apply_to_path(&self, full_path: &Path, flags: u64) -> i32 {
        let Ok(path_text) = CString::new(full_path.as_os_str().as_bytes()) else {
            return STATUS_ERROR;
        };
        for entry in &self.entries {
            let Ok(name_text) = CString::new(entry.key.as_slice()) else {
                continue;
            };
            let result = unsafe {
                libc::lsetxattr(
                    path_text.as_ptr(),
                    name_text.as_ptr(),
                    entry.value.as_ptr() as *const libc::c_void,
                    entry.value.len(),
                    0,
                )
            };
            if result < 0 {
                let error = unsafe { *crate::apple_system::host_errno() };
                if error == libc::EOPNOTSUPP
                    || error == libc::ENOTSUP
                    || (flags & FLAG_IGNORE_NOT_PERMITTED != 0 && (error == libc::EPERM || error == libc::EACCES))
                {
                    continue;
                }
                return STATUS_ERROR;
            }
        }
        STATUS_OK
    }

    /// Writes stored extended attributes onto an open file or directory `descriptor`.
    pub(super) fn apply_to_descriptor(&self, descriptor: i32, flags: u64) -> i32 {
        for entry in &self.entries {
            let Ok(name_text) = CString::new(entry.key.as_slice()) else {
                continue;
            };
            let result = unsafe {
                libc::fsetxattr(
                    descriptor,
                    name_text.as_ptr(),
                    entry.value.as_ptr() as *const libc::c_void,
                    entry.value.len(),
                    0,
                )
            };
            if result < 0 {
                let error = unsafe { *crate::apple_system::host_errno() };
                if error == libc::EOPNOTSUPP
                    || error == libc::ENOTSUP
                    || (flags & FLAG_IGNORE_NOT_PERMITTED != 0 && (error == libc::EPERM || error == libc::EACCES))
                {
                    continue;
                }
                return STATUS_ERROR;
            }
        }
        STATUS_OK
    }

    /// Returns the binary encoding of this blob, rebuilding the cached bytes if dirty.
    pub(super) fn encoded_bytes(&mut self) -> &[u8] {
        if self.cache_dirty {
            self.refresh_encoded_cache();
        }
        &self.encoded_cache
    }

    fn refresh_encoded_cache(&mut self) {
        self.encoded_cache.clear();
        for entry in &self.entries {
            let record_size = (4 + entry.key.len() + 1 + entry.value.len()) as u32;
            self.encoded_cache.extend_from_slice(&record_size.to_le_bytes());
            self.encoded_cache.extend_from_slice(&entry.key);
            self.encoded_cache.push(0);
            self.encoded_cache.extend_from_slice(&entry.value);
        }
        self.cache_dirty = false;
    }
}

unsafe extern "C" fn extended_attributes_create() -> *mut ExtendedAttributeBlobData {
    Box::into_raw(Box::new(ExtendedAttributeBlobData::new()))
}

unsafe extern "C" fn extended_attributes_create_with_encoded_data(
    size: usize,
    data: *const u8,
) -> *mut ExtendedAttributeBlobData {
    if size == 0 {
        return Box::into_raw(Box::new(ExtendedAttributeBlobData::new()));
    }
    if data.is_null() {
        return std::ptr::null_mut();
    }
    let slice = std::slice::from_raw_parts(data, size);
    ExtendedAttributeBlobData::decode(slice).map_or(std::ptr::null_mut(), |blob| Box::into_raw(Box::new(blob)))
}

unsafe extern "C" fn extended_attributes_create_with_path(
    directory: *const libc::c_char,
    path: *const libc::c_char,
    _flags: u64,
) -> *mut ExtendedAttributeBlobData {
    let Some(base) = host_path_from_pointer(directory) else {
        return std::ptr::null_mut();
    };
    let relative = text_from_pointer(path).unwrap_or_default();
    let Some(full_path) = safe_join_relative(&base, &relative) else {
        return std::ptr::null_mut();
    };
    if !full_path.exists() && full_path.symlink_metadata().is_err() {
        return std::ptr::null_mut();
    }
    ExtendedAttributeBlobData::read_from_path(&full_path)
        .map_or(std::ptr::null_mut(), |blob| Box::into_raw(Box::new(blob)))
}

unsafe extern "C" fn extended_attributes_destroy(blob: *mut ExtendedAttributeBlobData) {
    if !blob.is_null() {
        drop(Box::from_raw(blob));
    }
}

unsafe extern "C" fn extended_attributes_clear(blob: *mut ExtendedAttributeBlobData) -> i32 {
    if blob.is_null() {
        return STATUS_ERROR;
    }
    (*blob).entries.clear();
    (*blob).cache_dirty = true;
    STATUS_OK
}

unsafe extern "C" fn extended_attributes_apply_to_path(
    blob: *const ExtendedAttributeBlobData,
    directory: *const libc::c_char,
    path: *const libc::c_char,
    flags: u64,
) -> i32 {
    if blob.is_null() {
        return STATUS_ERROR;
    }
    let Some(base) = host_path_from_pointer(directory) else {
        return STATUS_ERROR;
    };
    let relative = text_from_pointer(path).unwrap_or_default();
    let Some(full_path) = safe_join_relative(&base, &relative) else {
        return STATUS_ERROR;
    };
    (*blob).apply_to_path(&full_path, flags)
}

unsafe extern "C" fn extended_attributes_get_entry_count(blob: *const ExtendedAttributeBlobData) -> u32 {
    if blob.is_null() {
        return 0;
    }
    (*blob).entries.len() as u32
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn extended_attributes_get_entry(
    blob: *const ExtendedAttributeBlobData,
    index: u32,
    key_capacity: usize,
    key_buffer: *mut libc::c_char,
    key_length: *mut usize,
    data_capacity: usize,
    data_buffer: *mut u8,
    data_size: *mut usize,
) -> i32 {
    let Some(blob) = blob.as_ref() else {
        return STATUS_ERROR;
    };
    if key_length.is_null() || data_size.is_null() {
        return STATUS_ERROR;
    }
    let Some(entry) = blob.entries.get(index as usize) else {
        return STATUS_ERROR;
    };
    *key_length = entry.key.len();
    *data_size = entry.value.len();
    if !key_buffer.is_null() && key_capacity > 0 {
        let count = entry.key.len().min(key_capacity.saturating_sub(1));
        std::ptr::copy_nonoverlapping(entry.key.as_ptr(), key_buffer as *mut u8, count);
        *key_buffer.add(count) = 0;
    }
    if !data_buffer.is_null() && data_capacity > 0 {
        let count = entry.value.len().min(data_capacity);
        std::ptr::copy_nonoverlapping(entry.value.as_ptr(), data_buffer, count);
    }
    STATUS_OK
}

unsafe extern "C" fn extended_attributes_append_entry(
    blob: *mut ExtendedAttributeBlobData,
    key: *const libc::c_char,
    data: *const u8,
    size: usize,
) -> i32 {
    if blob.is_null() || key.is_null() || (data.is_null() && size > 0) {
        return STATUS_ERROR;
    }
    let key_bytes = std::ffi::CStr::from_ptr(key).to_bytes().to_vec();
    let value_bytes = if size == 0 {
        Vec::new()
    } else {
        std::slice::from_raw_parts(data, size).to_vec()
    };
    (*blob).entries.push(ExtendedAttributeEntry {
        key: key_bytes,
        value: value_bytes,
    });
    (*blob).cache_dirty = true;
    STATUS_OK
}

unsafe extern "C" fn extended_attributes_get_encoded_size(blob: *mut ExtendedAttributeBlobData) -> usize {
    if blob.is_null() {
        return 0;
    }
    (*blob).encoded_bytes().len()
}

unsafe extern "C" fn extended_attributes_get_encoded_data(blob: *mut ExtendedAttributeBlobData) -> *const u8 {
    if blob.is_null() {
        return std::ptr::null();
    }
    (*blob).encoded_bytes().as_ptr()
}
