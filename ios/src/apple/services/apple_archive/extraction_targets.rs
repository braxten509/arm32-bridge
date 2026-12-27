//! Descriptor-safe filesystem target creation and attribute updates for Apple Archive extraction.
//!
//! Used by `super::directory_archive`. Uses `super::headers`, `super::metadata`, and host POSIX
//! `*at` calls (`openat`, `mkdirat`, `symlinkat`, `unlinkat`, `utimensat`, `fchmod`, `futimens`)
//! with `O_NOFOLLOW` so archive entries can never traverse or overwrite through symlinks.
//!
//! Main parts, in order: permission constants, `ActiveTarget`, extraction root and path parsing,
//! safe entry target creation, and descriptor-based attribute and xattr application.

use super::headers::ArchiveHeaderData;
use super::keyed_blobs::ExtendedAttributeBlobData;
use super::FLAG_IGNORE_NOT_PERMITTED;
use std::ffi::CString;
use std::fs::{self, File};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path};

const DEFAULT_DIRECTORY_MODE: libc::mode_t = 0o755;
const DEFAULT_FILE_MODE: libc::mode_t = 0o644;
const MODE_PERMISSION_MASK: libc::mode_t = 0o7777;

pub(super) enum ActiveTarget {
    File(File),
    Directory(OwnedFd),
    Symlink { parent: OwnedFd, name: CString },
    RootDirectory,
    Other,
}

/// Opens `directory` as an extraction root descriptor, creating it first if missing.
pub(super) fn open_extraction_root(directory: &Path) -> Option<OwnedFd> {
    let path_text = CString::new(directory.as_os_str().as_bytes()).ok()?;
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;
    let descriptor = unsafe { libc::open(path_text.as_ptr(), flags) };
    if descriptor >= 0 {
        return Some(unsafe { OwnedFd::from_raw_fd(descriptor) });
    }
    let error = unsafe { *crate::apple_system::host_errno() };
    if error != libc::ENOENT {
        return None;
    }
    fs::create_dir_all(directory).ok()?;
    let reopened = unsafe { libc::open(path_text.as_ptr(), flags) };
    if reopened < 0 {
        return None;
    }
    Some(unsafe { OwnedFd::from_raw_fd(reopened) })
}

/// Splits a relative archive path into safe single-segment component names without traversal.
pub(super) fn parse_relative_components(relative: &str) -> Option<Vec<CString>> {
    let mut components = Vec::new();
    for component in Path::new(relative).components() {
        match component {
            Component::Normal(part) => {
                let bytes = part.as_bytes();
                if bytes.is_empty() || bytes == b"." || bytes == b".." || bytes.contains(&b'/') {
                    return None;
                }
                components.push(CString::new(bytes).ok()?);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(components)
}

/// Creates or opens the directory at `components` relative to `root_descriptor` without symlinks.
pub(super) fn create_directory_target(root_descriptor: &OwnedFd, components: &[CString]) -> Result<ActiveTarget, ()> {
    if components.is_empty() {
        return Ok(ActiveTarget::RootDirectory);
    }
    let directory = ensure_directory_chain(root_descriptor, components)?;
    Ok(ActiveTarget::Directory(directory))
}

/// Creates or truncates a regular file at `components` relative to `root_descriptor` with `O_NOFOLLOW`.
pub(super) fn create_file_target(root_descriptor: &OwnedFd, components: &[CString]) -> Result<ActiveTarget, ()> {
    let (leaf, parents) = components.split_last().ok_or(())?;
    let parent = ensure_directory_chain(root_descriptor, parents)?;
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC;
    let descriptor = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            leaf.as_ptr(),
            flags,
            DEFAULT_FILE_MODE as libc::c_uint,
        )
    };
    if descriptor < 0 {
        return Err(());
    }
    let file = unsafe { File::from_raw_fd(descriptor) };
    let metadata = file.metadata().map_err(|_| ())?;
    if !metadata.file_type().is_file() {
        return Err(());
    }
    Ok(ActiveTarget::File(file))
}

/// Creates a symbolic link at `components` relative to `root_descriptor` without traversing symlinks.
pub(super) fn create_symlink_target(
    root_descriptor: &OwnedFd,
    components: &[CString],
    link_target: &str,
) -> Result<ActiveTarget, ()> {
    let (leaf, parents) = components.split_last().ok_or(())?;
    let target_text = CString::new(link_target).map_err(|_| ())?;
    let parent = ensure_directory_chain(root_descriptor, parents)?;
    unsafe {
        libc::unlinkat(parent.as_raw_fd(), leaf.as_ptr(), 0);
        if libc::symlinkat(target_text.as_ptr(), parent.as_raw_fd(), leaf.as_ptr()) < 0 {
            return Err(());
        }
    }
    Ok(ActiveTarget::Symlink {
        parent,
        name: leaf.clone(),
    })
}

/// Ensures parent directories for a non-file entry exist without traversing any symbolic link.
pub(super) fn validate_other_target(root_descriptor: &OwnedFd, components: &[CString]) -> Result<ActiveTarget, ()> {
    if let Some((_, parents)) = components.split_last() {
        let _ = ensure_directory_chain(root_descriptor, parents)?;
    }
    Ok(ActiveTarget::Other)
}

/// Applies mode and modification timestamps onto `target` via its open descriptor or parent handle.
pub(super) fn apply_attributes_to_target(
    target: &ActiveTarget,
    root_descriptor: &OwnedFd,
    attributes: &ArchiveHeaderData,
    mode_key: u32,
    modified_time_key: u32,
    flags: u64,
) {
    match target {
        ActiveTarget::File(file) => {
            apply_attributes_to_descriptor(file.as_raw_fd(), attributes, mode_key, modified_time_key, flags)
        }
        ActiveTarget::Directory(directory) => {
            apply_attributes_to_descriptor(directory.as_raw_fd(), attributes, mode_key, modified_time_key, flags)
        }
        ActiveTarget::RootDirectory => apply_attributes_to_descriptor(
            root_descriptor.as_raw_fd(),
            attributes,
            mode_key,
            modified_time_key,
            flags,
        ),
        ActiveTarget::Symlink { parent, name } => {
            if let Some((seconds, nanoseconds)) = attributes.timespec_for_key(modified_time_key) {
                let times = [
                    libc::timespec {
                        tv_sec: seconds as libc::time_t,
                        tv_nsec: nanoseconds as libc::c_long,
                    },
                    libc::timespec {
                        tv_sec: seconds as libc::time_t,
                        tv_nsec: nanoseconds as libc::c_long,
                    },
                ];
                unsafe {
                    libc::utimensat(
                        parent.as_raw_fd(),
                        name.as_ptr(),
                        times.as_ptr(),
                        libc::AT_SYMLINK_NOFOLLOW,
                    );
                }
            }
        }
        ActiveTarget::Other => {}
    }
}

/// Applies extended attributes onto `target` using its open file descriptor.
pub(super) fn apply_xat_to_target(
    target: &ActiveTarget,
    root_descriptor: &OwnedFd,
    blob: &ExtendedAttributeBlobData,
    flags: u64,
) {
    match target {
        ActiveTarget::File(file) => {
            let _ = blob.apply_to_descriptor(file.as_raw_fd(), flags);
        }
        ActiveTarget::Directory(directory) => {
            let _ = blob.apply_to_descriptor(directory.as_raw_fd(), flags);
        }
        ActiveTarget::RootDirectory => {
            let _ = blob.apply_to_descriptor(root_descriptor.as_raw_fd(), flags);
        }
        ActiveTarget::Symlink { .. } | ActiveTarget::Other => {}
    }
}

fn open_directory_component(parent_descriptor: i32, name: &CString) -> Result<OwnedFd, ()> {
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let descriptor = unsafe { libc::openat(parent_descriptor, name.as_ptr(), flags) };
    if descriptor >= 0 {
        return Ok(unsafe { OwnedFd::from_raw_fd(descriptor) });
    }
    let error = unsafe { *crate::apple_system::host_errno() };
    if error != libc::ENOENT {
        return Err(());
    }
    if unsafe { libc::mkdirat(parent_descriptor, name.as_ptr(), DEFAULT_DIRECTORY_MODE) } < 0 {
        let create_error = unsafe { *crate::apple_system::host_errno() };
        if create_error != libc::EEXIST {
            return Err(());
        }
    }
    let reopened = unsafe { libc::openat(parent_descriptor, name.as_ptr(), flags) };
    if reopened < 0 {
        return Err(());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(reopened) })
}

fn ensure_directory_chain(root_descriptor: &OwnedFd, components: &[CString]) -> Result<OwnedFd, ()> {
    let mut current = root_descriptor.try_clone().map_err(|_| ())?;
    for component in components {
        current = open_directory_component(current.as_raw_fd(), component)?;
    }
    Ok(current)
}

fn apply_attributes_to_descriptor(
    descriptor: i32,
    attributes: &ArchiveHeaderData,
    mode_key: u32,
    modified_time_key: u32,
    flags: u64,
) {
    if let Some(mode) = attributes.unsigned_for_key(mode_key) {
        let result = unsafe { libc::fchmod(descriptor, (mode as libc::mode_t) & MODE_PERMISSION_MASK) };
        if result < 0 && (flags & FLAG_IGNORE_NOT_PERMITTED == 0) {
            // Restricted filesystems may refuse chmod; keep extraction moving.
        }
    }
    if let Some((seconds, nanoseconds)) = attributes.timespec_for_key(modified_time_key) {
        let times = [
            libc::timespec {
                tv_sec: seconds as libc::time_t,
                tv_nsec: nanoseconds as libc::c_long,
            },
            libc::timespec {
                tv_sec: seconds as libc::time_t,
                tv_nsec: nanoseconds as libc::c_long,
            },
        ];
        unsafe {
            libc::futimens(descriptor, times.as_ptr());
        }
    }
}
