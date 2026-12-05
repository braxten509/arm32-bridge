//! POSIX and stdio syscall runners with transparent `/sdcard` overlay fallback.
//!
//! Used by `files_directories.rs`, `filesystem_extra.rs`, and `stdio_streams.rs`. Uses
//! `super::storage_paths`, `super::{host_text, last_errno, set_errno}`, and
//! `crate::engine::runtime::{without_gil, Ret, Uc}`.
//!
//! Retries blocked shared-storage operations against the app's private `sdcard_compat/` overlay,
//! serves existing overlay files ahead of stale shared copies, releases the guest lock across
//! potentially blocking opens, and preserves actionable retry errors.
//!
//! Main parts, in order: `run_path_read()`, `run_path_create()`, `run_open_at()`, `run_creat()`,
//! `run_fopen()`, `run_freopen()`, `run_opendir()`, `run_realpath()`, and `run_rename_at()`.

use std::ffi::c_char;

use super::storage_paths::{
    choose_error, ensure_root_directory, has_safe_ancestors, is_fallback_errno, is_permission_error,
    mark_overlay_active, mode_flags, overlay_shadows, prepare_create_parent, resolve_for_at, resolve_guest_path,
};
use super::{host_text, last_errno, set_errno};
use crate::engine::runtime::{without_gil, Ret, Uc};

/// Runs a non-creating path syscall (`stat`, `access`, `unlink`, `chmod`, etc.) with `/sdcard` fallback.
pub(super) fn run_path_read(
    uc: &Uc,
    directory_fd: i32,
    guest_path: u32,
    mut call: impl FnMut(i32, *const c_char) -> i64,
) -> Ret {
    let real_pointer = host_text(guest_path);
    let fallback = resolve_for_at(directory_fd, guest_path);
    if let Some(target) = fallback.as_ref().filter(|item| overlay_shadows(item)) {
        if has_safe_ancestors(target) {
            let result = call(libc::AT_FDCWD, target.text.as_ptr());
            if result >= 0 {
                return Ret::U32(result as i32 as u32);
            }
            set_errno(uc, last_errno());
            return Ret::U32(result as i32 as u32);
        }
    }
    let first = call(directory_fd, real_pointer);
    if first >= 0 {
        return Ret::U32(first as i32 as u32);
    }
    let first_errno = last_errno();
    if let Some(target) = fallback.filter(|_| is_fallback_errno(first_errno)) {
        if target.is_root && is_permission_error(first_errno) {
            let _ = ensure_root_directory(&target.root);
        }
        if has_safe_ancestors(&target) {
            let retry = call(libc::AT_FDCWD, target.text.as_ptr());
            if retry >= 0 {
                return Ret::U32(retry as i32 as u32);
            }
            set_errno(uc, choose_error(first_errno, last_errno()));
            return Ret::U32(first as i32 as u32);
        }
    }
    set_errno(uc, first_errno);
    Ret::U32(first as i32 as u32)
}

/// Runs a directory-creating syscall (`mkdir`, `mkdirat`) with `/sdcard` fallback.
pub(super) fn run_path_create(
    uc: &Uc,
    directory_fd: i32,
    guest_path: u32,
    mut call: impl FnMut(i32, *const c_char) -> i64,
) -> Ret {
    let real_pointer = host_text(guest_path);
    let first = call(directory_fd, real_pointer);
    if first >= 0 {
        return Ret::U32(first as i32 as u32);
    }
    let first_errno = last_errno();
    if let Some(target) = resolve_for_at(directory_fd, guest_path).filter(|_| is_fallback_errno(first_errno)) {
        match prepare_create_parent(&target, first_errno) {
            Ok(true) => {
                let retry = call(libc::AT_FDCWD, target.text.as_ptr());
                if retry >= 0 {
                    mark_overlay_active();
                    return Ret::U32(retry as i32 as u32);
                }
                set_errno(uc, choose_error(first_errno, last_errno()));
                return Ret::U32(first as i32 as u32);
            }
            Ok(false) => {}
            Err(error) => {
                set_errno(uc, choose_error(first_errno, error));
                return Ret::U32(first as i32 as u32);
            }
        }
    }
    set_errno(uc, first_errno);
    Ret::U32(first as i32 as u32)
}

/// Runs a blocking `openat` call with `/sdcard` fallback while releasing the guest lock.
pub(super) fn run_open_at(uc: &Uc, directory_fd: i32, guest_path: u32, flags: i32, mode: u32) -> Ret {
    let real_pointer = host_text(guest_path) as usize;
    let fallback = resolve_for_at(directory_fd, guest_path);
    let creates = (flags & libc::O_CREAT) != 0;
    let writes = creates || (flags & (libc::O_WRONLY | libc::O_RDWR | libc::O_TRUNC)) != 0;
    let (result, error) = without_gil(move || {
        if let Some(target) = fallback.as_ref().filter(|item| overlay_shadows(item)) {
            if has_safe_ancestors(target) {
                let fd = unsafe { libc::openat(libc::AT_FDCWD, target.text.as_ptr(), flags, mode) };
                return if fd >= 0 { (fd as i64, 0) } else { (-1, last_errno()) };
            }
        }
        let first = unsafe { libc::openat(directory_fd, real_pointer as *const c_char, flags, mode) };
        if first >= 0 {
            return (first as i64, 0);
        }
        let first_errno = last_errno();
        if let Some(target) = fallback.filter(|_| is_fallback_errno(first_errno)) {
            let ready = if creates {
                prepare_create_parent(&target, first_errno)
            } else {
                Ok(has_safe_ancestors(&target))
            };
            match ready {
                Ok(true) => {
                    let retry = unsafe { libc::openat(libc::AT_FDCWD, target.text.as_ptr(), flags, mode) };
                    if retry >= 0 {
                        if writes {
                            mark_overlay_active();
                        }
                        return (retry as i64, 0);
                    }
                    return (-1, choose_error(first_errno, last_errno()));
                }
                Ok(false) => {}
                Err(prepare_error) => return (-1, choose_error(first_errno, prepare_error)),
            }
        }
        (-1, first_errno)
    });
    if result < 0 {
        set_errno(uc, error);
    }
    Ret::U32(result as u32)
}

/// Runs a blocking `creat` call with `/sdcard` fallback while releasing the guest lock.
pub(super) fn run_creat(uc: &Uc, guest_path: u32, mode: libc::mode_t) -> Ret {
    let real_pointer = host_text(guest_path) as usize;
    let fallback = resolve_guest_path(guest_path);
    let (result, error) = without_gil(move || {
        let first = unsafe { libc::creat(real_pointer as *const c_char, mode) };
        if first >= 0 {
            return (first as i64, 0);
        }
        let first_errno = last_errno();
        if let Some(target) = fallback.filter(|_| is_fallback_errno(first_errno)) {
            match prepare_create_parent(&target, first_errno) {
                Ok(true) => {
                    let retry = unsafe { libc::creat(target.text.as_ptr(), mode) };
                    if retry >= 0 {
                        mark_overlay_active();
                        return (retry as i64, 0);
                    }
                    return (-1, choose_error(first_errno, last_errno()));
                }
                Ok(false) => {}
                Err(prepare_error) => return (-1, choose_error(first_errno, prepare_error)),
            }
        }
        (-1, first_errno)
    });
    if result < 0 {
        set_errno(uc, error);
    }
    Ret::U32(result as u32)
}

/// Runs blocking `fopen` with `/sdcard` fallback and returns the host `FILE*` (or null with errno synced).
pub(super) fn run_fopen(uc: &Uc, guest_path: u32, guest_mode: u32) -> *mut libc::FILE {
    let real_path = host_text(guest_path) as usize;
    let mode_pointer = host_text(guest_mode) as usize;
    let fallback = resolve_guest_path(guest_path);
    let (creates, writes) = mode_flags(guest_mode);
    let (stream_address, error) = without_gil(move || {
        if let Some(target) = fallback.as_ref().filter(|item| overlay_shadows(item)) {
            if has_safe_ancestors(target) {
                let opened = unsafe { libc::fopen(target.text.as_ptr(), mode_pointer as *const c_char) };
                return if !opened.is_null() {
                    (opened as usize, 0)
                } else {
                    (0, last_errno())
                };
            }
        }
        let first = unsafe { libc::fopen(real_path as *const c_char, mode_pointer as *const c_char) };
        if !first.is_null() {
            return (first as usize, 0);
        }
        let first_errno = last_errno();
        if let Some(target) = fallback.filter(|_| is_fallback_errno(first_errno)) {
            let ready = if creates {
                prepare_create_parent(&target, first_errno)
            } else {
                Ok(has_safe_ancestors(&target))
            };
            match ready {
                Ok(true) => {
                    let retry = unsafe { libc::fopen(target.text.as_ptr(), mode_pointer as *const c_char) };
                    if !retry.is_null() {
                        if writes {
                            mark_overlay_active();
                        }
                        return (retry as usize, 0);
                    }
                    return (0, choose_error(first_errno, last_errno()));
                }
                Ok(false) => {}
                Err(prepare_error) => return (0, choose_error(first_errno, prepare_error)),
            }
        }
        (0, first_errno)
    });
    if stream_address == 0 {
        set_errno(uc, error);
    }
    stream_address as *mut libc::FILE
}

/// Runs blocking `freopen` with `/sdcard` fallback; falls back via `fopen` because failed `freopen` closes `stream`.
pub(super) fn run_freopen(uc: &Uc, guest_path: u32, guest_mode: u32, stream: *mut libc::FILE) -> *mut libc::FILE {
    let real_path = host_text(guest_path) as usize;
    let mode_pointer = host_text(guest_mode) as usize;
    let stream_address = stream as usize;
    let fallback = resolve_guest_path(guest_path);
    let (creates, writes) = mode_flags(guest_mode);
    let (opened_address, error) = without_gil(move || {
        if let Some(target) = fallback.as_ref().filter(|item| overlay_shadows(item)) {
            if has_safe_ancestors(target) {
                let opened = unsafe {
                    libc::freopen(
                        target.text.as_ptr(),
                        mode_pointer as *const c_char,
                        stream_address as *mut libc::FILE,
                    )
                };
                return if !opened.is_null() {
                    (opened as usize, 0)
                } else {
                    (0, last_errno())
                };
            }
        }
        let first = unsafe {
            libc::freopen(
                real_path as *const c_char,
                mode_pointer as *const c_char,
                stream_address as *mut libc::FILE,
            )
        };
        if !first.is_null() {
            return (first as usize, 0);
        }
        let first_errno = last_errno();
        if let Some(target) = fallback.filter(|_| is_fallback_errno(first_errno)) {
            let ready = if creates {
                prepare_create_parent(&target, first_errno)
            } else {
                Ok(has_safe_ancestors(&target))
            };
            match ready {
                Ok(true) => {
                    let retry = unsafe { libc::fopen(target.text.as_ptr(), mode_pointer as *const c_char) };
                    if !retry.is_null() {
                        if writes {
                            mark_overlay_active();
                        }
                        return (retry as usize, 0);
                    }
                    return (0, choose_error(first_errno, last_errno()));
                }
                Ok(false) => {}
                Err(prepare_error) => return (0, choose_error(first_errno, prepare_error)),
            }
        }
        (0, first_errno)
    });
    if opened_address == 0 {
        set_errno(uc, error);
    }
    opened_address as *mut libc::FILE
}

/// Runs `opendir` with `/sdcard` fallback and returns the host `DIR*` (or null with errno synced).
pub(super) fn run_opendir(uc: &Uc, guest_path: u32) -> *mut libc::DIR {
    let real_path = host_text(guest_path);
    let first = unsafe { libc::opendir(real_path) };
    if !first.is_null() {
        return first;
    }
    let first_errno = last_errno();
    if let Some(target) = resolve_guest_path(guest_path).filter(|_| is_fallback_errno(first_errno)) {
        if target.is_root && is_permission_error(first_errno) {
            let _ = ensure_root_directory(&target.root);
        }
        if has_safe_ancestors(&target) {
            let retry = unsafe { libc::opendir(target.text.as_ptr()) };
            if !retry.is_null() {
                return retry;
            }
            set_errno(uc, choose_error(first_errno, last_errno()));
            return std::ptr::null_mut();
        }
    }
    set_errno(uc, first_errno);
    std::ptr::null_mut()
}

/// Runs `realpath` with `/sdcard` fallback into `host_buffer`.
pub(super) fn run_realpath(uc: &Uc, guest_path: u32, host_buffer: *mut c_char) -> *mut c_char {
    let real_path = host_text(guest_path);
    let fallback = resolve_guest_path(guest_path);
    if let Some(target) = fallback.as_ref().filter(|item| overlay_shadows(item)) {
        if has_safe_ancestors(target) {
            let resolved = unsafe { libc::realpath(target.text.as_ptr(), host_buffer) };
            if !resolved.is_null() {
                return resolved;
            }
        }
    }
    let first = unsafe { libc::realpath(real_path, host_buffer) };
    if !first.is_null() {
        return first;
    }
    let first_errno = last_errno();
    if let Some(target) = fallback.filter(|_| is_fallback_errno(first_errno)) {
        if has_safe_ancestors(&target) {
            let retry = unsafe { libc::realpath(target.text.as_ptr(), host_buffer) };
            if !retry.is_null() {
                return retry;
            }
            set_errno(uc, choose_error(first_errno, last_errno()));
            return std::ptr::null_mut();
        }
    }
    set_errno(uc, first_errno);
    std::ptr::null_mut()
}

/// Runs `renameat` / `rename` with `/sdcard` fallback when source or destination lives in `sdcard_compat`.
pub(super) fn run_rename_at(
    uc: &Uc,
    old_directory_fd: i32,
    old_guest_path: u32,
    new_directory_fd: i32,
    new_guest_path: u32,
) -> Ret {
    let old_real = host_text(old_guest_path);
    let new_real = host_text(new_guest_path);
    let old_fallback = resolve_for_at(old_directory_fd, old_guest_path);
    let new_fallback = resolve_for_at(new_directory_fd, new_guest_path);
    if let (Some(old_target), Some(new_target)) = (&old_fallback, &new_fallback) {
        if overlay_shadows(old_target) && has_safe_ancestors(old_target) {
            match prepare_create_parent(new_target, libc::EACCES) {
                Ok(true) => {
                    let moved = unsafe {
                        libc::renameat(
                            libc::AT_FDCWD,
                            old_target.text.as_ptr(),
                            libc::AT_FDCWD,
                            new_target.text.as_ptr(),
                        )
                    };
                    if moved == 0 {
                        mark_overlay_active();
                        return Ret::U32(0);
                    }
                    set_errno(uc, last_errno());
                    return Ret::U32(u32::MAX);
                }
                Ok(false) => {}
                Err(error) => {
                    set_errno(uc, error);
                    return Ret::U32(u32::MAX);
                }
            }
        }
    }
    let first = unsafe { libc::renameat(old_directory_fd, old_real, new_directory_fd, new_real) };
    if first == 0 {
        return Ret::U32(0);
    }
    let first_errno = last_errno();
    if !is_fallback_errno(first_errno) {
        set_errno(uc, first_errno);
        return Ret::U32(u32::MAX);
    }
    let mut info: libc::stat = unsafe { std::mem::zeroed() };
    let real_source_exists =
        unsafe { libc::fstatat(old_directory_fd, old_real, &mut info, libc::AT_SYMLINK_NOFOLLOW) } == 0;
    let use_old_fallback = !real_source_exists
        && old_fallback
            .as_ref()
            .is_some_and(|target| has_safe_ancestors(target) && std::fs::symlink_metadata(&target.path).is_ok());
    let use_new_fallback = new_fallback.is_some() && (use_old_fallback || is_permission_error(first_errno));
    if !use_old_fallback && !use_new_fallback {
        set_errno(uc, first_errno);
        return Ret::U32(u32::MAX);
    }
    if use_new_fallback {
        if let Some(target) = new_fallback.as_ref() {
            match prepare_create_parent(target, first_errno) {
                Ok(true) => {}
                Ok(false) => {
                    set_errno(uc, first_errno);
                    return Ret::U32(u32::MAX);
                }
                Err(prepare_error) => {
                    set_errno(uc, choose_error(first_errno, prepare_error));
                    return Ret::U32(u32::MAX);
                }
            }
        }
    }
    let (retry_old_fd, retry_old_path) = match (&old_fallback, use_old_fallback) {
        (Some(target), true) => (libc::AT_FDCWD, target.text.as_ptr()),
        _ => (old_directory_fd, old_real as *const c_char),
    };
    let (retry_new_fd, retry_new_path) = match (&new_fallback, use_new_fallback) {
        (Some(target), true) => (libc::AT_FDCWD, target.text.as_ptr()),
        _ => (new_directory_fd, new_real as *const c_char),
    };
    let retry = unsafe { libc::renameat(retry_old_fd, retry_old_path, retry_new_fd, retry_new_path) };
    if retry == 0 {
        mark_overlay_active();
        return Ret::U32(0);
    }
    set_errno(uc, choose_error(first_errno, last_errno()));
    Ret::U32(u32::MAX)
}
