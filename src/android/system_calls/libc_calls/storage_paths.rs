//! Legacy `/sdcard` path resolution, symlink confinement, and overlay helpers.
//!
//! Used by `storage_fallback.rs` and `activity/mod.rs` (`set_external_data_directory`).
//! Uses `crate::engine::runtime::mem`.
//!
//! Maps `/sdcard` and `/storage/emulated/<user>` byte paths into a private `sdcard_compat/`
//! overlay while rejecting `..` components, intermediate symlinks, and Android's own
//! `Android/data`, `Android/obb`, and `Android/media` folders.
//!
//! Main parts, in order: prefix table and global state, `FallbackTarget`, root registration,
//! path resolvers, symlink/parent checks, and errno helpers.

use std::ffi::{CString, OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use crate::engine::runtime::mem;

const LEGACY_PREFIXES: &[&[u8]] = &[
    b"/sdcard",
    b"/storage/emulated/0",
    b"/storage/emulated/legacy",
    b"/storage/sdcard0",
    b"/mnt/sdcard",
];

static EXTERNAL_DATA_DIRECTORY: Mutex<Option<PathBuf>> = Mutex::new(None);
static OVERLAY_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Resolved legacy `/sdcard` overlay target inside `sdcard_compat/`.
pub(super) struct FallbackTarget {
    pub(super) root: PathBuf,
    relative_parts: Vec<Vec<u8>>,
    pub(super) path: PathBuf,
    pub(super) text: CString,
    pub(super) is_root: bool,
}

/// Records `ANativeActivity.externalDataPath` as a fallback root candidate for legacy `/sdcard` writes.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn set_external_data_directory(path: &str) {
    if path.is_empty() {
        return;
    }
    let mut slot = EXTERNAL_DATA_DIRECTORY
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    *slot = Some(PathBuf::from(path));
}

pub(super) fn mark_overlay_active() {
    OVERLAY_ACTIVE.store(true, Ordering::Release);
}

pub(super) fn is_permission_error(error: i32) -> bool {
    matches!(error, libc::EACCES | libc::EPERM | libc::EROFS)
}

pub(super) fn is_fallback_errno(error: i32) -> bool {
    is_permission_error(error) || error == libc::ENOENT
}

pub(super) fn choose_error(first_errno: i32, retry_errno: i32) -> i32 {
    if retry_errno == 0 {
        return first_errno;
    }
    if matches!(
        retry_errno,
        libc::EEXIST
            | libc::EISDIR
            | libc::ENOTDIR
            | libc::ENOTEMPTY
            | libc::ENOSPC
            | libc::EDQUOT
            | libc::EIO
            | libc::ENAMETOOLONG
            | libc::ELOOP
            | libc::EROFS
    ) {
        retry_errno
    } else {
        first_errno
    }
}

pub(super) fn mode_flags(guest_mode: u32) -> (bool, bool) {
    if guest_mode == 0 {
        return (false, false);
    }
    let memory = mem();
    let bytes = memory.null_terminated(guest_mode).to_bytes();
    let creates = bytes.iter().any(|&byte| matches!(byte, b'w' | b'a'));
    let writes = creates || bytes.contains(&b'+');
    (creates, writes)
}

pub(super) fn overlay_shadows(target: &FallbackTarget) -> bool {
    if target.is_root {
        return false;
    }
    if !OVERLAY_ACTIVE.load(Ordering::Acquire) {
        if !target.root.is_dir() {
            return false;
        }
        OVERLAY_ACTIVE.store(true, Ordering::Release);
    }
    std::fs::symlink_metadata(&target.path).is_ok()
}

pub(super) fn ensure_root_directory(root: &Path) -> Result<(), i32> {
    std::fs::create_dir_all(root).map_err(|error| error.raw_os_error().unwrap_or(libc::EIO))?;
    OVERLAY_ACTIVE.store(true, Ordering::Release);
    Ok(())
}

/// Ensures no existing intermediate component inside `target.root` is a symlink.
pub(super) fn has_safe_ancestors(target: &FallbackTarget) -> bool {
    if let Ok(meta) = std::fs::symlink_metadata(&target.root) {
        if meta.file_type().is_symlink() {
            return false;
        }
    }
    let mut current = target.root.clone();
    let limit = target.relative_parts.len().saturating_sub(1);
    for part in &target.relative_parts[..limit] {
        current.push(OsStr::from_bytes(part));
        if let Ok(meta) = std::fs::symlink_metadata(&current) {
            if meta.file_type().is_symlink() {
                return false;
            }
        }
    }
    true
}

pub(super) fn prepare_create_parent(target: &FallbackTarget, first_errno: i32) -> Result<bool, i32> {
    if target.is_root || !has_safe_ancestors(target) {
        return Ok(false);
    }
    let mut current = target.root.clone();
    let parent_count = target.relative_parts.len().saturating_sub(1);
    if is_permission_error(first_errno) {
        ensure_root_directory(&current)?;
        for part in &target.relative_parts[..parent_count] {
            current.push(OsStr::from_bytes(part));
            match std::fs::symlink_metadata(&current) {
                Ok(meta) if meta.file_type().is_symlink() => return Ok(false),
                Ok(meta) if meta.is_dir() => {}
                Ok(_) => return Err(libc::ENOTDIR),
                Err(_) => {
                    std::fs::create_dir(&current).map_err(|error| error.raw_os_error().unwrap_or(libc::EIO))?;
                }
            }
        }
        return Ok(true);
    }
    if !current.is_dir() {
        return Ok(false);
    }
    for part in &target.relative_parts[..parent_count] {
        current.push(OsStr::from_bytes(part));
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => return Ok(false),
            Ok(meta) if meta.is_dir() => {}
            _ => return Ok(false),
        }
    }
    Ok(true)
}

pub(super) fn resolve_for_at(directory_fd: i32, guest_path: u32) -> Option<FallbackTarget> {
    if guest_path == 0 {
        return None;
    }
    let raw = mem().null_terminated(guest_path).to_bytes().to_vec();
    if directory_fd != libc::AT_FDCWD && !raw.starts_with(b"/") {
        return None;
    }
    resolve_path_bytes(&raw)
}

pub(super) fn resolve_guest_path(guest_path: u32) -> Option<FallbackTarget> {
    if guest_path == 0 {
        return None;
    }
    let raw = mem().null_terminated(guest_path).to_bytes().to_vec();
    resolve_path_bytes(&raw)
}

fn resolve_path_bytes(raw: &[u8]) -> Option<FallbackTarget> {
    let (parts, requires_directory) = legacy_relative_parts(raw)?;
    let root = compat_root()?;
    let is_root = parts.is_empty();
    let mut path = root.clone();
    for part in &parts {
        path.push(OsStr::from_bytes(part));
    }
    let mut text_bytes = OsString::from(&path).into_vec();
    if requires_directory && !text_bytes.ends_with(b"/") {
        text_bytes.push(b'/');
    }
    let text = CString::new(text_bytes).ok()?;
    Some(FallbackTarget {
        root,
        relative_parts: parts,
        path,
        text,
        is_root,
    })
}

fn legacy_relative_parts(raw: &[u8]) -> Option<(Vec<Vec<u8>>, bool)> {
    let suffix = strip_legacy_prefix(raw)?;
    let requires_directory = suffix.ends_with(b"/") || suffix.ends_with(b"/.");
    let mut parts: Vec<Vec<u8>> = Vec::new();
    for segment in suffix.split(|&byte| byte == b'/') {
        match segment {
            b"" | b"." => {}
            b".." => return None,
            normal => parts.push(normal.to_vec()),
        }
    }
    if parts
        .first()
        .is_some_and(|first| first.eq_ignore_ascii_case(b"android"))
        && parts.get(1).is_some_and(|second| {
            second.eq_ignore_ascii_case(b"data")
                || second.eq_ignore_ascii_case(b"obb")
                || second.eq_ignore_ascii_case(b"media")
        })
    {
        return None;
    }
    Some((parts, requires_directory))
}

fn strip_legacy_prefix(raw: &[u8]) -> Option<&[u8]> {
    for prefix in LEGACY_PREFIXES {
        if let Some(rest) = match_prefix(raw, prefix) {
            return Some(rest);
        }
    }
    #[cfg(target_os = "android")]
    {
        let user_id = unsafe { libc::getuid() } / 100_000;
        if user_id != 0 {
            let dynamic = format!("/storage/emulated/{user_id}");
            let bytes = dynamic.as_bytes();
            if raw.starts_with(bytes) {
                let rest = &raw[bytes.len()..];
                if rest.is_empty() || rest.starts_with(b"/") {
                    return Some(rest);
                }
            }
        }
    }
    None
}

fn match_prefix<'a>(raw: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    let rest = raw.strip_prefix(prefix)?;
    if rest.is_empty() || rest.starts_with(b"/") {
        Some(rest)
    } else {
        None
    }
}

fn compat_root() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("GAMEBRIDGE_SDCARD_COMPAT_DIR").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(explicit));
    }
    if let Some(external) = std::env::var_os("GAMEBRIDGE_EXTERNAL_FILES_DIR").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(external).join("sdcard_compat"));
    }
    if let Some(registered) = EXTERNAL_DATA_DIRECTORY
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
    {
        return Some(registered.join("sdcard_compat"));
    }
    android_process_fallback_root()
}

#[cfg(target_os = "android")]
fn android_process_fallback_root() -> Option<PathBuf> {
    let raw = std::fs::read("/proc/self/cmdline").ok()?;
    let end = raw.iter().position(|&byte| byte == 0).unwrap_or(raw.len());
    let process = std::str::from_utf8(&raw[..end]).ok()?;
    let package = process.split(':').next()?;
    if package.is_empty()
        || !package
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'_')
    {
        return None;
    }
    let user_id = unsafe { libc::getuid() } / 100_000;
    let external_files = PathBuf::from(format!("/storage/emulated/{user_id}/Android/data/{package}/files"));
    if is_writable_directory(&external_files) {
        return Some(external_files.join("sdcard_compat"));
    }
    let internal_files = PathBuf::from(format!("/data/user/{user_id}/{package}/files"));
    if is_writable_directory(&internal_files) {
        return Some(internal_files.join("sdcard_compat"));
    }
    None
}

#[cfg(not(target_os = "android"))]
fn android_process_fallback_root() -> Option<PathBuf> {
    None
}

#[cfg(target_os = "android")]
fn is_writable_directory(path: &Path) -> bool {
    let Ok(text) = CString::new(path.as_os_str().as_encoded_bytes()) else {
        return false;
    };
    path.is_dir() && unsafe { libc::access(text.as_ptr(), libc::W_OK | libc::X_OK) } == 0
}
