//! Calls on folders and on names inside an open folder: `unlinkat`, `fstatat`, `scandir`, ...
//!
//! Used by `super::register`. Uses `crate::apple_system::{io, heap, mach, user_accounts}` (paths,
//! Apple's `struct stat` and `dirent`), `crate::apple::services::paths`, `crate::loader::symbols`
//! and the host's `libc`.
//!
//! Main parts, in order: Apple's flag numbers, `register`, calls inside an open folder, owners and
//! rights, reading folders, listing them in order, and making folders.

use std::ffi::{CStr, CString};
use std::mem::size_of;

use libc::c_char;

use crate::apple::services::paths::host_read_path_c;
use crate::apple_system::io::{apple_stat, host_directory, host_place, host_read_place, ios_readdir};
use crate::apple_system::mach::BlockHeader;
use crate::apple_system::{heap, host_errno, set_host_errno, user_accounts};
use crate::loader::symbols::Registry;

const APPLE_AT_SYMLINK_NOFOLLOW: i32 = 0x20;
const APPLE_AT_SYMLINK_FOLLOW: i32 = 0x40;
const APPLE_AT_REMOVEDIR: i32 = 0x80;
/// `renamex_np`: change places with the other file, or fail when there is one.
const APPLE_RENAME_SWAP: u32 = 2;
const APPLE_RENAME_EXCLUSIVE: u32 = 4;
const HOST_RENAME_NO_REPLACE: u32 = 1;
const HOST_RENAME_EXCHANGE: u32 = 2;
/// An owner that stays as it is.
const SAME_OWNER: u32 = u32::MAX;
const PERMISSION_BITS: u32 = 0o7777;
/// Where Apple's `struct dirent` keeps its own length, its name's length, and the name.
const ENTRY_LENGTH_AT: usize = 16;
const ENTRY_NAME_LENGTH_AT: usize = 18;
const ENTRY_NAME_AT: usize = 21;
/// Apple's `PATH_MAX`, the room `getwd` counts on.
const PATH_ROOM: usize = 1024;

type Entry = *const u8;

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "fstatat": status_inside, "mkdirat": make_folder_inside, "unlinkat": remove_inside,
        "renameat": rename_inside, "renamex_np": rename_with, "renameatx_np": rename_inside_with,
        "linkat": link_inside, "symlinkat": symbolic_link_inside, "readlinkat": read_link_inside,
        "fchmodat": change_rights_inside, "fchmod": change_rights_of, "lchmod": change_rights_of_link,
        "lchflags": change_nothing, "chown": change_owner, "lchown": change_owner_of_link, "fchown": change_owner_of,
        "fchownat": change_owner_inside, "umask": libc::umask, "fdopendir": libc::fdopendir, "dirfd": libc::dirfd,
        "rewinddir": libc::rewinddir, "seekdir": libc::seekdir, "telldir": libc::telldir, "fchdir": libc::fchdir,
        "readdir_r": read_entry_into, "scandir": list_folder, "scandir_b": list_folder_with_blocks,
        "alphasort": name_order, "getwd": current_folder, "mkpath_np": make_path, "mkfifo": make_pipe,
        "mkfifoat": make_pipe_inside, "mknod": refuse, "mknodat": refuse, "chroot": refuse, "mount": refuse,
        "unmount": refuse, "undelete": refuse, "unwhiteout": refuse, "setegid": refuse_owner, "seteuid": refuse_owner,
        "setgid": refuse_owner, "setuid": refuse_owner, "setregid": refuse_owners, "setreuid": refuse_owners,
        "setgroups": refuse, "initgroups": refuse,
    );
}

extern "C" fn refuse() -> i32 {
    set_host_errno(libc::EPERM);
    -1
}

extern "C" fn change_nothing() -> i32 {
    0
}

/// `setuid` and its kin: the number the app already has is fine, any other is not.
extern "C" fn refuse_owner(wanted: u32) -> i32 {
    if wanted == user_accounts::apple_user_id(unsafe { libc::getuid() }) {
        0
    } else {
        refuse()
    }
}

extern "C" fn refuse_owners(real: u32, effective: u32) -> i32 {
    for wanted in [real, effective] {
        if wanted != SAME_OWNER && refuse_owner(wanted) != 0 {
            return -1;
        }
    }
    0
}

// ----- Names inside an open folder -----

/// The host's folder number and path for a name, or an error for no name at all.
unsafe fn place(folder: i32, name: *const c_char) -> Option<(i32, CString)> {
    if name.is_null() {
        set_host_errno(libc::EFAULT);
        return None;
    }
    Some(host_place(host_directory(folder), name))
}

/// The host's folder number and path for a read-only lookup, or an error for no name at all.
unsafe fn read_place(folder: i32, name: *const c_char) -> Option<(i32, CString)> {
    if name.is_null() {
        set_host_errno(libc::EFAULT);
        return None;
    }
    Some(host_read_place(host_directory(folder), name))
}

fn follows(flags: i32) -> i32 {
    if flags & APPLE_AT_SYMLINK_NOFOLLOW != 0 {
        libc::AT_SYMLINK_NOFOLLOW
    } else {
        0
    }
}

unsafe extern "C" fn status_inside(folder: i32, name: *const c_char, out: *mut u8, flags: i32) -> i32 {
    let Some((folder, name)) = read_place(folder, name) else {
        return -1;
    };
    let mut status: libc::stat = std::mem::zeroed();
    let result = libc::fstatat(folder, name.as_ptr(), &mut status, follows(flags));
    if result == 0 {
        apple_stat(&status, out);
    }
    result
}

unsafe extern "C" fn make_folder_inside(folder: i32, name: *const c_char, mode: u32) -> i32 {
    match place(folder, name) {
        Some((folder, name)) => libc::mkdirat(folder, name.as_ptr(), (mode & PERMISSION_BITS) as libc::mode_t),
        None => -1,
    }
}

pub unsafe extern "C" fn make_pipe_inside(folder: i32, name: *const c_char, mode: u32) -> i32 {
    match place(folder, name) {
        Some((folder, name)) => {
            let mode = libc::S_IFIFO | (mode & PERMISSION_BITS) as libc::mode_t;
            libc::mknodat(folder, name.as_ptr(), mode, 0)
        }
        None => -1,
    }
}

pub unsafe extern "C" fn make_pipe(name: *const c_char, mode: u32) -> i32 {
    make_pipe_inside(crate::apple_system::io::APPLE_CURRENT_DIRECTORY, name, mode)
}

unsafe extern "C" fn remove_inside(folder: i32, name: *const c_char, flags: i32) -> i32 {
    let kind = if flags & APPLE_AT_REMOVEDIR != 0 {
        libc::AT_REMOVEDIR
    } else {
        0
    };
    match place(folder, name) {
        Some((folder, name)) => libc::unlinkat(folder, name.as_ptr(), kind),
        None => -1,
    }
}

unsafe extern "C" fn rename_inside(from: i32, old: *const c_char, to: i32, new: *const c_char) -> i32 {
    let (Some((from, old)), Some((to, new))) = (place(from, old), place(to, new)) else {
        return -1;
    };
    libc::renameat(from, old.as_ptr(), to, new.as_ptr())
}

unsafe extern "C" fn rename_with(old: *const c_char, new: *const c_char, flags: u32) -> i32 {
    let here = crate::apple_system::io::APPLE_CURRENT_DIRECTORY;
    rename_inside_with(here, old, here, new, flags)
}

unsafe extern "C" fn rename_inside_with(from: i32, old: *const c_char, to: i32, new: *const c_char, flags: u32) -> i32 {
    let host_flags = match flags & (APPLE_RENAME_SWAP | APPLE_RENAME_EXCLUSIVE) {
        0 => return rename_inside(from, old, to, new),
        APPLE_RENAME_SWAP => HOST_RENAME_EXCHANGE,
        APPLE_RENAME_EXCLUSIVE => HOST_RENAME_NO_REPLACE,
        _ => {
            set_host_errno(libc::EINVAL);
            return -1;
        }
    };
    let (Some((from, old)), Some((to, new))) = (place(from, old), place(to, new)) else {
        return -1;
    };
    libc::syscall(libc::SYS_renameat2, from, old.as_ptr(), to, new.as_ptr(), host_flags) as i32
}

unsafe extern "C" fn link_inside(from: i32, old: *const c_char, to: i32, new: *const c_char, flags: i32) -> i32 {
    let follow = if flags & APPLE_AT_SYMLINK_FOLLOW != 0 {
        libc::AT_SYMLINK_FOLLOW
    } else {
        0
    };
    let (Some((from, old)), Some((to, new))) = (place(from, old), place(to, new)) else {
        return -1;
    };
    libc::linkat(from, old.as_ptr(), to, new.as_ptr(), follow)
}

unsafe extern "C" fn symbolic_link_inside(target: *const c_char, folder: i32, name: *const c_char) -> i32 {
    match place(folder, name) {
        Some((folder, name)) => libc::symlinkat(target, folder, name.as_ptr()),
        None => -1,
    }
}

unsafe extern "C" fn read_link_inside(folder: i32, name: *const c_char, out: *mut c_char, room: usize) -> isize {
    match read_place(folder, name) {
        Some((folder, name)) => libc::readlinkat(folder, name.as_ptr(), out, room),
        None => -1,
    }
}

// ----- Rights and owners -----

/// `fchmodat`: the rights of a link itself mean nothing on the host, so they are left alone.
unsafe extern "C" fn change_rights_inside(folder: i32, name: *const c_char, mode: u32, flags: i32) -> i32 {
    let Some((folder, name)) = place(folder, name) else {
        return -1;
    };
    if flags & APPLE_AT_SYMLINK_NOFOLLOW != 0 {
        let mut status: libc::stat = std::mem::zeroed();
        if libc::fstatat(folder, name.as_ptr(), &mut status, libc::AT_SYMLINK_NOFOLLOW) != 0 {
            return -1;
        }
        if status.st_mode & libc::S_IFMT == libc::S_IFLNK {
            return 0;
        }
    }
    libc::fchmodat(folder, name.as_ptr(), (mode & PERMISSION_BITS) as libc::mode_t, 0)
}

unsafe extern "C" fn change_rights_of_link(name: *const c_char, mode: u32) -> i32 {
    let here = crate::apple_system::io::APPLE_CURRENT_DIRECTORY;
    change_rights_inside(here, name, mode, APPLE_AT_SYMLINK_NOFOLLOW)
}

unsafe extern "C" fn change_rights_of(descriptor: i32, mode: u32) -> i32 {
    libc::fchmod(descriptor, (mode & PERMISSION_BITS) as libc::mode_t)
}

/// `chown`: an app may only give a file to the owner it already has.
unsafe extern "C" fn change_owner(name: *const c_char, user: u32, group: u32) -> i32 {
    let here = crate::apple_system::io::APPLE_CURRENT_DIRECTORY;
    change_owner_inside(here, name, user, group, 0)
}

unsafe extern "C" fn change_owner_of_link(name: *const c_char, user: u32, group: u32) -> i32 {
    let here = crate::apple_system::io::APPLE_CURRENT_DIRECTORY;
    change_owner_inside(here, name, user, group, APPLE_AT_SYMLINK_NOFOLLOW)
}

unsafe extern "C" fn change_owner_inside(folder: i32, name: *const c_char, user: u32, group: u32, flags: i32) -> i32 {
    let Some((folder, name)) = place(folder, name) else {
        return -1;
    };
    let mut status: libc::stat = std::mem::zeroed();
    if libc::fstatat(folder, name.as_ptr(), &mut status, follows(flags)) != 0 {
        return -1;
    }
    refuse_owners(user, group)
}

unsafe extern "C" fn change_owner_of(descriptor: i32, user: u32, group: u32) -> i32 {
    let mut status: libc::stat = std::mem::zeroed();
    if libc::fstat(descriptor, &mut status) != 0 {
        return -1;
    }
    refuse_owners(user, group)
}

// ----- Reading folders -----

/// The bytes of a `struct dirent` that mean something: up to its name's final zero.
unsafe fn entry_bytes<'entry>(entry: Entry) -> &'entry [u8] {
    let name_length = usize::from(*(entry.add(ENTRY_NAME_LENGTH_AT) as *const u16));
    std::slice::from_raw_parts(entry, ENTRY_NAME_AT + name_length + 1)
}

/// `readdir_r`: 0 with a null result at the end, or an error number.
unsafe extern "C" fn read_entry_into(folder: *mut libc::DIR, entry: *mut u8, result: *mut *mut u8) -> i32 {
    set_host_errno(0);
    let next = ios_readdir(folder);
    *result = std::ptr::null_mut();
    if next.is_null() {
        return crate::apple_system::io::apple_errno(*host_errno());
    }
    let bytes = entry_bytes(next);
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), entry, bytes.len());
    *result = entry;
    0
}

/// `scandir`: every entry the game picks, each in memory of its own, in the game's order.
unsafe fn scan(
    path: *const c_char,
    out: *mut *mut Entry,
    mut wanted: impl FnMut(Entry) -> bool,
    order: Option<&dyn Fn(&Entry, &Entry) -> i32>,
) -> i32 {
    let folder = libc::opendir(host_read_path_c(path).as_ptr());
    if folder.is_null() {
        return -1;
    }
    let mut entries: Vec<Entry> = Vec::new();
    loop {
        let entry = ios_readdir(folder);
        if entry.is_null() {
            break;
        }
        if !wanted(entry) {
            continue;
        }
        let bytes = entry_bytes(entry);
        let room = bytes.len().next_multiple_of(8);
        let copy: *mut u8 = heap::calloc(1, room).cast();
        if copy.is_null() {
            break;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), copy, bytes.len());
        *(copy.add(ENTRY_LENGTH_AT) as *mut u16) = room as u16;
        entries.push(copy);
    }
    libc::closedir(folder);
    if let Some(order) = order {
        entries.sort_by(|first, second| order(first, second).cmp(&0));
    }
    let list: *mut Entry = heap::malloc(entries.len().max(1) * size_of::<Entry>()).cast();
    if list.is_null() {
        set_host_errno(libc::ENOMEM);
        return -1;
    }
    std::ptr::copy_nonoverlapping(entries.as_ptr(), list, entries.len());
    *out = list;
    entries.len() as i32
}

unsafe extern "C" fn list_folder(
    path: *const c_char,
    out: *mut *mut Entry,
    wanted: Option<unsafe extern "C" fn(Entry) -> i32>,
    order: Option<unsafe extern "C" fn(*const Entry, *const Entry) -> i32>,
) -> i32 {
    let wanted = |entry| wanted.is_none_or(|wanted| wanted(entry) != 0);
    match order {
        Some(order) => scan(path, out, wanted, Some(&|first, second| order(first, second))),
        None => scan(path, out, wanted, None),
    }
}

unsafe extern "C" fn list_folder_with_blocks(
    path: *const c_char,
    out: *mut *mut Entry,
    wanted: *const BlockHeader,
    order: *const BlockHeader,
) -> i32 {
    type Wanted = extern "C" fn(*const BlockHeader, Entry) -> i32;
    type Order = extern "C" fn(*const BlockHeader, *const Entry, *const Entry) -> i32;
    let wanted = |entry| {
        wanted.is_null() || {
            let ask: Wanted = std::mem::transmute((*wanted).invoke);
            ask(wanted, entry) != 0
        }
    };
    if order.is_null() {
        return scan(path, out, wanted, None);
    }
    let compare: Order = std::mem::transmute((*order).invoke);
    scan(path, out, wanted, Some(&|first, second| compare(order, first, second)))
}

unsafe extern "C" fn name_order(first: *const Entry, second: *const Entry) -> i32 {
    libc::strcmp((*first).add(ENTRY_NAME_AT).cast(), (*second).add(ENTRY_NAME_AT).cast())
}

// ----- The current folder, and making a whole path -----

unsafe extern "C" fn current_folder(out: *mut c_char) -> *mut c_char {
    libc::getcwd(out, PATH_ROOM)
}

/// `mkpath_np`: makes the folder and those above it. The answer itself is the error number.
unsafe extern "C" fn make_path(path: *const c_char, mode: u32) -> i32 {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::DirBuilderExt;
    let host = crate::apple::services::paths::host_path_c(path);
    let folder = std::path::Path::new(std::ffi::OsStr::from_bytes(CStr::to_bytes(&host)));
    if folder.is_dir() {
        return crate::apple_system::io::apple_errno(libc::EEXIST);
    }
    let made = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(mode & PERMISSION_BITS)
        .create(folder);
    match made {
        Ok(()) => 0,
        Err(error) => crate::apple_system::io::apple_errno(error.raw_os_error().unwrap_or(libc::EIO)),
    }
}
