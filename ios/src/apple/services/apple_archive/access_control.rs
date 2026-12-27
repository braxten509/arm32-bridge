//! Access control list blobs (`AAEntryACLBlob*`): entries, their encoding, and the calls on files.
//!
//! Used by `super::register`. Uses `super::keyed_blobs::joined_path`, `super` constants and
//! `crate::loader::symbols::Registry`.
//!
//! An encoded entry is its own size in four bytes, the letter of its kind, its flags and its
//! permissions in eight each, the letter of its qualifier's kind, and the qualifier. A file takes no
//! list, as on Apple's simulator: a file's list reads as empty, and putting entries on it fails.
//!
//! Main parts, in order: `register`, the list with its encoding, and the C entry points.

use super::keyed_blobs::joined_path;
use super::{STATUS_ERROR, STATUS_OK};
use crate::loader::symbols::Registry;

/// Darwin's `ACL_EXTENDED_ALLOW` and `ACL_EXTENDED_DENY`, and the letters they are stored as.
const ENTRY_ALLOWS: u32 = 1;
const ENTRY_DENIES: u32 = 2;
const STORED_ALLOWS: u8 = b'A';
const STORED_DENIES: u8 = b'D';
/// Every `acl_perm_t` of Darwin's `sys/acl.h`: reading data up to changing the owner, and waiting.
const PERMISSION_BITS: u64 = 0x3ffe | 1 << 20;
/// Every `acl_flag_t`: deferred, the inheritance bits, and never inherited.
const FLAG_BITS: u64 = 1 | 0x1f0 | 1 << 17;
/// A qualifier is a user name, a group name, a security identifier or a universal identifier.
const QUALIFIER_TYPES: [u8; 4] = *b"UGSI";
/// Bytes of an encoded entry before its qualifier.
const RECORD_HEAD: usize = 22;

/// Registers all `AAEntryACLBlob*` C entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("AAEntryACLBlobCreate", list_create as usize);
    registry.function("AAEntryACLBlobDestroy", list_destroy as usize);
    registry.function("AAEntryACLBlobCreateWithEncodedData", list_create_with_data as usize);
    registry.function("AAEntryACLBlobCreateWithPath", list_create_with_path as usize);
    registry.function("AAEntryACLBlobApplyToPath", list_apply_to_path as usize);
    registry.function("AAEntryACLBlobGetEntryCount", list_get_entry_count as usize);
    registry.function("AAEntryACLBlobGetEntry", list_get_entry as usize);
    registry.function("AAEntryACLBlobAppendEntry", list_append_entry as usize);
    registry.function("AAEntryACLBlobSetEntry", list_set_entry as usize);
    registry.function("AAEntryACLBlobClear", list_clear as usize);
    registry.function("AAEntryACLBlobRemoveEntry", list_remove_entry as usize);
    registry.function("AAEntryACLBlobGetEncodedSize", list_get_encoded_size as usize);
    registry.function("AAEntryACLBlobGetEncodedData", list_get_encoded_data as usize);
}

/// `AAAccessControlEntry` as the app holds it.
#[repr(C)]
#[derive(Clone, Copy)]
struct EntryFields {
    tag: u32,
    permissions: u64,
    flags: u64,
    qualifier_type: u32,
}

#[derive(Clone)]
struct Entry {
    fields: EntryFields,
    qualifier: Vec<u8>,
}

impl Entry {
    /// The entry, if its kinds and bits are known and its size fits where it is written.
    fn new(fields: EntryFields, qualifier: &[u8]) -> Option<Self> {
        let kind_known = matches!(fields.tag, ENTRY_ALLOWS | ENTRY_DENIES);
        let qualifier_known = u8::try_from(fields.qualifier_type).is_ok_and(|kind| QUALIFIER_TYPES.contains(&kind));
        let bits_known = fields.permissions & !PERMISSION_BITS == 0 && fields.flags & !FLAG_BITS == 0;
        u32::try_from(qualifier.len().checked_add(RECORD_HEAD)?).ok()?;
        (kind_known && qualifier_known && bits_known).then(|| Self {
            fields,
            qualifier: qualifier.to_vec(),
        })
    }

    fn encode(&self, output: &mut Vec<u8>) {
        output.extend_from_slice(&((RECORD_HEAD + self.qualifier.len()) as u32).to_le_bytes());
        output.push(if self.fields.tag == ENTRY_ALLOWS {
            STORED_ALLOWS
        } else {
            STORED_DENIES
        });
        output.extend_from_slice(&self.fields.flags.to_le_bytes());
        output.extend_from_slice(&self.fields.permissions.to_le_bytes());
        output.push(self.fields.qualifier_type as u8);
        output.extend_from_slice(&self.qualifier);
    }

    /// The first entry of `bytes` and how many bytes it takes.
    fn decode(bytes: &[u8]) -> Option<(Self, usize)> {
        let size = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
        let record = bytes.get(..size)?;
        let tag = match *record.get(4)? {
            STORED_ALLOWS => ENTRY_ALLOWS,
            STORED_DENIES => ENTRY_DENIES,
            _ => return None,
        };
        let fields = EntryFields {
            tag,
            flags: u64::from_le_bytes(record.get(5..13)?.try_into().ok()?),
            permissions: u64::from_le_bytes(record.get(13..21)?.try_into().ok()?),
            qualifier_type: u32::from(*record.get(21)?),
        };
        Some((Self::new(fields, record.get(RECORD_HEAD..)?)?, size))
    }
}

#[derive(Default)]
struct AccessControlList {
    entries: Vec<Entry>,
    /// The entries as encoded, made again after every change.
    encoded: Vec<u8>,
}

impl AccessControlList {
    fn of(entries: Vec<Entry>) -> Self {
        let mut list = Self {
            entries,
            encoded: Vec::new(),
        };
        list.encode_again();
        list
    }

    fn decode(mut bytes: &[u8]) -> Option<Self> {
        let mut entries = Vec::new();
        while !bytes.is_empty() {
            let (entry, size) = Entry::decode(bytes)?;
            entries.push(entry);
            bytes = bytes.get(size..)?;
        }
        Some(Self::of(entries))
    }

    fn encode_again(&mut self) {
        self.encoded.clear();
        for entry in &self.entries {
            entry.encode(&mut self.encoded);
        }
    }
}

/// The list as the app holds it, or null.
fn boxed(list: Option<AccessControlList>) -> *mut AccessControlList {
    list.map_or(std::ptr::null_mut(), |list| Box::into_raw(Box::new(list)))
}

unsafe extern "C" fn list_create() -> *mut AccessControlList {
    boxed(Some(AccessControlList::default()))
}

unsafe extern "C" fn list_destroy(list: *mut AccessControlList) {
    if !list.is_null() {
        drop(Box::from_raw(list));
    }
}

unsafe extern "C" fn list_create_with_data(data: *const u8, size: usize) -> *mut AccessControlList {
    if size == 0 {
        return list_create();
    }
    if data.is_null() {
        return std::ptr::null_mut();
    }
    boxed(AccessControlList::decode(std::slice::from_raw_parts(data, size)))
}

/// The list of a file that is there, which holds no entries.
unsafe extern "C" fn list_create_with_path(
    directory: *const libc::c_char,
    path: *const libc::c_char,
    _flags: u64,
) -> *mut AccessControlList {
    let found = joined_path(directory, path).filter(|full_path| full_path.symlink_metadata().is_ok());
    boxed(found.map(|_| AccessControlList::default()))
}

/// Succeeds only where there is nothing to put: a list with no entries, or a link.
unsafe extern "C" fn list_apply_to_path(
    list: *const AccessControlList,
    directory: *const libc::c_char,
    path: *const libc::c_char,
    _flags: u64,
) -> i32 {
    let (Some(list), Some(full_path)) = (list.as_ref(), joined_path(directory, path)) else {
        return STATUS_ERROR;
    };
    let Ok(metadata) = full_path.symlink_metadata() else {
        return STATUS_ERROR;
    };
    let nothing_to_put = list.entries.is_empty() || metadata.file_type().is_symlink();
    if nothing_to_put {
        STATUS_OK
    } else {
        STATUS_ERROR
    }
}

unsafe extern "C" fn list_get_entry_count(list: *const AccessControlList) -> u32 {
    list.as_ref().map_or(0, |list| list.entries.len() as u32)
}

unsafe extern "C" fn list_get_entry(
    list: *const AccessControlList,
    index: u32,
    fields: *mut EntryFields,
    capacity: usize,
    qualifier: *mut u8,
    size_out: *mut usize,
) -> i32 {
    let Some(entry) = list.as_ref().and_then(|list| list.entries.get(index as usize)) else {
        return STATUS_ERROR;
    };
    let size = entry.qualifier.len();
    if !size_out.is_null() {
        *size_out = size;
    }
    if fields.is_null() || (capacity > 0 && (qualifier.is_null() || capacity < size)) {
        return STATUS_ERROR;
    }
    fields.write_unaligned(entry.fields);
    if capacity > 0 {
        std::ptr::copy_nonoverlapping(entry.qualifier.as_ptr(), qualifier, size);
    }
    STATUS_OK
}

/// The entry the app's fields and qualifier make.
unsafe fn entry_from(fields: *const EntryFields, qualifier: *const u8, size: usize) -> Option<Entry> {
    if fields.is_null() || (qualifier.is_null() && size > 0) {
        return None;
    }
    let qualifier = if size == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(qualifier, size)
    };
    Entry::new(fields.read_unaligned(), qualifier)
}

unsafe extern "C" fn list_append_entry(
    list: *mut AccessControlList,
    fields: *const EntryFields,
    qualifier: *const u8,
    size: usize,
) -> i32 {
    let (Some(list), Some(entry)) = (list.as_mut(), entry_from(fields, qualifier, size)) else {
        return STATUS_ERROR;
    };
    entry.encode(&mut list.encoded);
    list.entries.push(entry);
    STATUS_OK
}

unsafe extern "C" fn list_set_entry(
    list: *mut AccessControlList,
    index: u32,
    fields: *const EntryFields,
    qualifier: *const u8,
    size: usize,
) -> i32 {
    let (Some(list), Some(entry)) = (list.as_mut(), entry_from(fields, qualifier, size)) else {
        return STATUS_ERROR;
    };
    let Some(slot) = list.entries.get_mut(index as usize) else {
        return STATUS_ERROR;
    };
    *slot = entry;
    list.encode_again();
    STATUS_OK
}

unsafe extern "C" fn list_clear(list: *mut AccessControlList) -> i32 {
    let Some(list) = list.as_mut() else {
        return STATUS_ERROR;
    };
    list.entries.clear();
    list.encode_again();
    STATUS_OK
}

unsafe extern "C" fn list_remove_entry(list: *mut AccessControlList, index: u32) -> i32 {
    match list.as_mut() {
        Some(list) if (index as usize) < list.entries.len() => {
            list.entries.remove(index as usize);
            list.encode_again();
            STATUS_OK
        }
        _ => STATUS_ERROR,
    }
}

unsafe extern "C" fn list_get_encoded_size(list: *const AccessControlList) -> usize {
    list.as_ref().map_or(0, |list| list.encoded.len())
}

unsafe extern "C" fn list_get_encoded_data(list: *const AccessControlList) -> *const u8 {
    // A list that never held an entry has no bytes at all.
    list.as_ref()
        .filter(|list| list.encoded.capacity() > 0)
        .map_or(std::ptr::null(), |list| list.encoded.as_ptr())
}
