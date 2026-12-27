//! Apple Archive entry headers (`AAHeader*`) with binary encoding and typed fields.
//!
//! Used by `super::register` and `super::archive_streams`. Uses `super::header_encoding`, `super`
//! constants and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: `register`, header data model and the `AAHeader*` C entry points.

use super::header_encoding::{decode_field_value, encode_field_value};
use super::{
    hash_byte_length, FIELD_TYPE_BLOB, FIELD_TYPE_FLAG, FIELD_TYPE_HASH, FIELD_TYPE_STRING, FIELD_TYPE_TIMESPEC,
    FIELD_TYPE_UINT, STATUS_ERROR, STATUS_OK,
};
use crate::loader::symbols::Registry;

const HEADER_MAGIC: [u8; 4] = *b"AA01";
const HEADER_ALTERNATE_MAGIC: [u8; 4] = *b"YAA1";

/// Registers all `AAHeader*` C entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("AAHeaderCreate", header_create as usize);
    registry.function(
        "AAHeaderCreateWithEncodedData",
        header_create_with_encoded_data as usize,
    );
    registry.function("AAHeaderClone", header_clone as usize);
    registry.function("AAHeaderAssign", header_assign as usize);
    registry.function("AAHeaderGetPayloadSize", header_get_payload_size as usize);
    registry.function("AAHeaderDestroy", header_destroy as usize);
    registry.function("AAHeaderClear", header_clear as usize);
    registry.function("AAHeaderGetEncodedSize", header_get_encoded_size as usize);
    registry.function("AAHeaderGetEncodedData", header_get_encoded_data as usize);
    registry.function("AAHeaderGetFieldCount", header_get_field_count as usize);
    registry.function("AAHeaderGetFieldType", header_get_field_type as usize);
    registry.function("AAHeaderGetFieldKey", header_get_field_key as usize);
    registry.function("AAHeaderGetKeyIndex", header_get_key_index as usize);
    registry.function("AAHeaderRemoveField", header_remove_field as usize);
    registry.function("AAHeaderGetFieldUInt", header_get_field_uint as usize);
    registry.function("AAHeaderGetFieldString", header_get_field_string as usize);
    registry.function("AAHeaderGetFieldHash", header_get_field_hash as usize);
    registry.function("AAHeaderGetFieldTimespec", header_get_field_timespec as usize);
    registry.function("AAHeaderGetFieldBlob", header_get_field_blob as usize);
    registry.function("AAHeaderSetFieldFlag", header_set_field_flag as usize);
    registry.function("AAHeaderSetFieldUInt", header_set_field_uint as usize);
    registry.function("AAHeaderSetFieldString", header_set_field_string as usize);
    registry.function("AAHeaderSetFieldHash", header_set_field_hash as usize);
    registry.function("AAHeaderSetFieldTimespec", header_set_field_timespec as usize);
    registry.function("AAHeaderSetFieldBlob", header_set_field_blob as usize);
}

#[derive(Clone, Debug)]
pub(super) enum HeaderValue {
    Flag,
    Unsigned(u64),
    String(Vec<u8>),
    Hash { function: u32, bytes: Vec<u8> },
    Timespec { seconds: i64, nanoseconds: i64 },
    Blob { size: u64 },
}

#[derive(Clone, Debug)]
pub(super) struct HeaderField {
    pub(super) key: u32,
    pub(super) value: HeaderValue,
}

#[derive(Clone, Debug, Default)]
pub(super) struct ArchiveHeaderData {
    pub(super) fields: Vec<HeaderField>,
    encoded_cache: Vec<u8>,
    cache_dirty: bool,
}

impl ArchiveHeaderData {
    /// Creates an empty header with no fields.
    pub(super) fn new() -> Self {
        Self {
            fields: Vec::new(),
            encoded_cache: Vec::new(),
            cache_dirty: true,
        }
    }

    /// Parses an Apple Archive binary header block (`AA01` or `YAA1`).
    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 6 {
            return None;
        }
        if bytes[..4] != HEADER_MAGIC && bytes[..4] != HEADER_ALTERNATE_MAGIC {
            return None;
        }
        let declared_size = usize::from(u16::from_le_bytes([bytes[4], bytes[5]]));
        if declared_size < 6 || declared_size > bytes.len() {
            return None;
        }
        let mut offset = 6usize;
        let mut fields = Vec::new();
        while offset < declared_size {
            if offset + 4 > declared_size {
                return None;
            }
            let key =
                u32::from(bytes[offset]) | (u32::from(bytes[offset + 1]) << 8) | (u32::from(bytes[offset + 2]) << 16);
            let subtype = bytes[offset + 3];
            offset += 4;
            let value = decode_field_value(subtype, bytes, &mut offset, declared_size)?;
            fields.push(HeaderField { key, value });
        }
        let mut header = Self {
            fields,
            encoded_cache: bytes[..declared_size].to_vec(),
            cache_dirty: false,
        };
        header.refresh_encoded_cache();
        Some(header)
    }

    /// Returns the binary encoding of this header, refreshing the cached bytes if dirty.
    pub(super) fn encoded_bytes(&mut self) -> &[u8] {
        if self.cache_dirty {
            self.refresh_encoded_cache();
        }
        &self.encoded_cache
    }

    /// Finds the index of the first field matching `key`.
    pub(super) fn index_of_key(&self, key: u32) -> Option<usize> {
        self.fields.iter().position(|field| field.key == key)
    }

    /// Returns the unsigned value for `key`, if present and unsigned.
    pub(super) fn unsigned_for_key(&self, key: u32) -> Option<u64> {
        self.fields.iter().find_map(|field| match &field.value {
            HeaderValue::Unsigned(value) if field.key == key => Some(*value),
            _ => None,
        })
    }

    /// Returns the UTF-8 string value for `key`, if present and string-typed.
    pub(super) fn string_for_key(&self, key: u32) -> Option<String> {
        self.fields.iter().find_map(|field| match &field.value {
            HeaderValue::String(bytes) if field.key == key => Some(String::from_utf8_lossy(bytes).into_owned()),
            _ => None,
        })
    }

    /// Returns the timespec value for `key`, if present and timespec-typed.
    pub(super) fn timespec_for_key(&self, key: u32) -> Option<(i64, i64)> {
        self.fields.iter().find_map(|field| match &field.value {
            HeaderValue::Timespec { seconds, nanoseconds } if field.key == key => Some((*seconds, *nanoseconds)),
            _ => None,
        })
    }

    /// Returns every `(key, size)` blob field in header order.
    pub(super) fn blob_fields(&self) -> Vec<(u32, u64)> {
        self.fields
            .iter()
            .filter_map(|field| match field.value {
                HeaderValue::Blob { size } => Some((field.key, size)),
                _ => None,
            })
            .collect()
    }

    /// Replaces the field at `index`, or appends for `u32::MAX`; `false` for any other place.
    pub(super) fn set_field(&mut self, index: u32, key: u32, value: HeaderValue) -> bool {
        let entry = HeaderField { key, value };
        if index == u32::MAX {
            self.fields.push(entry);
        } else if let Some(slot) = self.fields.get_mut(index as usize) {
            *slot = entry;
        } else {
            return false;
        }
        self.cache_dirty = true;
        true
    }

    /// Removes a field by key if present.
    pub(super) fn remove_by_key(&mut self, key: u32) {
        self.fields.retain(|field| field.key != key);
        self.cache_dirty = true;
    }

    fn refresh_encoded_cache(&mut self) {
        let mut body = Vec::new();
        for field in &self.fields {
            body.push((field.key & 0xFF) as u8);
            body.push(((field.key >> 8) & 0xFF) as u8);
            body.push(((field.key >> 16) & 0xFF) as u8);
            encode_field_value(&field.value, &mut body);
        }
        let total_size = (6 + body.len()).min(usize::from(u16::MAX)) as u16;
        self.encoded_cache.clear();
        self.encoded_cache.extend_from_slice(&HEADER_MAGIC);
        self.encoded_cache.extend_from_slice(&total_size.to_le_bytes());
        let allowed_body = usize::from(total_size).saturating_sub(6);
        self.encoded_cache
            .extend_from_slice(&body[..allowed_body.min(body.len())]);
        self.cache_dirty = false;
    }
}

/// Boxes a header on the heap and returns its opaque C pointer.
pub(super) fn into_header_pointer(header: ArchiveHeaderData) -> *mut ArchiveHeaderData {
    Box::into_raw(Box::new(header))
}

unsafe extern "C" fn header_create() -> *mut ArchiveHeaderData {
    into_header_pointer(ArchiveHeaderData::new())
}

unsafe extern "C" fn header_create_with_encoded_data(size: usize, data: *const u8) -> *mut ArchiveHeaderData {
    if data.is_null() || size < 6 {
        return std::ptr::null_mut();
    }
    let slice = std::slice::from_raw_parts(data, size);
    ArchiveHeaderData::decode(slice).map_or(std::ptr::null_mut(), into_header_pointer)
}

unsafe extern "C" fn header_clone(header: *const ArchiveHeaderData) -> *mut ArchiveHeaderData {
    if header.is_null() {
        return std::ptr::null_mut();
    }
    into_header_pointer((*header).clone())
}

/// A header assigned to itself is left with no fields and no bytes, and the call fails.
unsafe extern "C" fn header_assign(header: *mut ArchiveHeaderData, source: *const ArchiveHeaderData) -> i32 {
    if std::ptr::eq(header, source) {
        if let Some(header) = header.as_mut() {
            header.fields.clear();
            header.encoded_cache.clear();
            header.cache_dirty = false;
        }
        return STATUS_ERROR;
    }
    let Some(source) = source.as_ref().cloned() else {
        return STATUS_ERROR;
    };
    let Some(header) = header.as_mut() else {
        return STATUS_ERROR;
    };
    *header = source;
    STATUS_OK
}

/// The total size of the header's blobs.
unsafe extern "C" fn header_get_payload_size(header: *const ArchiveHeaderData) -> u64 {
    header.as_ref().map_or(0, |header| {
        header
            .blob_fields()
            .iter()
            .fold(0u64, |total, &(_, size)| total.saturating_add(size))
    })
}

unsafe extern "C" fn header_destroy(header: *mut ArchiveHeaderData) {
    if !header.is_null() {
        drop(Box::from_raw(header));
    }
}

unsafe extern "C" fn header_clear(header: *mut ArchiveHeaderData) -> i32 {
    if header.is_null() {
        return STATUS_ERROR;
    }
    (*header).fields.clear();
    (*header).cache_dirty = true;
    STATUS_OK
}

unsafe extern "C" fn header_get_encoded_size(header: *mut ArchiveHeaderData) -> usize {
    if header.is_null() {
        return 0;
    }
    (*header).encoded_bytes().len()
}

unsafe extern "C" fn header_get_encoded_data(header: *mut ArchiveHeaderData) -> *const u8 {
    if header.is_null() {
        return std::ptr::null();
    }
    (*header).encoded_bytes().as_ptr()
}

unsafe extern "C" fn header_get_field_count(header: *const ArchiveHeaderData) -> u32 {
    if header.is_null() {
        return 0;
    }
    (*header).fields.len() as u32
}

unsafe extern "C" fn header_get_field_type(header: *const ArchiveHeaderData, index: u32) -> i32 {
    let Some(header) = header.as_ref() else {
        return STATUS_ERROR;
    };
    match header.fields.get(index as usize).map(|field| &field.value) {
        Some(HeaderValue::Flag) => FIELD_TYPE_FLAG,
        Some(HeaderValue::Unsigned(_)) => FIELD_TYPE_UINT,
        Some(HeaderValue::String(_)) => FIELD_TYPE_STRING,
        Some(HeaderValue::Hash { .. }) => FIELD_TYPE_HASH,
        Some(HeaderValue::Timespec { .. }) => FIELD_TYPE_TIMESPEC,
        Some(HeaderValue::Blob { .. }) => FIELD_TYPE_BLOB,
        None => STATUS_ERROR,
    }
}

unsafe extern "C" fn header_get_field_key(header: *const ArchiveHeaderData, index: u32) -> u32 {
    let Some(header) = header.as_ref() else {
        return 0;
    };
    header.fields.get(index as usize).map_or(0, |field| field.key)
}

unsafe extern "C" fn header_get_key_index(header: *const ArchiveHeaderData, key: u32) -> i32 {
    if header.is_null() {
        return STATUS_ERROR;
    }
    (*header).index_of_key(key).map_or(STATUS_ERROR, |index| index as i32)
}

unsafe extern "C" fn header_remove_field(header: *mut ArchiveHeaderData, index: u32) -> i32 {
    if header.is_null() {
        return STATUS_ERROR;
    }
    let slot = index as usize;
    if slot >= (*header).fields.len() {
        return STATUS_ERROR;
    }
    (*header).fields.remove(slot);
    (*header).cache_dirty = true;
    STATUS_OK
}

unsafe extern "C" fn header_get_field_uint(header: *const ArchiveHeaderData, index: u32, value: *mut u64) -> i32 {
    let Some(header) = header.as_ref() else {
        return STATUS_ERROR;
    };
    if value.is_null() {
        return STATUS_ERROR;
    }
    match header.fields.get(index as usize).map(|field| &field.value) {
        Some(HeaderValue::Unsigned(number)) => {
            *value = *number;
            STATUS_OK
        }
        _ => STATUS_ERROR,
    }
}

unsafe extern "C" fn header_get_field_string(
    header: *const ArchiveHeaderData,
    index: u32,
    capacity: usize,
    value: *mut libc::c_char,
    length: *mut usize,
) -> i32 {
    let Some(header) = header.as_ref() else {
        return STATUS_ERROR;
    };
    if length.is_null() {
        return STATUS_ERROR;
    }
    let Some(HeaderField {
        value: HeaderValue::String(bytes),
        ..
    }) = header.fields.get(index as usize)
    else {
        return STATUS_ERROR;
    };
    *length = bytes.len();
    if !value.is_null() && capacity > 0 {
        let copy_count = bytes.len().min(capacity.saturating_sub(1));
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), value as *mut u8, copy_count);
        *value.add(copy_count) = 0;
    }
    STATUS_OK
}

unsafe extern "C" fn header_get_field_hash(
    header: *const ArchiveHeaderData,
    index: u32,
    capacity: usize,
    function_out: *mut u32,
    value: *mut u8,
) -> i32 {
    let Some(header) = header.as_ref() else {
        return STATUS_ERROR;
    };
    if function_out.is_null() {
        return STATUS_ERROR;
    }
    let Some(HeaderField {
        value: HeaderValue::Hash { function, bytes },
        ..
    }) = header.fields.get(index as usize)
    else {
        return STATUS_ERROR;
    };
    *function_out = *function;
    if !value.is_null() {
        if capacity < bytes.len() {
            return STATUS_ERROR;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), value, bytes.len());
    }
    STATUS_OK
}

unsafe extern "C" fn header_get_field_timespec(
    header: *const ArchiveHeaderData,
    index: u32,
    value: *mut libc::timespec,
) -> i32 {
    let Some(header) = header.as_ref() else {
        return STATUS_ERROR;
    };
    if value.is_null() {
        return STATUS_ERROR;
    }
    match header.fields.get(index as usize).map(|field| &field.value) {
        Some(HeaderValue::Timespec { seconds, nanoseconds }) => {
            (*value).tv_sec = *seconds as libc::time_t;
            (*value).tv_nsec = *nanoseconds as libc::c_long;
            STATUS_OK
        }
        _ => STATUS_ERROR,
    }
}

unsafe extern "C" fn header_get_field_blob(
    header: *const ArchiveHeaderData,
    index: u32,
    size_out: *mut u64,
    offset_out: *mut u64,
) -> i32 {
    let Some(header) = header.as_ref() else {
        return STATUS_ERROR;
    };
    if size_out.is_null() || offset_out.is_null() {
        return STATUS_ERROR;
    }
    let slot = index as usize;
    let Some(HeaderField {
        value: HeaderValue::Blob { size },
        ..
    }) = header.fields.get(slot)
    else {
        return STATUS_ERROR;
    };
    let mut preceding = 0u64;
    for field in &header.fields[..slot] {
        if let HeaderValue::Blob { size: earlier } = field.value {
            preceding = preceding.saturating_add(earlier);
        }
    }
    *size_out = *size;
    *offset_out = preceding;
    STATUS_OK
}

/// The answer of a call that sets a field.
fn placed(done: bool) -> i32 {
    if done {
        STATUS_OK
    } else {
        STATUS_ERROR
    }
}

unsafe extern "C" fn header_set_field_flag(header: *mut ArchiveHeaderData, index: u32, key: u32) -> i32 {
    if header.is_null() {
        return STATUS_ERROR;
    }
    placed((*header).set_field(index, key, HeaderValue::Flag))
}

unsafe extern "C" fn header_set_field_uint(header: *mut ArchiveHeaderData, index: u32, key: u32, value: u64) -> i32 {
    if header.is_null() {
        return STATUS_ERROR;
    }
    placed((*header).set_field(index, key, HeaderValue::Unsigned(value)))
}

unsafe extern "C" fn header_set_field_string(
    header: *mut ArchiveHeaderData,
    index: u32,
    key: u32,
    value: *const libc::c_char,
    length: usize,
) -> i32 {
    if header.is_null() || (value.is_null() && length > 0) {
        return STATUS_ERROR;
    }
    let bytes = if length == 0 {
        Vec::new()
    } else {
        std::slice::from_raw_parts(value as *const u8, length).to_vec()
    };
    placed((*header).set_field(index, key, HeaderValue::String(bytes)))
}

unsafe extern "C" fn header_set_field_hash(
    header: *mut ArchiveHeaderData,
    index: u32,
    key: u32,
    function: u32,
    value: *const u8,
) -> i32 {
    let expected = hash_byte_length(function);
    if header.is_null() || value.is_null() || expected == 0 {
        return STATUS_ERROR;
    }
    let bytes = std::slice::from_raw_parts(value, expected).to_vec();
    placed((*header).set_field(index, key, HeaderValue::Hash { function, bytes }))
}

unsafe extern "C" fn header_set_field_timespec(
    header: *mut ArchiveHeaderData,
    index: u32,
    key: u32,
    value: *const libc::timespec,
) -> i32 {
    if header.is_null() || value.is_null() {
        return STATUS_ERROR;
    }
    let time = value.read_unaligned();
    let value = HeaderValue::Timespec {
        seconds: time.tv_sec,
        nanoseconds: time.tv_nsec,
    };
    placed((*header).set_field(index, key, value))
}

unsafe extern "C" fn header_set_field_blob(header: *mut ArchiveHeaderData, index: u32, key: u32, size: u64) -> i32 {
    if header.is_null() {
        return STATUS_ERROR;
    }
    placed((*header).set_field(index, key, HeaderValue::Blob { size }))
}
