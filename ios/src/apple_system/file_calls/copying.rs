//! Whole-file helpers: `copyfile`, `clonefile`, `removefile`, and the last and first parts of a path.
//!
//! Used by `super::register`. Uses `crate::apple::services::paths`, `crate::apple_system::
//! set_host_errno`, `crate::loader::symbols` and Rust's own file functions.
//!
//! Copied are a file's bytes, rights and times. Access lists don't exist here, and extended
//! attributes are only kept in memory (`crate::apple_system::extra`), so neither is copied.
//!
//! Main parts, in order: Apple's flags, the state object, `register`, copying, removing, and
//! `basename` and `dirname`.

use std::ffi::{CStr, OsStr};
use std::fs;
use std::io::{Error, Result};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use libc::c_char;

use crate::apple::services::paths::host_path_c;
use crate::apple_system::set_host_errno;
use crate::loader::symbols::{leak, Registry};

const COPY_STATUS: u32 = 1 << 1;
const COPY_DATA: u32 = 1 << 3;
const COPY_EVERYTHING: u32 = 0xF;
const COPY_RECURSIVE: u32 = 1 << 15;
const COPY_CHECK: u32 = 1 << 16;
const COPY_EXCLUSIVE: u32 = 1 << 17;
const COPY_LINK_ITSELF: u32 = 1 << 18;
const COPY_MOVE: u32 = 1 << 20;
const COPY_UNLINK: u32 = 1 << 21;
const COPY_CLONE: u32 = 1 << 24;
const COPY_CLONE_FORCE: u32 = 1 << 25;
/// `copyfile_state_get`'s number for how many bytes were copied.
const STATE_COPIED: u32 = 8;

const REMOVE_RECURSIVE: u32 = 1;
const REMOVE_KEEP_PARENT: u32 = 2;
/// Apple's `PATH_MAX`.
const PATH_ROOM: usize = 1024;

/// What `copyfile_state_alloc` makes: only the count is kept.
struct State {
    copied: u64,
}

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "copyfile": copy_file, "fcopyfile": copy_open_file, "copyfile_state_alloc": make_state,
        "copyfile_state_free": free_state, "copyfile_state_get": read_state, "copyfile_state_set": keep_state,
        "clonefile": clone_file, "removefile": remove_file, "removefile_state_alloc": make_state,
        "removefile_state_free": free_state, "removefile_state_get": keep_state, "removefile_state_set": keep_state,
        "basename": last_part, "basename_r": last_part_into, "dirname": first_part, "dirname_r": first_part_into,
    );
}

/// A C answer for a Rust one: 0, or -1 with the error number set.
fn answer(result: Result<()>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(error) => {
            set_host_errno(error.raw_os_error().unwrap_or(libc::EIO));
            -1
        }
    }
}

fn failure(error: i32) -> Error {
    Error::from_raw_os_error(error)
}

unsafe fn host_path(path: *const c_char) -> Option<PathBuf> {
    if path.is_null() {
        set_host_errno(libc::EFAULT);
        return None;
    }
    Some(PathBuf::from(OsStr::from_bytes(host_path_c(path).to_bytes())))
}

// ----- State -----

extern "C" fn make_state() -> *mut State {
    Box::into_raw(Box::new(State { copied: 0 }))
}

unsafe extern "C" fn free_state(state: *mut State) -> i32 {
    if !state.is_null() {
        drop(Box::from_raw(state));
    }
    0
}

unsafe extern "C" fn read_state(state: *const State, what: u32, out: *mut u64) -> i32 {
    if what != STATE_COPIED || state.is_null() {
        set_host_errno(libc::EINVAL);
        return -1;
    }
    *out = (*state).copied;
    0
}

/// A progress function or a set of flags in the state changes nothing: the copy is over at once.
extern "C" fn keep_state() -> i32 {
    0
}

// ----- Copying -----

unsafe extern "C" fn copy_file(from: *const c_char, to: *const c_char, state: *mut State, flags: u32) -> i32 {
    let Some(from) = host_path(from) else { return -1 };
    if flags & COPY_CHECK != 0 {
        // Asks which of the wanted parts the file has.
        return match from.symlink_metadata() {
            Ok(_) => (flags & (COPY_STATUS | COPY_DATA)) as i32,
            Err(error) => answer(Err(error)),
        };
    }
    let Some(to) = host_path(to) else { return -1 };
    let mut copied = 0;
    let result = copy_path(&from, &to, flags, &mut copied);
    if let Some(state) = state.as_mut() {
        state.copied = copied;
    }
    answer(result)
}

fn copy_path(from: &Path, to: &Path, flags: u32, copied: &mut u64) -> Result<()> {
    let cloning = flags & (COPY_CLONE | COPY_CLONE_FORCE) != 0;
    let parts = if cloning {
        COPY_EVERYTHING
    } else {
        flags & COPY_EVERYTHING
    };
    let link_itself = flags & COPY_LINK_ITSELF != 0;
    let status = if link_itself {
        from.symlink_metadata()
    } else {
        from.metadata()
    }?;
    if to.symlink_metadata().is_ok() {
        if flags & COPY_EXCLUSIVE != 0 || cloning {
            return Err(failure(libc::EEXIST));
        }
        if flags & COPY_UNLINK != 0 && !to.is_dir() {
            fs::remove_file(to)?;
        }
    }
    if status.is_symlink() {
        std::os::unix::fs::symlink(fs::read_link(from)?, to)?;
    } else if status.is_dir() {
        copy_folder(from, to, flags, copied)?;
    } else {
        copy_contents(from, to, parts, copied)?;
    }
    if parts & COPY_STATUS != 0 && !status.is_symlink() {
        fs::set_permissions(to, status.permissions())?;
        let times = fs::FileTimes::new()
            .set_accessed(status.accessed()?)
            .set_modified(status.modified()?);
        // A file that only its owner may read can't be opened for this, which is no failure.
        if let Ok(copy) = fs::File::open(to) {
            let _ = copy.set_times(times);
        }
    }
    if flags & COPY_MOVE != 0 && !status.is_dir() {
        fs::remove_file(from)?;
    }
    Ok(())
}

/// A folder is made, and filled only when asked. An existing one takes the copy inside itself.
fn copy_folder(from: &Path, to: &Path, flags: u32, copied: &mut u64) -> Result<()> {
    if !to.is_dir() {
        fs::create_dir(to)?;
    }
    if flags & (COPY_RECURSIVE | COPY_CLONE | COPY_CLONE_FORCE) == 0 {
        return Ok(());
    }
    // Listed first: the copy may lie inside the folder being copied.
    let entries: Vec<_> = fs::read_dir(from)?.collect::<Result<_>>()?;
    for entry in entries {
        let inside = flags | COPY_LINK_ITSELF;
        copy_path(&entry.path(), &to.join(entry.file_name()), inside, copied)?;
    }
    Ok(())
}

fn copy_contents(from: &Path, to: &Path, parts: u32, copied: &mut u64) -> Result<()> {
    if parts & COPY_DATA == 0 {
        fs::OpenOptions::new().append(true).create(true).open(to)?;
        return Ok(());
    }
    let mut source = fs::File::open(from)?;
    let same = to
        .canonicalize()
        .ok()
        .is_some_and(|to| Some(to) == from.canonicalize().ok());
    if same {
        return Ok(());
    }
    *copied += std::io::copy(&mut source, &mut fs::File::create(to)?)?;
    Ok(())
}

/// `fcopyfile`: from where the first file stands to its end, into the second.
unsafe extern "C" fn copy_open_file(from: i32, to: i32, state: *mut State, flags: u32) -> i32 {
    use std::mem::ManuallyDrop;
    use std::os::fd::FromRawFd;
    if from < 0 || to < 0 {
        set_host_errno(libc::EBADF);
        return -1;
    }
    let mut source = ManuallyDrop::new(fs::File::from_raw_fd(from));
    let mut target = ManuallyDrop::new(fs::File::from_raw_fd(to));
    let mut copied = 0;
    let mut copy = || -> Result<()> {
        if flags & COPY_DATA != 0 {
            copied = std::io::copy(&mut *source, &mut *target)?;
        }
        if flags & COPY_STATUS != 0 {
            target.set_permissions(source.metadata()?.permissions())?;
        }
        Ok(())
    };
    let result = copy();
    if let Some(state) = state.as_mut() {
        state.copied = copied;
    }
    answer(result)
}

/// `clonefile`: a file or whole folder under a name that must be free.
unsafe extern "C" fn clone_file(from: *const c_char, to: *const c_char, _flags: u32) -> i32 {
    let (Some(from), Some(to)) = (host_path(from), host_path(to)) else {
        return -1;
    };
    answer(copy_path(&from, &to, COPY_CLONE | COPY_LINK_ITSELF, &mut 0))
}

// ----- Removing -----

unsafe extern "C" fn remove_file(path: *const c_char, _state: *mut State, flags: u32) -> i32 {
    let Some(path) = host_path(path) else { return -1 };
    let remove = || -> Result<()> {
        if !path.symlink_metadata()?.is_dir() {
            return fs::remove_file(&path);
        }
        if flags & REMOVE_RECURSIVE == 0 {
            return fs::remove_dir(&path);
        }
        if flags & REMOVE_KEEP_PARENT == 0 {
            return fs::remove_dir_all(&path);
        }
        for entry in fs::read_dir(&path)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                fs::remove_dir_all(entry.path())?;
            } else {
                fs::remove_file(entry.path())?;
            }
        }
        Ok(())
    };
    answer(remove())
}

// ----- Parts of a path. Apple's leave the text they are given alone -----

/// Room for the answers of `basename` and `dirname`, each with its own as on Apple.
fn own_room(which: &'static std::sync::OnceLock<usize>) -> *mut c_char {
    *which.get_or_init(|| leak([0u8; PATH_ROOM])) as *mut c_char
}

unsafe fn put(text: &[u8], out: *mut c_char) -> *mut c_char {
    if text.len() >= PATH_ROOM {
        set_host_errno(libc::ENAMETOOLONG);
        return std::ptr::null_mut();
    }
    std::ptr::copy_nonoverlapping(text.as_ptr(), out.cast(), text.len());
    *out.add(text.len()) = 0;
    out
}

unsafe fn without_last_slashes<'text>(path: *const c_char) -> &'text [u8] {
    let path = if path.is_null() {
        b""
    } else {
        CStr::from_ptr(path).to_bytes()
    };
    trim_slashes(path)
}

/// Without slashes at the end, but the first letter always stays.
fn trim_slashes(path: &[u8]) -> &[u8] {
    let end = path
        .iter()
        .rposition(|&byte| byte != b'/')
        .map_or(path.len().min(1), |at| at + 1);
    &path[..end]
}

unsafe extern "C" fn last_part_into(path: *const c_char, out: *mut c_char) -> *mut c_char {
    let path = without_last_slashes(path);
    match path.iter().rposition(|&byte| byte == b'/') {
        _ if path.is_empty() => put(b".", out),
        _ if path == b"/" => put(b"/", out),
        Some(slash) => put(&path[slash + 1..], out),
        None => put(path, out),
    }
}

unsafe extern "C" fn first_part_into(path: *const c_char, out: *mut c_char) -> *mut c_char {
    let path = without_last_slashes(path);
    match path.iter().rposition(|&byte| byte == b'/') {
        Some(slash) => put(trim_slashes(&path[..=slash]), out),
        None => put(b".", out),
    }
}

unsafe extern "C" fn last_part(path: *const c_char) -> *mut c_char {
    static ROOM: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    last_part_into(path, own_room(&ROOM))
}

unsafe extern "C" fn first_part(path: *const c_char) -> *mut c_char {
    static ROOM: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    first_part_into(path, own_room(&ROOM))
}
