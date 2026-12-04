//! In-memory extended attributes, Apple string hash tables, and `dyld` image queries.
//!
//! Used by `super::register` and `super::extra_tests`. Uses `crate::apple_system::io`,
//! `crate::loader::{symbols, try_loaded, varargs}`, and `crate::apple::services::paths`.
//!
//! Main parts, in order: extended attribute storage (`setxattr`/`getxattr`/`removexattr`),
//! Libc string hash tables (`hash_create`/`hash_search`), `dyld` and `NXGetLocalArchInfo`
//! metadata queries, and `register`.

use super::set_errno;
use crate::apple_system::io;
use crate::loader::symbols::{leak, leak_cstr, Registry};
use crate::loader::{try_loaded, varargs};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const APPLE_ENOATTR: i32 = 93;
const XATTR_CREATE: i32 = 2;
const XATTR_REPLACE: i32 = 4;

// Kept for the run in memory: on the phone, app folders don't take them.
static ATTRIBUTES: Mutex<Option<HashMap<(Vec<u8>, Vec<u8>), Vec<u8>>>> = Mutex::new(None);

/// Apple's hash_node: key, data, next. Nodes live as long as their table.
#[repr(C)]
struct HashNode {
    key: usize,
    data: usize,
    next: usize,
}

struct HashTable {
    nodes: Mutex<HashMap<Vec<u8>, Box<HashNode>>>,
}

/// Apple's NXArchInfo: name, cputype, cpusubtype, byte order, description.
#[repr(C)]
struct ArchInfo {
    name: usize,
    cpu_type: i32,
    cpu_subtype: i32,
    byte_order: i32,
    description: usize,
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("setxattr", ios_setxattr as usize);
    registry.function("getxattr", ios_getxattr as usize);
    registry.function("removexattr", ios_removexattr as usize);
    registry.function("hash_create", hash_create as usize);
    registry.function("hash_search", hash_search as usize);
    registry.function("_dyld_image_count", dyld_image_count as usize);
    registry.function("_dyld_get_image_name", dyld_get_image_name as usize);
    registry.function("_dyld_get_image_vmaddr_slide", dyld_get_image_vmaddr_slide as usize);
    registry.function("NXGetLocalArchInfo", nx_get_local_arch_info as usize);
}

// ----- extended attributes -----

/// The file's own identity (device, inode) so different spellings of a path agree.
fn attribute_key(path: *const libc::c_char, name: *const libc::c_char) -> Option<(Vec<u8>, Vec<u8>)> {
    if path.is_null() || name.is_null() {
        set_errno(libc::EINVAL);
        return None;
    }
    let mut status: libc::stat = unsafe { std::mem::zeroed() };
    let host = unsafe { crate::apple::services::paths::host_path_c(path) };
    if unsafe { libc::stat(host.as_ptr(), &mut status) } != 0 {
        return None;
    }
    let file = format!("{}:{}", status.st_dev, status.st_ino).into_bytes();
    Some((file, unsafe { varargs::null_terminated_bytes(name).to_vec() }))
}

extern "C" fn ios_setxattr(
    path: *const libc::c_char,
    name: *const libc::c_char,
    value: *const u8,
    size: usize,
    _position: u32,
    options: i32,
) -> i32 {
    let Some(key) = attribute_key(path, name) else {
        return -1;
    };
    let mut table = ATTRIBUTES.lock().unwrap();
    let table = table.get_or_insert_with(Default::default);
    let exists = table.contains_key(&key);
    if options & XATTR_CREATE != 0 && exists {
        set_errno(libc::EEXIST);
        return -1;
    }
    if options & XATTR_REPLACE != 0 && !exists {
        io::set_apple_errno(APPLE_ENOATTR);
        return -1;
    }
    let bytes = if value.is_null() {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(value, size).to_vec() }
    };
    table.insert(key, bytes);
    0
}

extern "C" fn ios_getxattr(
    path: *const libc::c_char,
    name: *const libc::c_char,
    value: *mut u8,
    size: usize,
    _position: u32,
    _options: i32,
) -> isize {
    let Some(key) = attribute_key(path, name) else {
        return -1;
    };
    let table = ATTRIBUTES.lock().unwrap();
    let Some(bytes) = table.as_ref().and_then(|table| table.get(&key)) else {
        io::set_apple_errno(APPLE_ENOATTR);
        return -1;
    };
    if value.is_null() {
        return bytes.len() as isize;
    }
    if size < bytes.len() {
        set_errno(libc::ERANGE);
        return -1;
    }
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), value, bytes.len()) };
    bytes.len() as isize
}

extern "C" fn ios_removexattr(path: *const libc::c_char, name: *const libc::c_char, _options: i32) -> i32 {
    let Some(key) = attribute_key(path, name) else {
        return -1;
    };
    if ATTRIBUTES
        .lock()
        .unwrap()
        .get_or_insert_with(Default::default)
        .remove(&key)
        .is_none()
    {
        io::set_apple_errno(APPLE_ENOATTR);
        return -1;
    }
    0
}

// ----- Apple's string hash tables (Libc strhash.c: hash_create / hash_search) -----

/// hash_create: an empty table (the size is only a hint for buckets).
pub(super) extern "C" fn hash_create(size: i32) -> usize {
    if size < 0 {
        return 0;
    }
    leak(HashTable {
        nodes: Mutex::new(HashMap::new()),
    })
}

/// hash_search: with no data, finds the key's data (or null). With data, a
/// new key is stored (the key copied) and its node is returned; a known key
/// keeps its data and that is returned, unless a replace function is given,
/// which is called with the old data before the new data goes in (null back).
pub(super) extern "C" fn hash_search(table: usize, key: *const libc::c_char, data: usize, replace: usize) -> usize {
    if table == 0 || key.is_null() {
        return 0;
    }
    let table = unsafe { &*(table as *const HashTable) };
    let key = unsafe { varargs::null_terminated_bytes(key) };
    let mut nodes = table.nodes.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(node) = nodes.get_mut(key) {
        if replace == 0 {
            return node.data;
        }
        let old = node.data;
        node.data = data;
        drop(nodes);
        let replace: extern "C" fn(usize) = unsafe { std::mem::transmute(replace) };
        replace(old);
        return 0;
    }
    if data == 0 {
        return 0;
    }
    let mut copy = key.to_vec();
    copy.push(0);
    let node = Box::new(HashNode {
        key: Box::leak(copy.into_boxed_slice()).as_ptr() as usize,
        data,
        next: 0,
    });
    let address = &*node as *const HashNode as usize;
    nodes.insert(key.to_vec(), node);
    address
}

// ----- dyld: the game is the one image we have -----

extern "C" fn dyld_image_count() -> u32 {
    try_loaded().is_some() as u32
}

extern "C" fn dyld_get_image_name(index: u32) -> usize {
    static NAME: OnceLock<usize> = OnceLock::new();
    if index != 0 || try_loaded().is_none() {
        return 0;
    }
    *NAME.get_or_init(|| leak_cstr(&crate::apple::services::paths::apple_executable_path()))
}

extern "C" fn dyld_get_image_vmaddr_slide(index: u32) -> isize {
    match try_loaded() {
        Some(loaded) if index == 0 => loaded.slide as isize,
        _ => 0,
    }
}

extern "C" fn nx_get_local_arch_info() -> usize {
    static INFO: OnceLock<usize> = OnceLock::new();
    *INFO.get_or_init(|| {
        leak(ArchInfo {
            name: leak_cstr("arm64"),
            cpu_type: 0x0100_000C,
            cpu_subtype: 0,
            byte_order: 1,
            description: leak_cstr("arm64 v8"),
        })
    })
}
