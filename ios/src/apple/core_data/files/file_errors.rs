//! The errors a game gets when something goes wrong with a file, with the numbers Apple gives them.
//!
//! Used by the file manager and file handles next to it, and by `core_data::{data, string}` when
//! they read or save a whole file. Uses `crate::apple::shared::counted` and
//! `crate::apple_system::io::apple_errno` (the system's error number); the sentences themselves are
//! in `services::extras`, which reads the details kept here.
//!
//! Main parts, in order: Apple's error numbers, `Doing` (what was tried), `file_error`,
//! `encoding_error`, `give` (hands an error to the game), and `save` (writes a whole file).

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::io::apple_errno;

const NO_SUCH_FILE: isize = 4;
const READ_FAILED: isize = 256;
const READ_NO_PERMISSION: isize = 257;
const READ_NO_SUCH_FILE: isize = 260;
const READ_WRONG_ENCODING: isize = 261;
const WRITE_FAILED: isize = 512;
const WRITE_NO_PERMISSION: isize = 513;
const WRITE_FILE_EXISTS: isize = 516;
const WRITE_WRONG_ENCODING: isize = 517;
const WRITE_NO_SPACE: isize = 640;
const WRITE_READ_ONLY_VOLUME: isize = 642;

/// What a game tried to do with a file.
#[derive(Clone, Copy)]
pub enum Doing<'a> {
    Reading,
    ListingFolder,
    Opening,
    Saving,
    /// Saving under another name first, then swapping it in.
    SavingSafely,
    Removing,
    Copying(&'a str),
    Moving(&'a str),
    Linking(&'a str),
}

impl<'a> Doing<'a> {
    fn reads(self) -> bool {
        matches!(self, Doing::Reading | Doing::ListingFolder)
    }

    /// The word Apple's details keep, which also picks the sentence.
    fn variant(self) -> Option<&'static str> {
        match self {
            Doing::ListingFolder | Doing::SavingSafely => Some("Folder"),
            Doing::Removing => Some("Remove"),
            Doing::Copying(_) => Some("Copy"),
            Doing::Moving(_) => Some("Move"),
            Doing::Linking(_) => Some("Link"),
            Doing::Reading | Doing::Opening | Doing::Saving => None,
        }
    }

    fn destination(self) -> Option<&'a str> {
        match self {
            Doing::Copying(to) | Doing::Moving(to) | Doing::Linking(to) => Some(to),
            _ => None,
        }
    }
}

/// The error for a file at `path` that could not be used because of `problem`.
pub fn file_error(doing: Doing, path: &str, problem: &io::Error) -> Id {
    let number = problem.raw_os_error().unwrap_or(match problem.kind() {
        io::ErrorKind::NotFound => libc::ENOENT,
        io::ErrorKind::AlreadyExists => libc::EEXIST,
        _ => libc::EINVAL,
    });
    let code = match (number, doing.reads()) {
        (libc::ENOENT, true) => READ_NO_SUCH_FILE,
        (libc::EACCES | libc::EPERM, true) => READ_NO_PERMISSION,
        (_, true) => READ_FAILED,
        (libc::ENOENT, false) => NO_SUCH_FILE,
        (libc::EACCES | libc::EPERM, false) => WRITE_NO_PERMISSION,
        (libc::EEXIST | libc::ENOTEMPTY, false) => WRITE_FILE_EXISTS,
        (libc::ENOSPC | libc::EDQUOT, false) => WRITE_NO_SPACE,
        (libc::EROFS, false) => WRITE_READ_ONLY_VOLUME,
        (_, false) => WRITE_FAILED,
    };
    crate::log!("file error {code} for {path}: {problem}");
    let text = string::hand_out(path);
    let mut details = vec![("NSFilePath", text)];
    if let Some(to) = doing.destination() {
        details.push(("NSSourceFilePathErrorKey", text));
        details.push(("NSDestinationFilePath", string::hand_out(to)));
    }
    if let Some(variant) = doing.variant() {
        details.push((
            "NSUserStringVariant",
            collections::array_autoreleased(&[string::hand_out(variant)]),
        ));
    }
    if !matches!(doing, Doing::Opening) {
        let link = runtime::send(runtime::class_named("NSURL"), "fileURLWithPath:", &[text]);
        details.push(("NSURL", link));
    }
    let system = made("NSPOSIXErrorDomain", apple_errno(number) as isize, &[]);
    details.push(("NSUnderlyingError", system));
    made("NSCocoaErrorDomain", code, &details)
}

/// The error for text that cannot be read or saved in the encoding the game named.
pub fn encoding_error(path: &str, encoding: usize, reading: bool) -> Id {
    let code = if reading {
        READ_WRONG_ENCODING
    } else {
        WRITE_WRONG_ENCODING
    };
    let details = [
        ("NSFilePath", string::hand_out(path)),
        ("NSStringEncoding", collections::number_int(encoding as i64)),
    ];
    made("NSCocoaErrorDomain", code, &details)
}

fn made(domain: &str, code: isize, details: &[(&str, Id)]) -> Id {
    let pairs: Vec<(Id, Id)> = details
        .iter()
        .filter(|(_, value)| *value != 0)
        .map(|(key, value)| (string::hand_out(key), *value))
        .collect();
    let info = if pairs.is_empty() {
        0
    } else {
        collections::dictionary_from(&pairs)
    };
    let class = runtime::class_named("NSError");
    let selector = "errorWithDomain:code:userInfo:";
    let error = runtime::send(class, selector, &[string::hand_out(domain), code as usize, info]);
    // The error holds the dictionary now.
    counted::release(info);
    error
}

/// Hands `error` to the game, if it asked for one.
pub fn give(place: *mut Id, error: Id) {
    if !place.is_null() {
        unsafe { *place = error };
    }
}

/// Saves a whole file; when that fails, says why in `error` and answers no.
///
/// `safely` keeps the old file until the new one is complete.
pub fn save(path: &str, bytes: &[u8], safely: bool, error: *mut Id) -> bool {
    save_with_options(path, bytes, safely, false, error)
}

pub(crate) fn save_with_options(path: &str, bytes: &[u8], safely: bool, exclusive: bool, error: *mut Id) -> bool {
    let result = if safely {
        stage_write(Path::new(path), bytes, exclusive, |_| Ok(()))
    } else if exclusive {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .and_then(|mut file| file.write_all(bytes))
    } else {
        std::fs::write(path, bytes)
    };
    match result {
        Ok(()) => true,
        Err(problem) => {
            let missing = problem.kind() == io::ErrorKind::NotFound;
            let doing = if safely && missing {
                Doing::SavingSafely
            } else {
                Doing::Saving
            };
            give(error, file_error(doing, path, &problem));
            false
        }
    }
}

/// Writes a whole file: the old one stays until the new one is complete.
pub fn save_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    stage_write(path, bytes, false, |_| Ok(()))
}

/// The same, and forced onto the disk before it takes the old one's place, so that a full disk is told.
pub fn save_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    stage_write(path, bytes, false, |written| fs::File::open(written)?.sync_all())?;
    // The new name too; not every folder can be synced, and the content is safe already.
    if let Some(folder) = path.parent() {
        let _ = fs::File::open(folder).and_then(|folder| folder.sync_all());
    }
    Ok(())
}

pub(super) fn stage_write(
    path: &Path,
    bytes: &[u8],
    exclusive: bool,
    prepare: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    loop {
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temporary = parent.join(format!(".gamebridge-write-{}-{sequence}", std::process::id()));
        if temporary == path {
            continue;
        }
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&temporary) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        // Not forced onto the disk: that can take a frame or more, and only a dead battery could tell.
        let result = file.write_all(bytes).and_then(|()| prepare(&temporary));
        drop(file);
        let publish = || {
            if exclusive {
                super::replacing::rename_with_flags(&temporary, path, super::replacing::KEEP_WHAT_IS_THERE)
            } else {
                fs::rename(&temporary, path)
            }
        };
        return result.and_then(|()| publish()).inspect_err(|_| {
            let _ = fs::remove_file(&temporary);
        });
    }
}
