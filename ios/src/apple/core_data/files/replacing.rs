//! Putting one file or folder in the place of another, so that there is always a whole one.
//!
//! Used by `super::file_manager_extras` (`replaceItemAtURL:…`), `super::file_manager` (moves) and
//! `super::file_errors` (saves that must not replace). Uses Linux's `renameat2`.
//!
//! Main parts, in order: `replace_file`, its backup, `rename_with_flags`, and what stands in for it on
//! storage that knows only plain renames.

use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::file_manager_extras::copy_tree;

/// Linux's `RENAME_NOREPLACE` and `RENAME_EXCHANGE`.
pub(super) const KEEP_WHAT_IS_THERE: u32 = 1;
const SWAP_THE_TWO: u32 = 2;

/// Puts `replacement` in the place of `original`; without an original it just moves there.
///
/// The original first goes to a file named `backup` if one is wanted.
pub(super) fn replace_file(
    original: &Path,
    replacement: &Path,
    backup: &str,
    keep_backup: bool,
) -> std::io::Result<()> {
    use std::io::ErrorKind;
    use std::os::unix::fs::MetadataExt;

    let new = fs::symlink_metadata(replacement)?;
    let old = match fs::symlink_metadata(original) {
        Err(problem) if problem.kind() == ErrorKind::NotFound => {
            return rename_with_flags(replacement, original, KEEP_WHAT_IS_THERE);
        }
        old => old?,
    };
    if (new.dev(), new.ino()) == (old.dev(), old.ino()) {
        return Err(ErrorKind::InvalidInput.into());
    }
    let backup = if backup.is_empty() {
        None
    } else {
        let name = Path::new(backup);
        if name.file_name() != Some(name.as_os_str()) || name == "." || name == ".." {
            return Err(ErrorKind::InvalidInput.into());
        }
        let target = original.with_file_name(name);
        if fs::symlink_metadata(&target).is_ok_and(|metadata| {
            let backup = (metadata.dev(), metadata.ino());
            backup == (old.dev(), old.ino()) || backup == (new.dev(), new.ino())
        }) {
            return Err(ErrorKind::InvalidInput.into());
        }
        Some(target)
    };
    // The exclusive directory keeps an interrupted backup copy away from the named backup.
    if let Some(target) = &backup {
        let folder = backup_folder(original.parent().ok_or(ErrorKind::InvalidInput)?)?;
        let staged = folder.join("item");
        let result =
            copy_tree(original, &staged).and_then(|()| match rename_with_flags(&staged, target, KEEP_WHAT_IS_THERE) {
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                    rename_with_flags(&staged, target, SWAP_THE_TWO)
                }
                result => result,
            });
        let _ = fs::remove_dir_all(&folder);
        result?;
    }
    if old.is_dir() || new.is_dir() {
        // A plain rename cannot replace a nonempty directory.
        rename_with_flags(original, replacement, SWAP_THE_TWO)?;
        remove_replaced(replacement, old.is_dir());
    } else {
        fs::rename(replacement, original)?;
    }
    if let Some(backup) = backup.filter(|_| !keep_backup) {
        remove_replaced(&backup, old.is_dir());
    }
    Ok(())
}

fn remove_replaced(path: &Path, directory: bool) {
    let result = if directory {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    if let Err(error) = result {
        crate::log!("NSFileManager: replaced item left at {}: {error}", path.display());
    }
}

fn backup_folder(parent: &Path) -> std::io::Result<PathBuf> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
    loop {
        let number = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let folder = parent.join(format!(".gamebridge-backup-{}-{number}", std::process::id()));
        match fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

/// Renames without replacing what is there (`KEEP_WHAT_IS_THERE`), or swaps the two (`SWAP_THE_TWO`).
pub(super) fn rename_with_flags(source_path: &Path, destination_path: &Path, flags: u32) -> std::io::Result<()> {
    let source = CString::new(source_path.as_os_str().as_bytes())?;
    let destination = CString::new(destination_path.as_os_str().as_bytes())?;
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            destination.as_ptr(),
            flags,
        )
    };
    if result == 0 {
        return Ok(());
    }
    let problem = std::io::Error::last_os_error();
    match problem.raw_os_error() {
        Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP) => rename_in_steps(source_path, destination_path, flags),
        _ => Err(problem),
    }
}

/// What `rename_with_flags` does on shared storage, which knows only plain renames.
fn rename_in_steps(source: &Path, destination: &Path, flags: u32) -> std::io::Result<()> {
    if flags == SWAP_THE_TWO {
        let aside = backup_folder(destination.parent().ok_or(std::io::ErrorKind::InvalidInput)?)?;
        let kept = aside.join("item");
        let result = fs::rename(destination, &kept).and_then(|()| {
            fs::rename(source, destination).inspect_err(|_| {
                let _ = fs::rename(&kept, destination);
            })?;
            fs::rename(&kept, source)
        });
        let _ = fs::remove_dir(&aside);
        return result;
    }
    let metadata = fs::symlink_metadata(source)?;
    if metadata.is_dir() {
        // `mkdir` atomically claims the destination name; renaming onto an empty dir replaces it.
        fs::create_dir(destination)?;
        return fs::rename(source, destination).inspect_err(|_| {
            let _ = fs::remove_dir(destination);
        });
    }
    match fs::hard_link(source, destination) {
        Ok(()) => fs::remove_file(source),
        Err(problem) if problem.kind() == std::io::ErrorKind::AlreadyExists => Err(problem),
        Err(problem)
            if matches!(
                problem.raw_os_error(),
                Some(libc::EPERM | libc::EOPNOTSUPP | libc::ENOSYS | libc::EMLINK | libc::EINVAL)
            ) =>
        {
            if fs::symlink_metadata(destination).is_ok() {
                return Err(std::io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(source, destination)
        }
        Err(problem) => Err(problem),
    }
}
