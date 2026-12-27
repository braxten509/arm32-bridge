//! Apple Archive (`AA*` and `AEA*`) C entry points for streams, headers, and encryption.
//!
//! Used by `crate::apple::register` and Swift's `AppleArchive` framework overlay. Uses
//! `crate::apple_system::{io, libc::packing, libc::xz_blocks}`, `crate::apple::core_data::crypto`,
//! `crate::apple::services::paths`, `crate::loader::symbols::Registry`, `aes`, and `p256`.
//!
//! Main parts, in order: submodules, shared Apple Archive constants, path and hash helpers,
//! and `register`.

mod archive_streams;
mod byte_streams;
mod compression_streams;
mod directory_archive;
mod encryption;
mod encryption_crypto;
mod encryption_streams;
mod extraction_targets;
mod headers;
mod metadata;

use crate::apple::core_data::crypto::Hash;
use crate::apple_system::libc::xz_blocks::crc32;
use crate::loader::symbols::Registry;
use std::ffi::{CStr, OsString};
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

pub(super) const STATUS_OK: i32 = 0;
pub(super) const STATUS_ERROR: i32 = -1;

pub(super) const FIELD_TYPE_FLAG: i32 = 0;
pub(super) const FIELD_TYPE_UINT: i32 = 1;
pub(super) const FIELD_TYPE_STRING: i32 = 2;
pub(super) const FIELD_TYPE_HASH: i32 = 3;
pub(super) const FIELD_TYPE_TIMESPEC: i32 = 4;
pub(super) const FIELD_TYPE_BLOB: i32 = 5;

pub(super) const HASH_CRC32: u32 = 1;
pub(super) const HASH_SHA1: u32 = 2;
pub(super) const HASH_SHA256: u32 = 3;
pub(super) const HASH_SHA384: u32 = 4;
pub(super) const HASH_SHA512: u32 = 5;

pub(super) const COMPRESSION_NONE: u32 = 0;
pub(super) const COMPRESSION_LZ4: u32 = 0x100;
pub(super) const COMPRESSION_ZLIB: u32 = 0x205;
pub(super) const COMPRESSION_LZMA: u32 = 0x306;
pub(super) const COMPRESSION_LZBITMAP: u32 = 0x702;
pub(super) const COMPRESSION_LZFSE: u32 = 0x801;
pub(super) const COMPRESSION_LZRAVEN: u32 = 0x900;

pub(super) const FLAG_IGNORE_NOT_PERMITTED: u64 = 1 << 2;

pub(super) const MESSAGE_SEARCH_PRUNE_DIRECTORY: u32 = 1;
pub(super) const MESSAGE_SEARCH_EXCLUDE: u32 = 2;
pub(super) const MESSAGE_SEARCH_FAIL: u32 = 3;
pub(super) const MESSAGE_EXTRACT_BEGIN: u32 = 4;
pub(super) const MESSAGE_EXTRACT_END: u32 = 5;
pub(super) const MESSAGE_EXTRACT_FAIL: u32 = 6;
pub(super) const MESSAGE_EXTRACT_ATTRIBUTES: u32 = 7;
pub(super) const MESSAGE_EXTRACT_EXTENDED_ATTRIBUTES: u32 = 8;
pub(super) const MESSAGE_CONVERT_EXCLUDE: u32 = 10;
pub(super) const MESSAGE_ENCODE_SCANNING: u32 = 11;
pub(super) const MESSAGE_ENCODE_WRITING: u32 = 12;
pub(super) const MESSAGE_DECODE_READING: u32 = 13;
pub(super) const MESSAGE_PROCESS_EXCLUDE: u32 = 14;

pub(super) const MESSAGE_STATUS_OK: i32 = 0;
pub(super) const MESSAGE_STATUS_SKIP: i32 = 1;
pub(super) const MESSAGE_STATUS_CANCEL: i32 = -1;

pub(super) const ENTRY_REGULAR_FILE: u64 = b'F' as u64;
pub(super) const ENTRY_DIRECTORY: u64 = b'D' as u64;
pub(super) const ENTRY_LINK: u64 = b'L' as u64;
pub(super) const ENTRY_FIFO: u64 = b'P' as u64;
pub(super) const ENTRY_CHARACTER_SPECIAL: u64 = b'C' as u64;
pub(super) const ENTRY_BLOCK_SPECIAL: u64 = b'B' as u64;
pub(super) const ENTRY_SOCKET: u64 = b'S' as u64;
pub(super) const ENTRY_METADATA: u64 = b'M' as u64;

/// Registers every `AA*` and `AEA*` C function in the dynamic symbol registry.
pub fn register(registry: &mut Registry) {
    headers::register(registry);
    metadata::register(registry);
    byte_streams::register(registry);
    archive_streams::register(registry);
    encryption::register(registry);
}

/// Packs a three-letter Apple Archive field key into its little-endian `u32` code.
pub(super) const fn pack_field_key(bytes: &[u8; 3]) -> u32 {
    (bytes[0] as u32) | ((bytes[1] as u32) << 8) | ((bytes[2] as u32) << 16)
}

/// Returns the digest byte length for an Apple Archive hash identifier, or `0` if unknown.
pub(super) fn hash_byte_length(hash_function: u32) -> usize {
    match hash_function {
        HASH_CRC32 => 4,
        HASH_SHA1 => 20,
        HASH_SHA256 => 32,
        HASH_SHA384 => 48,
        HASH_SHA512 => 64,
        _ => 0,
    }
}

/// Computes the requested Apple Archive digest over `bytes`.
pub(super) fn compute_hash(hash_function: u32, bytes: &[u8]) -> Option<Vec<u8>> {
    match hash_function {
        HASH_CRC32 => Some(crc32(bytes).to_le_bytes().to_vec()),
        HASH_SHA1 => Some(Hash::Sha1.digest(bytes)),
        HASH_SHA256 => Some(Hash::Sha256.digest(bytes)),
        HASH_SHA384 => Some(Hash::Sha384.digest(bytes)),
        HASH_SHA512 => Some(Hash::Sha512.digest(bytes)),
        _ => None,
    }
}

/// Reads a NUL-terminated C path string and maps any iOS sandbox prefix to a host path.
pub(super) unsafe fn host_path_from_pointer(path: *const libc::c_char) -> Option<PathBuf> {
    if path.is_null() {
        return None;
    }
    let translated = crate::apple::services::paths::host_path_c(path);
    Some(PathBuf::from(OsString::from_vec(translated.into_bytes())))
}

/// Reads a NUL-terminated UTF-8 C string without translating sandbox prefixes.
pub(super) unsafe fn text_from_pointer(pointer: *const libc::c_char) -> Option<String> {
    if pointer.is_null() {
        return None;
    }
    Some(CStr::from_ptr(pointer).to_string_lossy().into_owned())
}

/// Joins `directory` and an optional relative `path` without allowing parent traversal.
pub(super) fn safe_join_relative(directory: &std::path::Path, relative: &str) -> Option<PathBuf> {
    let mut joined = directory.to_path_buf();
    for component in std::path::Path::new(relative).components() {
        match component {
            std::path::Component::Normal(part) => joined.push(part),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir | std::path::Component::RootDir | std::path::Component::Prefix(_) => {
                return None
            }
        }
    }
    Some(joined)
}
