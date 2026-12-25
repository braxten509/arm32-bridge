//! `nftw`: calls a game's function for every file and folder under a path, as Apple's Libc does.
//!
//! Used by `super::register` and `super::tree_reader`. Uses `crate::apple_system::io` (Apple's `struct stat`),
//! `crate::apple::services::paths`, `crate::loader::symbols`, and host `libc`.
//!
//! Follows Apple's `nftw.c`: the start must be a folder (a link to one is followed, even in a
//! physical walk), a folder that can't be read is reported once as unreadable, and a walk kept to
//! one device leaves out what is on others. A folder met again below itself is reported but not
//! entered; a link that only leads to itself ends the walk with `ELOOP`.
//!
//! Main parts, in order: Apple's numbers, the `Walk` state, `register`, the entry point, the
//! walk itself, the call into the game, and path helpers.

use std::ffi::CString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};

use crate::apple::services::paths;
use crate::apple_system::io::{apple_stat, APPLE_STAT_BYTES};
use crate::apple_system::set_host_errno;
use crate::loader::symbols::Registry;

/// Apple's `OPEN_MAX`, the most descriptors a caller may offer.
const APPLE_MOST_DESCRIPTORS: i32 = 10240;

const APPLE_PHYSICAL: i32 = 0x01;
const APPLE_ONE_DEVICE: i32 = 0x02;
const APPLE_DEPTH_FIRST: i32 = 0x04;
const APPLE_CHANGE_FOLDER: i32 = 0x08;

const APPLE_IS_FILE: i32 = 0;
pub(super) const APPLE_IS_FOLDER: i32 = 1;
const APPLE_UNREADABLE_FOLDER: i32 = 2;
const APPLE_FOLDER_AFTER: i32 = 3;
pub(super) const APPLE_NO_STATUS: i32 = 4;
pub(super) const APPLE_LINK: i32 = 5;
pub(super) const APPLE_BROKEN_LINK: i32 = 6;

/// The game's function: path, `struct stat`, kind, and `struct FTW`.
type Visitor = extern "C" fn(*const libc::c_char, *const u8, i32, *const Position) -> i32;

type PlainVisitor = extern "C" fn(*const libc::c_char, *const u8, i32) -> i32;

/// Apple's `struct FTW`: where the name starts in the path, and how deep it is.
#[repr(C)]
struct Position {
    base: i32,
    level: i32,
}

/// What one path is, and its status when it has one.
pub(super) struct Found {
    pub(super) kind: i32,
    pub(super) status: libc::stat,
    /// A link that only ever leads back to itself.
    endless: bool,
}

struct Walk {
    visitor: Visitor,
    flags: i32,
    /// The device of the starting path, for walks that stay on one.
    device: u64,
    /// The folder the walk started in, open, when the game asks to change folders.
    start_folder: i32,
    /// The (device, file number) of every folder above the current one.
    parents: Vec<(u64, u64)>,
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("nftw", ios_nftw as usize);
    registry.function("ftw", ios_ftw as usize);
}

/// `ftw`: the older form of `nftw`, whose function isn't told where in the tree it is.
unsafe extern "C" fn ios_ftw(path: *const libc::c_char, visitor: Option<PlainVisitor>, descriptors: i32) -> i32 {
    thread_local! {
        static VISITOR: std::cell::Cell<Option<PlainVisitor>> = const { std::cell::Cell::new(None) };
    }
    extern "C" fn visit(path: *const libc::c_char, status: *const u8, kind: i32, _: *const Position) -> i32 {
        VISITOR.get().map_or(0, |visitor| visitor(path, status, kind))
    }
    let before = VISITOR.replace(visitor);
    let result = ios_nftw(path, visitor.map(|_| visit as Visitor), descriptors, 0);
    VISITOR.set(before);
    result
}

unsafe extern "C" fn ios_nftw(
    path: *const libc::c_char,
    visitor: Option<Visitor>,
    descriptors: i32,
    flags: i32,
) -> i32 {
    // Folders are listed whole and closed again, so any count of descriptors is enough.
    let Some(visitor) = visitor else {
        set_host_errno(libc::EINVAL);
        return -1;
    };
    if path.is_null() || !(1..=APPLE_MOST_DESCRIPTORS).contains(&descriptors) {
        set_host_errno(libc::EINVAL);
        return -1;
    }
    let path = std::ffi::CStr::from_ptr(path).to_bytes().to_vec();
    let entry = examine(&path, true);
    if entry.kind == APPLE_NO_STATUS || entry.kind == APPLE_BROKEN_LINK {
        // examine left the reason in errno.
        return -1;
    }
    if entry.kind != APPLE_IS_FOLDER {
        set_host_errno(libc::ENOTDIR);
        return -1;
    }
    let mut walk = Walk {
        visitor,
        flags,
        device: entry.status.st_dev as u64,
        start_folder: -1,
        parents: Vec::new(),
    };
    if flags & APPLE_CHANGE_FOLDER != 0 {
        walk.start_folder = libc::open(c".".as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC);
        if walk.start_folder < 0 {
            return -1;
        }
    }
    let base = root_name_start(&path);
    let result = match walk.visit(&path, &entry, base, 0) {
        Ok(()) => 0,
        Err(code) => code,
    };
    if walk.start_folder >= 0 {
        libc::close(walk.start_folder);
    }
    result
}

impl Walk {
    /// Reports `path` and, for a folder, all under it. `Err` stops the walk with that result.
    unsafe fn visit(&mut self, path: &[u8], entry: &Found, base: usize, level: i32) -> Result<(), i32> {
        let position = Position {
            base: base as i32,
            level,
        };
        if entry.endless {
            set_host_errno(libc::ELOOP);
            return Err(-1);
        }
        let identity = (entry.status.st_dev as u64, entry.status.st_ino as u64);
        let elsewhere = self.flags & APPLE_ONE_DEVICE != 0 && identity.0 != self.device;
        if elsewhere && matches!(entry.kind, APPLE_IS_FILE | APPLE_IS_FOLDER) {
            return Ok(());
        }
        if entry.kind != APPLE_IS_FOLDER {
            return self.report(path, entry, entry.kind, &position);
        }
        let after = self.flags & APPLE_DEPTH_FIRST != 0;
        if self.parents.contains(&identity) {
            if self.flags & APPLE_PHYSICAL != 0 {
                set_host_errno(libc::ELOOP);
                return Err(-1);
            }
            return if after {
                Ok(())
            } else {
                self.report(path, entry, APPLE_IS_FOLDER, &position)
            };
        }
        if libc::access(host_path(path).as_ptr(), libc::R_OK) != 0 {
            return self.report(path, entry, APPLE_UNREADABLE_FOLDER, &position);
        }
        if !after {
            self.report(path, entry, APPLE_IS_FOLDER, &position)?;
        }
        // Listed only now: the game's function may just have added or removed files.
        let names = match list(path) {
            Ok(names) => names,
            Err(error) => {
                set_host_errno(error);
                return self.report(path, entry, APPLE_UNREADABLE_FOLDER, &position);
            }
        };
        self.parents.push(identity);
        for name in names {
            let mut child = path.strip_suffix(b"/").unwrap_or(path).to_vec();
            child.push(b'/');
            let name_start = child.len();
            child.extend_from_slice(&name);
            let child_entry = examine(&child, self.flags & APPLE_PHYSICAL == 0);
            self.visit(&child, &child_entry, name_start, level + 1)?;
        }
        self.parents.pop();
        if after {
            self.report(path, entry, APPLE_FOLDER_AFTER, &position)?;
        }
        Ok(())
    }

    /// Calls the game's function. When the game asked to change folders, it runs inside the folder
    /// being reported, or the one holding the path for anything else.
    unsafe fn report(&self, path: &[u8], entry: &Found, kind: i32, position: &Position) -> Result<(), i32> {
        let moved = self.start_folder >= 0;
        if moved {
            let folder = match &path[..position.base as usize] {
                _ if kind == APPLE_IS_FOLDER => path,
                b"" => b".",
                holder => holder,
            };
            if libc::chdir(host_path(folder).as_ptr()) != 0 {
                return Err(-1);
            }
        }
        let mut status = [0u64; APPLE_STAT_BYTES / 8];
        if kind != APPLE_NO_STATUS {
            apple_stat(&entry.status, status.as_mut_ptr().cast());
        }
        let text = CString::new(path).unwrap_or_default();
        let answer = (self.visitor)(text.as_ptr(), status.as_ptr().cast(), kind, position);
        if moved && libc::fchdir(self.start_folder) != 0 {
            return Err(-1);
        }
        if answer == 0 {
            Ok(())
        } else {
            Err(answer)
        }
    }
}

unsafe fn host_path(path: &[u8]) -> CString {
    let path = CString::new(path).unwrap_or_default();
    paths::host_path_c(path.as_ptr())
}

/// What is at `path`, following a link there when `follow` is set. A failure leaves its reason in errno.
pub(super) unsafe fn examine(path: &[u8], follow: bool) -> Found {
    let host = host_path(path);
    let mut status: libc::stat = std::mem::zeroed();
    if follow {
        if libc::stat(host.as_ptr(), &mut status) != 0 {
            let error = *crate::apple_system::host_errno();
            let is_link = libc::lstat(host.as_ptr(), &mut status) == 0;
            set_host_errno(error);
            return Found {
                kind: if is_link { APPLE_BROKEN_LINK } else { APPLE_NO_STATUS },
                status,
                endless: is_link && error == libc::ELOOP,
            };
        }
    } else if libc::lstat(host.as_ptr(), &mut status) != 0 {
        return Found {
            kind: APPLE_NO_STATUS,
            status,
            endless: false,
        };
    }
    let kind = match status.st_mode & libc::S_IFMT {
        libc::S_IFDIR => APPLE_IS_FOLDER,
        libc::S_IFLNK => APPLE_LINK,
        _ => APPLE_IS_FILE,
    };
    Found {
        kind,
        status,
        endless: false,
    }
}

/// The names in a folder, in the order the host lists them, or the host's error number.
pub(super) unsafe fn list(path: &[u8]) -> Result<Vec<Vec<u8>>, i32> {
    let host = host_path(path);
    let folder = std::path::Path::new(std::ffi::OsStr::from_bytes(host.as_bytes()));
    let error_number = |error: std::io::Error| error.raw_os_error().unwrap_or(libc::EIO);
    std::fs::read_dir(folder)
        .map_err(error_number)?
        .map(|item| item.map(|item| item.file_name().into_vec()).map_err(error_number))
        .collect()
}

/// Where the name starts in the starting path (`fts` takes what follows the last `/`).
pub(super) fn root_name_start(path: &[u8]) -> usize {
    match path.iter().rposition(|&byte| byte == b'/') {
        Some(slash) if slash != 0 || path.len() > 1 => slash + 1,
        _ => 0,
    }
}
