//! Blobs of named values in an archive.
//!
//! These are extended attributes (`AAEntryXATBlob*`) and the authentication data of an encrypted
//! archive (`AEAAuthData*`), which are encoded alike and share their entry points.
//!
//! Used by `super::register`, `super::path_lists`, `super::directory_archive` and
//! `super::extraction_targets`. Uses `super` path helpers, `super::encryption_context` and
//! `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: `register`, the blob with its encoding, host attribute helpers, and the C
//! entry points.

use super::encryption_context::EncryptionContext;
use super::{
    host_path_from_pointer, safe_join_relative, text_from_pointer, FLAG_IGNORE_NOT_PERMITTED, FLAG_REPLACE_ATTRIBUTES,
    STATUS_ERROR, STATUS_OK,
};
use crate::loader::symbols::Registry;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Registers all `AAEntryXATBlob*` and `AEAAuthData*` C entry points.
pub(super) fn register(registry: &mut Registry) {
    for (attributes, authentication, function) in [
        ("AAEntryXATBlobCreate", "AEAAuthDataCreate", blob_create as usize),
        ("AAEntryXATBlobDestroy", "AEAAuthDataDestroy", blob_destroy as usize),
        ("AAEntryXATBlobClear", "AEAAuthDataClear", blob_clear as usize),
        (
            "AAEntryXATBlobGetEntryCount",
            "AEAAuthDataGetEntryCount",
            blob_get_entry_count as usize,
        ),
        ("AAEntryXATBlobGetEntry", "AEAAuthDataGetEntry", blob_get_entry as usize),
        (
            "AAEntryXATBlobAppendEntry",
            "AEAAuthDataAppendEntry",
            blob_append_entry as usize,
        ),
        ("AAEntryXATBlobSetEntry", "AEAAuthDataSetEntry", blob_set_entry as usize),
        (
            "AAEntryXATBlobRemoveEntry",
            "AEAAuthDataRemoveEntry",
            blob_remove_entry as usize,
        ),
        (
            "AAEntryXATBlobGetEncodedSize",
            "AEAAuthDataGetEncodedSize",
            blob_get_encoded_size as usize,
        ),
        (
            "AAEntryXATBlobGetEncodedData",
            "AEAAuthDataGetEncodedData",
            blob_get_encoded_data as usize,
        ),
    ] {
        registry.function(attributes, function);
        registry.function(authentication, function);
    }
    registry.function("AEAAuthDataCreateWithContext", blob_create_with_context as usize);
    registry.function(
        "AAEntryXATBlobCreateWithEncodedData",
        blob_create_with_encoded_data as usize,
    );
    registry.function("AAEntryXATBlobCreateWithPath", attributes_create_with_path as usize);
    registry.function("AAEntryXATBlobApplyToPath", attributes_apply_to_path as usize);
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
    /// Creates an empty blob.
    pub(super) fn new() -> Self {
        Self {
            entries: Vec::new(),
            encoded_cache: Vec::new(),
            cache_dirty: true,
        }
    }

    /// Decodes a blob of entries (`[u32 entry_size][key NUL][value]` repeated).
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
        if flags & FLAG_REPLACE_ATTRIBUTES != 0 {
            clear_attributes(full_path);
        }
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

/// Removes every attribute the host lets go of; the ones it keeps to itself stay.
fn clear_attributes(full_path: &Path) {
    let Some(blob) = ExtendedAttributeBlobData::read_from_path(full_path) else {
        return;
    };
    let Ok(path_text) = CString::new(full_path.as_os_str().as_bytes()) else {
        return;
    };
    for entry in blob.entries {
        if let Ok(name_text) = CString::new(entry.key) {
            unsafe { libc::lremovexattr(path_text.as_ptr(), name_text.as_ptr()) };
        }
    }
}

/// The blob as the app holds it, or null.
fn boxed(blob: Option<ExtendedAttributeBlobData>) -> *mut ExtendedAttributeBlobData {
    blob.map_or(std::ptr::null_mut(), |blob| Box::into_raw(Box::new(blob)))
}

/// The path the app names by a directory and what is under it.
pub(super) unsafe fn joined_path(
    directory: *const libc::c_char,
    path: *const libc::c_char,
) -> Option<std::path::PathBuf> {
    let base = host_path_from_pointer(directory)?;
    safe_join_relative(&base, &text_from_pointer(path).unwrap_or_default())
}

unsafe extern "C" fn blob_create() -> *mut ExtendedAttributeBlobData {
    boxed(Some(ExtendedAttributeBlobData::new()))
}

unsafe extern "C" fn blob_create_with_encoded_data(data: *const u8, size: usize) -> *mut ExtendedAttributeBlobData {
    if size == 0 {
        return blob_create();
    }
    if data.is_null() {
        return std::ptr::null_mut();
    }
    boxed(ExtendedAttributeBlobData::decode(std::slice::from_raw_parts(
        data, size,
    )))
}

unsafe extern "C" fn blob_create_with_context(context: *const EncryptionContext) -> *mut ExtendedAttributeBlobData {
    boxed(
        context
            .as_ref()
            .and_then(|context| ExtendedAttributeBlobData::decode(context.authentication_data())),
    )
}

unsafe extern "C" fn attributes_create_with_path(
    directory: *const libc::c_char,
    path: *const libc::c_char,
    _flags: u64,
) -> *mut ExtendedAttributeBlobData {
    let found = joined_path(directory, path).filter(|full_path| full_path.symlink_metadata().is_ok());
    boxed(found.and_then(|full_path| ExtendedAttributeBlobData::read_from_path(&full_path)))
}

unsafe extern "C" fn blob_destroy(blob: *mut ExtendedAttributeBlobData) {
    if !blob.is_null() {
        drop(Box::from_raw(blob));
    }
}

unsafe extern "C" fn blob_clear(blob: *mut ExtendedAttributeBlobData) -> i32 {
    let Some(blob) = blob.as_mut() else {
        return STATUS_ERROR;
    };
    // Encoded first, so that a blob emptied still has bytes to point at.
    blob.encoded_bytes();
    blob.entries.clear();
    blob.cache_dirty = true;
    STATUS_OK
}

unsafe extern "C" fn attributes_apply_to_path(
    blob: *const ExtendedAttributeBlobData,
    directory: *const libc::c_char,
    path: *const libc::c_char,
    flags: u64,
) -> i32 {
    match (blob.as_ref(), joined_path(directory, path)) {
        (Some(blob), Some(full_path)) => blob.apply_to_path(&full_path, flags),
        _ => STATUS_ERROR,
    }
}

unsafe extern "C" fn blob_get_entry_count(blob: *const ExtendedAttributeBlobData) -> u32 {
    blob.as_ref().map_or(0, |blob| blob.entries.len() as u32)
}

/// A capacity of 0 asks only for a length; one too small for what is there fails the call, after
/// the lengths are written.
#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn blob_get_entry(
    blob: *const ExtendedAttributeBlobData,
    index: u32,
    key_capacity: usize,
    key_buffer: *mut libc::c_char,
    key_length: *mut usize,
    data_capacity: usize,
    data_buffer: *mut u8,
    data_size: *mut usize,
) -> i32 {
    let Some(entry) = blob.as_ref().and_then(|blob| blob.entries.get(index as usize)) else {
        return STATUS_ERROR;
    };
    if !key_length.is_null() {
        *key_length = entry.key.len();
    }
    if !data_size.is_null() {
        *data_size = entry.value.len();
    }
    let key_fits = key_capacity == 0 || !key_buffer.is_null() && key_capacity > entry.key.len();
    let data_fits = data_capacity == 0 || !data_buffer.is_null() && data_capacity >= entry.value.len();
    if !key_fits || !data_fits {
        return STATUS_ERROR;
    }
    if key_capacity > 0 {
        std::ptr::copy_nonoverlapping(entry.key.as_ptr(), key_buffer.cast::<u8>(), entry.key.len());
        *key_buffer.add(entry.key.len()) = 0;
    }
    if data_capacity > 0 {
        std::ptr::copy_nonoverlapping(entry.value.as_ptr(), data_buffer, entry.value.len());
    }
    STATUS_OK
}

/// The entry the app's name and bytes make, if its size can be written in one.
unsafe fn entry_from(key: *const libc::c_char, data: *const u8, size: usize) -> Option<ExtendedAttributeEntry> {
    if key.is_null() || (data.is_null() && size > 0) {
        return None;
    }
    let key = std::ffi::CStr::from_ptr(key).to_bytes().to_vec();
    u32::try_from(size.checked_add(key.len() + 5)?).ok()?;
    let mut value = Vec::new();
    if size > 0 {
        value.try_reserve_exact(size).ok()?;
        value.extend_from_slice(std::slice::from_raw_parts(data, size));
    }
    Some(ExtendedAttributeEntry { key, value })
}

unsafe extern "C" fn blob_append_entry(
    blob: *mut ExtendedAttributeBlobData,
    key: *const libc::c_char,
    data: *const u8,
    size: usize,
) -> i32 {
    let (Some(blob), Some(entry)) = (blob.as_mut(), entry_from(key, data, size)) else {
        return STATUS_ERROR;
    };
    blob.entries.push(entry);
    blob.cache_dirty = true;
    STATUS_OK
}

unsafe extern "C" fn blob_set_entry(
    blob: *mut ExtendedAttributeBlobData,
    index: u32,
    key: *const libc::c_char,
    data: *const u8,
    size: usize,
) -> i32 {
    let (Some(blob), Some(entry)) = (blob.as_mut(), entry_from(key, data, size)) else {
        return STATUS_ERROR;
    };
    let Some(slot) = blob.entries.get_mut(index as usize) else {
        return STATUS_ERROR;
    };
    *slot = entry;
    blob.cache_dirty = true;
    STATUS_OK
}

unsafe extern "C" fn blob_remove_entry(blob: *mut ExtendedAttributeBlobData, index: u32) -> i32 {
    match blob.as_mut() {
        Some(blob) if (index as usize) < blob.entries.len() => {
            blob.entries.remove(index as usize);
            blob.cache_dirty = true;
            STATUS_OK
        }
        _ => STATUS_ERROR,
    }
}

unsafe extern "C" fn blob_get_encoded_size(blob: *mut ExtendedAttributeBlobData) -> usize {
    blob.as_mut().map_or(0, |blob| blob.encoded_bytes().len())
}

/// Null for a blob that never held an entry.
unsafe extern "C" fn blob_get_encoded_data(blob: *mut ExtendedAttributeBlobData) -> *const u8 {
    let Some(blob) = blob.as_mut() else {
        return std::ptr::null();
    };
    blob.encoded_bytes();
    if blob.encoded_cache.capacity() == 0 {
        std::ptr::null()
    } else {
        blob.encoded_cache.as_ptr()
    }
}
