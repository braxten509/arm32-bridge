//! Apple extended-attribute flag encoding and copy-intent rules (`<xattr_flags.h>`).
//!
//! Encodes and strips `#` flag suffixes (`P`, `C`, `N`, `S`) on extended attribute names and
//! decides whether an attribute should be preserved for copy, save, share, and sync intents.
//!
//! Used by `super::register` and `super::extra_tests`. Uses `super::set_errno`,
//! `crate::loader::{symbols::Registry, varargs}`, and host `libc::malloc`.
//!
//! Main parts, in order: Apple flag/intent constants, `register`, pure Rust parsing/formatting
//! helpers, and the five `xattr_*` C entry points.

use std::ffi::c_char;

use super::set_errno;
use crate::loader::symbols::Registry;
use crate::loader::varargs;

const XATTR_FLAG_NO_EXPORT: u64 = 0x0001;
const XATTR_FLAG_CONTENT_DEPENDENT: u64 = 0x0002;
const XATTR_FLAG_NEVER_PRESERVE: u64 = 0x0004;
const XATTR_FLAG_SYNCABLE: u64 = 0x0008;
const XATTR_FLAG_ONLY_BACKUP: u64 = 0x0010;
const XATTR_FLAG_ONLY_SAVING: u64 = 0x0020;

const XATTR_OPERATION_INTENT_COPY: u32 = 1;
const XATTR_OPERATION_INTENT_SAVE: u32 = 2;
const XATTR_OPERATION_INTENT_SHARE: u32 = 3;
const XATTR_OPERATION_INTENT_SYNC: u32 = 4;
const XATTR_OPERATION_INTENT_BACKUP: u32 = 5;

const XATTR_MAXNAMELEN: usize = 127;

/// Order matches `PropertyListMapTable` in Apple's `copyfile/xattr_flags.c`.
const FLAG_LETTERS: [(u64, u8, u8); 6] = [
    (XATTR_FLAG_CONTENT_DEPENDENT, b'C', b'c'),
    (XATTR_FLAG_NO_EXPORT, b'P', b'p'),
    (XATTR_FLAG_NEVER_PRESERVE, b'N', b'n'),
    (XATTR_FLAG_SYNCABLE, b'S', b's'),
    (XATTR_FLAG_ONLY_BACKUP, b'B', b'b'),
    (XATTR_FLAG_ONLY_SAVING, b'X', b'x'),
];

/// Registers the five `<xattr_flags.h>` C entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("xattr_name_with_flags", name_with_flags as usize);
    registry.function("xattr_name_without_flags", name_without_flags as usize);
    registry.function("xattr_flags_from_name", flags_from_name as usize);
    registry.function("xattr_intent_with_flags", intent_with_flags as usize);
    registry.function("xattr_preserve_for_intent", preserve_for_intent as usize);
}

fn split_name_and_suffix(name: &[u8]) -> (&[u8], Option<&[u8]>) {
    match name.iter().rposition(|&byte| byte == b'#') {
        Some(position) => (&name[..position], Some(&name[position + 1..])),
        None => (name, None),
    }
}

/// Default property string from `defaultSandboxedPropertyTable` in Apple's `copyfile/xattr_flags.c`.
fn default_property_list(name: &[u8]) -> Option<&'static [u8]> {
    match name {
        b"com.apple.quarantine" | b"com.apple.ResourceFork" | b"com.apple.FinderInfo" => Some(b"PCS"),
        b"com.apple.TextEncoding" => Some(b"CS"),
        b"com.apple.metadata:kMDItemCollaborationIdentifier"
        | b"com.apple.metadata:kMDItemIsShared"
        | b"com.apple.metadata:kMDItemSharedItemCurrentUserRole"
        | b"com.apple.metadata:kMDItemOwnerName"
        | b"com.apple.metadata:kMDItemFavoriteRank" => Some(b"B"),
        b"com.apple.root.installed" => Some(b"PC"),
        _ if name.starts_with(b"com.apple.metadata:") => Some(b"PS"),
        _ if name.starts_with(b"com.apple.security.") => Some(b"N"),
        _ => None,
    }
}

fn property_list_to_flags(letters: &[u8]) -> u64 {
    let mut flags = 0u64;
    for &letter in letters {
        for (bit, enable, disable) in FLAG_LETTERS {
            if letter == enable {
                flags |= bit;
            } else if letter == disable {
                flags &= !bit;
            }
        }
    }
    flags
}

pub(super) fn parse_flags(name: &[u8]) -> u64 {
    let (_, suffix) = split_name_and_suffix(name);
    let list = suffix.or_else(|| default_property_list(name));
    list.map_or(0, property_list_to_flags)
}

pub(super) fn encode_name_with_flags(name: &[u8], flags: u64) -> Vec<u8> {
    let mut letters = Vec::with_capacity(FLAG_LETTERS.len());
    for (bit, enable, _) in FLAG_LETTERS {
        if flags & bit != 0 {
            letters.push(enable);
        }
    }
    if letters.is_empty() || default_property_list(name).map(property_list_to_flags) == Some(flags) {
        return name.to_vec();
    }
    let mut out = name.to_vec();
    out.push(b'#');
    out.extend_from_slice(&letters);
    out
}

/// Evaluates `intentTable` and default preserve fallback from Apple's `copyfile/xattr_flags.c`.
pub(super) fn should_preserve(intent: u32, flags: u64) -> bool {
    match intent {
        XATTR_OPERATION_INTENT_COPY => {
            flags & (XATTR_FLAG_NEVER_PRESERVE | XATTR_FLAG_ONLY_BACKUP | XATTR_FLAG_ONLY_SAVING) == 0
        }
        XATTR_OPERATION_INTENT_SAVE => {
            flags & (XATTR_FLAG_CONTENT_DEPENDENT | XATTR_FLAG_NEVER_PRESERVE | XATTR_FLAG_ONLY_BACKUP) == 0
        }
        XATTR_OPERATION_INTENT_SHARE => {
            flags & (XATTR_FLAG_NO_EXPORT | XATTR_FLAG_NEVER_PRESERVE | XATTR_FLAG_ONLY_BACKUP | XATTR_FLAG_ONLY_SAVING)
                == 0
        }
        XATTR_OPERATION_INTENT_SYNC => {
            flags & (XATTR_FLAG_SYNCABLE | XATTR_FLAG_NEVER_PRESERVE | XATTR_FLAG_ONLY_BACKUP) == XATTR_FLAG_SYNCABLE
        }
        XATTR_OPERATION_INTENT_BACKUP => flags & XATTR_FLAG_NEVER_PRESERVE == 0,
        _ => flags & XATTR_FLAG_NEVER_PRESERVE == 0,
    }
}

fn allocate_null_terminated(bytes: &[u8]) -> *mut c_char {
    let pointer = unsafe { libc::malloc(bytes.len() + 1) }.cast::<u8>();
    if pointer.is_null() {
        set_errno(libc::ENOMEM);
        return std::ptr::null_mut();
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, bytes.len());
        *pointer.add(bytes.len()) = 0;
    }
    pointer.cast()
}

/// Returns a `malloc`-allocated attribute name with `#` flag letters appended (caller frees).
extern "C" fn name_with_flags(name: *const c_char, flags: u64) -> *mut c_char {
    if name.is_null() {
        set_errno(libc::EINVAL);
        return std::ptr::null_mut();
    }
    let encoded = encode_name_with_flags(unsafe { varargs::null_terminated_bytes(name) }, flags);
    if encoded.len() > XATTR_MAXNAMELEN {
        set_errno(libc::ENAMETOOLONG);
        return std::ptr::null_mut();
    }
    allocate_null_terminated(&encoded)
}

/// Returns a `malloc`-allocated attribute name with any `#` flag suffix removed (caller frees).
extern "C" fn name_without_flags(name: *const c_char) -> *mut c_char {
    if name.is_null() {
        set_errno(libc::EINVAL);
        return std::ptr::null_mut();
    }
    let (base, _) = split_name_and_suffix(unsafe { varargs::null_terminated_bytes(name) });
    allocate_null_terminated(base)
}

/// Extracts the `xattr_flags_t` bitmask encoded in an attribute name.
extern "C" fn flags_from_name(name: *const c_char) -> u64 {
    if name.is_null() {
        return 0;
    }
    parse_flags(unsafe { varargs::null_terminated_bytes(name) })
}

/// Returns `1` if an attribute carrying `flags` should be preserved for `intent`, else `0`.
extern "C" fn intent_with_flags(intent: u32, flags: u64) -> i32 {
    i32::from(should_preserve(intent, flags))
}

/// Returns `1` if the named attribute should be preserved for `intent`, else `0`.
extern "C" fn preserve_for_intent(name: *const c_char, intent: u32) -> i32 {
    if name.is_null() {
        return 0;
    }
    let flags = parse_flags(unsafe { varargs::null_terminated_bytes(name) });
    i32::from(should_preserve(intent, flags))
}
