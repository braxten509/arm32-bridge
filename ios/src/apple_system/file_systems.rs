//! `statfs` and `fstatfs`: facts about the file system a path or open file is on, in Apple's layout.
//!
//! Used by `super::register`. Uses `crate::apple::services::paths`,
//! `crate::loader::symbols`, host `libc`, and `/proc/self/mountinfo`.
//!
//! The sizes and counts are the phone's real ones. The type is HFS+, as on the
//! iOS version the rest of the layer reports.
//!
//! Main parts, in order: Apple's flag numbers, the `AppleStatfs` layout, `register`,
//! the C entry points, and mount lookup helpers.

use std::ffi::{CStr, CString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

use crate::loader::symbols::Registry;

/// Linux `statvfs` flags and the Apple mount flags that mean the same.
const MOUNT_FLAGS: [(u64, u32); 5] = [
    (0x1, 0x1),  // read only
    (0x10, 0x2), // synchronous
    (0x8, 0x4),  // no programs run from it
    (0x2, 0x8),  // no set-user-ID
    (0x4, 0x10), // no device files
];
const APPLE_MOUNT_LOCAL: u32 = 0x1000;
const APPLE_MOUNT_JOURNALED: u32 = 0x80_0000;
/// The number Apple's HFS+ file system type has.
const APPLE_HFS_TYPE: u32 = 17;
const APPLE_HFS_NAME: &[u8] = b"hfs";
const TYPE_NAME_BYTES: usize = 16;
const PATH_BYTES: usize = 1024;
/// Where a `/proc/self/mountinfo` line keeps the folder.
const MOUNT_FOLDER_FIELD: usize = 4;
const ESCAPE_DIGITS: usize = 3;

/// Apple's `struct statfs` (the 64-bit file number form, the only one on arm64).
#[repr(C)]
struct AppleStatfs {
    block_size: u32,
    transfer_size: i32,
    blocks: u64,
    free_blocks: u64,
    available_blocks: u64,
    files: u64,
    free_files: u64,
    identifier: [i32; 2],
    owner: u32,
    kind: u32,
    flags: u32,
    subtype: u32,
    kind_name: [u8; TYPE_NAME_BYTES],
    mounted_on: [u8; PATH_BYTES],
    mounted_from: [u8; PATH_BYTES],
    extended_flags: u32,
    reserved: [u32; 7],
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("statfs", ios_statfs as usize);
    registry.function("fstatfs", ios_fstatfs as usize);
}

extern "C" fn ios_statfs(path: *const libc::c_char, out: *mut AppleStatfs) -> i32 {
    if path.is_null() || out.is_null() {
        unsafe { *super::host_errno() = libc::EFAULT };
        return -1;
    }
    let path = unsafe { crate::apple::services::paths::host_path_c(path) };
    let mut host: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut host) } != 0 {
        return -1;
    }
    unsafe { out.write(apple_answer(&host, &path)) };
    0
}

/// `fstatfs`: the same for the file system an open file is on (pipes and sockets have none).
extern "C" fn ios_fstatfs(descriptor: i32, out: *mut AppleStatfs) -> i32 {
    if out.is_null() {
        unsafe { *super::host_errno() = libc::EFAULT };
        return -1;
    }
    let mut file: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(descriptor, &mut file) } != 0 {
        return -1;
    }
    if matches!(file.st_mode & libc::S_IFMT, libc::S_IFSOCK | libc::S_IFIFO) {
        unsafe { *super::host_errno() = libc::EINVAL };
        return -1;
    }
    let mut host: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstatvfs(descriptor, &mut host) } != 0 {
        return -1;
    }
    let path = std::fs::read_link(format!("/proc/self/fd/{descriptor}"))
        .ok()
        .and_then(|path| CString::new(path.into_os_string().into_vec()).ok())
        .unwrap_or_default();
    unsafe { out.write(apple_answer(&host, &path)) };
    0
}

/// Apple's description of the file system `path` is on, from the system's figures.
fn apple_answer(host: &libc::statvfs, path: &CStr) -> AppleStatfs {
    let mut flags = APPLE_MOUNT_LOCAL | APPLE_MOUNT_JOURNALED;
    for (host_flag, apple_flag) in MOUNT_FLAGS {
        if host.f_flag as u64 & host_flag != 0 {
            flags |= apple_flag;
        }
    }
    let identifier = host.f_fsid as u64;
    // Linux counts blocks in fragment units; Apple's block size is that unit.
    let block_size = if host.f_frsize != 0 {
        host.f_frsize
    } else {
        host.f_bsize
    };
    let mut answer = AppleStatfs {
        block_size: block_size as u32,
        transfer_size: host.f_bsize as i32,
        blocks: host.f_blocks as u64,
        free_blocks: host.f_bfree as u64,
        available_blocks: host.f_bavail as u64,
        files: host.f_files as u64,
        free_files: host.f_ffree as u64,
        identifier: [identifier as i32, (identifier >> 32) as i32],
        owner: 0,
        kind: APPLE_HFS_TYPE,
        flags,
        subtype: 0,
        kind_name: [0; TYPE_NAME_BYTES],
        mounted_on: [0; PATH_BYTES],
        mounted_from: [0; PATH_BYTES],
        extended_flags: 0,
        reserved: [0; 7],
    };
    put_text(&mut answer.kind_name, APPLE_HFS_NAME);
    let (folder, device) = mount_of(path);
    put_text(&mut answer.mounted_on, &folder);
    put_text(&mut answer.mounted_from, &device);
    answer
}

/// Copies `text` into a zeroed field, always leaving its ending zero.
fn put_text(field: &mut [u8], text: &[u8]) {
    let length = text.len().min(field.len() - 1);
    field[..length].copy_from_slice(&text[..length]);
}

/// The mount `path` is on: its folder and what is mounted there.
///
/// That is the mount with the longest folder holding the path; of two on the same folder, the
/// later one hides the earlier.
fn mount_of(path: &CStr) -> (Vec<u8>, Vec<u8>) {
    let path = Path::new(std::ffi::OsStr::from_bytes(path.to_bytes()));
    let full = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let table = std::fs::read("/proc/self/mountinfo").unwrap_or_default();
    table
        .split(|&byte| byte == b'\n')
        .filter_map(mount_line)
        .filter(|(folder, _)| full.starts_with(Path::new(std::ffi::OsStr::from_bytes(folder))))
        .max_by_key(|(folder, _)| folder.len())
        .unwrap_or_else(|| (b"/".to_vec(), Vec::new()))
}

/// The folder and the device of one `/proc/self/mountinfo` line.
fn mount_line(line: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let fields: Vec<&[u8]> = line.split(|&byte| byte == b' ').collect();
    let folder = fields.get(MOUNT_FOLDER_FIELD)?;
    // The optional fields end with a lone "-"; the type and the device follow it.
    let end = fields.iter().position(|field| *field == b"-")?;
    Some((unescaped(folder), unescaped(fields.get(end + 2)?)))
}

/// Undoes the table's `\040` form of spaces, tabs, line ends and backslashes.
fn unescaped(text: &[u8]) -> Vec<u8> {
    let mut plain = Vec::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let code = (text[index] == b'\\')
            .then(|| text.get(index + 1..index + 1 + ESCAPE_DIGITS))
            .flatten()
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 8).ok());
        plain.push(code.unwrap_or(text[index]));
        index += if code.is_some() { 1 + ESCAPE_DIGITS } else { 1 };
    }
    plain
}
