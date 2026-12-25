//! In-memory extended attributes, Apple string hash tables, and processor descriptions.
//!
//! Used by `super::register` and `super::extra_tests`. Uses `crate::apple_system::io`,
//! `crate::loader::{symbols, varargs}`, and `crate::apple::services::paths`.
//!
//! Main parts, in order: extended attribute storage (`setxattr`/`getxattr`/`removexattr`),
//! Libc string hash tables (`hash_create`/`hash_search`), and the `NXArchInfo` queries.

use super::set_errno;
use crate::apple_system::io;
use crate::loader::symbols::{leak, leak_cstr, Registry};
use crate::loader::varargs;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const APPLE_ENOATTR: i32 = 93;
const CPU_ARM: i32 = 12;
const CPU_ARM64: i32 = 0x0100_000C;
const CPU_ARM64_32: i32 = 0x0200_000C;
const CPU_X86: i32 = 7;
const CPU_X86_64: i32 = 0x0100_0007;
const ANY_SUBTYPE: i32 = -1;
/// The low bits name the kind; the top byte holds capabilities.
const SUBTYPE_MASK: i32 = 0x00FF_FFFF;
const LITTLE_ENDIAN_ORDER: i32 = 1;
/// (name, processor type, kind, description).
const KNOWN_ARCHITECTURES: &[(&str, i32, i32, &str)] = &[
    ("arm64", CPU_ARM64, 0, "ARM64"),
    ("arm64v8", CPU_ARM64, 1, "ARM64 v8"),
    ("arm64e", CPU_ARM64, 2, "ARM64E"),
    ("arm64_32", CPU_ARM64_32, 1, "arm64_32"),
    ("arm", CPU_ARM, 0, "arm"),
    ("armv4t", CPU_ARM, 5, "arm v4t"),
    ("armv5", CPU_ARM, 7, "arm v5"),
    ("xscale", CPU_ARM, 8, "arm xscale"),
    ("armv6", CPU_ARM, 6, "arm v6"),
    ("armv6m", CPU_ARM, 14, "arm v6m"),
    ("armv7", CPU_ARM, 9, "arm v7"),
    ("armv7f", CPU_ARM, 10, "arm v7f"),
    ("armv7s", CPU_ARM, 11, "arm v7s"),
    ("armv7k", CPU_ARM, 12, "arm v7k"),
    ("armv7m", CPU_ARM, 15, "arm v7m"),
    ("armv7em", CPU_ARM, 16, "arm v7em"),
    ("armv8", CPU_ARM, 13, "arm v8"),
    ("i386", CPU_X86, 3, "Intel 80x86"),
    ("x86_64", CPU_X86_64, 3, "Intel x86-64"),
    ("x86_64h", CPU_X86_64, 8, "Intel x86-64h Haswell"),
];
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
    registry.function("fsetxattr", set_open_attribute as usize);
    registry.function("fgetxattr", get_open_attribute as usize);
    registry.function("fremovexattr", remove_open_attribute as usize);
    registry.function("listxattr", list_attributes as usize);
    registry.function("flistxattr", list_open_attributes as usize);
    registry.function("hash_create", hash_create as usize);
    registry.function("hash_search", hash_search as usize);
    registry.function("NXGetLocalArchInfo", nx_get_local_arch_info as usize);
    registry.function("NXGetArchInfoFromCpuType", nx_get_arch_info_from_cpu_type as usize);
}

// ----- extended attributes -----

/// The file's own identity (device, inode) so different spellings of a path agree.
fn attribute_key(path: *const libc::c_char, name: *const libc::c_char) -> Option<(Vec<u8>, Vec<u8>)> {
    if name.is_null() {
        set_errno(libc::EINVAL);
        return None;
    }
    Some((file_at(path)?, unsafe { varargs::null_terminated_bytes(name).to_vec() }))
}

fn open_attribute_key(descriptor: i32, name: *const libc::c_char) -> Option<(Vec<u8>, Vec<u8>)> {
    if name.is_null() {
        set_errno(libc::EINVAL);
        return None;
    }
    Some((open_file(descriptor)?, unsafe {
        varargs::null_terminated_bytes(name).to_vec()
    }))
}

/// The identity of the file at a path.
fn file_at(path: *const libc::c_char) -> Option<Vec<u8>> {
    if path.is_null() {
        set_errno(libc::EINVAL);
        return None;
    }
    let mut status: libc::stat = unsafe { std::mem::zeroed() };
    let host = unsafe { crate::apple::services::paths::host_path_c(path) };
    if unsafe { libc::stat(host.as_ptr(), &mut status) } != 0 {
        return None;
    }
    Some(identity(&status))
}

/// The identity of an open file.
fn open_file(descriptor: i32) -> Option<Vec<u8>> {
    let mut status: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(descriptor, &mut status) } != 0 {
        return None;
    }
    Some(identity(&status))
}

fn identity(status: &libc::stat) -> Vec<u8> {
    format!("{}:{}", status.st_dev, status.st_ino).into_bytes()
}

extern "C" fn ios_setxattr(
    path: *const libc::c_char,
    name: *const libc::c_char,
    value: *const u8,
    size: usize,
    _position: u32,
    options: i32,
) -> i32 {
    set_attribute(attribute_key(path, name), value, size, options)
}

extern "C" fn set_open_attribute(
    descriptor: i32,
    name: *const libc::c_char,
    value: *const u8,
    size: usize,
    _position: u32,
    options: i32,
) -> i32 {
    set_attribute(open_attribute_key(descriptor, name), value, size, options)
}

fn set_attribute(key: Option<(Vec<u8>, Vec<u8>)>, value: *const u8, size: usize, options: i32) -> i32 {
    let Some(key) = key else {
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
    get_attribute(attribute_key(path, name), value, size)
}

extern "C" fn get_open_attribute(
    descriptor: i32,
    name: *const libc::c_char,
    value: *mut u8,
    size: usize,
    _position: u32,
    _options: i32,
) -> isize {
    get_attribute(open_attribute_key(descriptor, name), value, size)
}

fn get_attribute(key: Option<(Vec<u8>, Vec<u8>)>, value: *mut u8, size: usize) -> isize {
    let Some(key) = key else {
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
    remove_attribute(attribute_key(path, name))
}

extern "C" fn remove_open_attribute(descriptor: i32, name: *const libc::c_char, _options: i32) -> i32 {
    remove_attribute(open_attribute_key(descriptor, name))
}

extern "C" fn list_attributes(path: *const libc::c_char, out: *mut u8, room: usize, _options: i32) -> isize {
    attribute_names(file_at(path), out, room)
}

extern "C" fn list_open_attributes(descriptor: i32, out: *mut u8, room: usize, _options: i32) -> isize {
    attribute_names(open_file(descriptor), out, room)
}

/// Every attribute's name with a zero after it; only the length when there is nowhere to put them.
fn attribute_names(file: Option<Vec<u8>>, out: *mut u8, room: usize) -> isize {
    let Some(file) = file else {
        return -1;
    };
    let table = ATTRIBUTES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut names: Vec<&[u8]> = table
        .iter()
        .flat_map(|table| table.keys())
        .filter(|(owner, _)| *owner == file)
        .map(|(_, name)| name.as_slice())
        .collect();
    names.sort_unstable();
    let list: Vec<u8> = names.iter().flat_map(|name| [name, &b"\0"[..]].concat()).collect();
    if out.is_null() {
        return list.len() as isize;
    }
    if room < list.len() {
        set_errno(libc::ERANGE);
        return -1;
    }
    unsafe { std::ptr::copy_nonoverlapping(list.as_ptr(), out, list.len()) };
    list.len() as isize
}

fn remove_attribute(key: Option<(Vec<u8>, Vec<u8>)>) -> i32 {
    let Some(key) = key else {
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

// ----- architectures (Apple's arch.c table) -----

/// NXGetArchInfoFromCpuType: the entry for a processor type and kind, or null. A kind of
/// -1 asks for the family's first entry.
extern "C" fn nx_get_arch_info_from_cpu_type(cpu_type: i32, cpu_subtype: i32) -> usize {
    static TABLE: OnceLock<Vec<ArchInfo>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        KNOWN_ARCHITECTURES
            .iter()
            .map(|&(name, cpu_type, cpu_subtype, description)| ArchInfo {
                name: leak_cstr(name),
                cpu_type,
                cpu_subtype,
                byte_order: LITTLE_ENDIAN_ORDER,
                description: leak_cstr(description),
            })
            .collect()
    });
    table
        .iter()
        .find(|entry| {
            entry.cpu_type == cpu_type
                && (cpu_subtype == ANY_SUBTYPE || entry.cpu_subtype & SUBTYPE_MASK == cpu_subtype & SUBTYPE_MASK)
        })
        .map_or(0, |entry| entry as *const ArchInfo as usize)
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
