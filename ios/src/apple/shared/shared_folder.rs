//! The folder apps of one maker share: app group containers, shared keychain groups and named pasteboards.
//!
//! Used by the file manager, user defaults, the keychain, the pasteboard, app extensions and Darwin notifications.
//! Uses `entitlements` (the maker's proven team), the app's `Info.plist` and, for one writer at a time, a lock file.
//!
//! Each running app is a process of its own, so everything here is in files. A lock (`flock`, which a process
//! that dies gives up by itself) is tried for a short while; after that the file is busy and nothing is written:
//! an app that starts never hangs on another one.
//!
//! Backups take an app's home folder. So the app notes which shared folders it used, the backup stores a copy of
//! them under `Library/gamebridge-shared`, and a restored copy takes the shared folder's place at its next use.
//!
//! Main parts, in order: whose folder, the paths, restored copies, and the lock and safe writing.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::entitlements;
use crate::apple::core_data::foundation;
use crate::apple_system::libc::arc4random;
use crate::loader;

/// Names the folder shared by all apps; the phone app sets it.
const FOLDER_SETTING: &str = "IOS_SHARED_FOLDER";
/// In the app's home: the ID of an installation whose maker is not proven, and its length in letters.
const INSTALLATION: &str = "Library/gamebridge-install-id";
const ID_LENGTH: usize = 32;
/// In the app's home: the shared folders it has used, one relative path a line.
const USED_LIST: &str = "Library/gamebridge-shared.txt";
/// In the app's home: where a restored backup puts its copies of shared folders.
const RESTORED: &str = "Library/gamebridge-shared";
/// Where a shared folder waits while a restored copy takes its place. No scope has such a name, so it is no
/// group's, keychain's or pasteboard's.
const ASIDE: &str = ".replaced";
/// How long a lock is tried for before the file counts as busy.
const LOCK_WAIT: Duration = Duration::from_secs(2);
const LOCK_PAUSE: Duration = Duration::from_millis(5);

/// The `.app` folder of an extension that is running, `None` in the app itself.
pub fn containing_folder() -> Option<PathBuf> {
    let folder = PathBuf::from(loader::try_app_folder()?);
    if folder.extension()? != "appex" {
        return None;
    }
    Some(folder.parent()?.parent()?.to_path_buf())
}

/// Who may share: every app of the maker's proven team. Without proof, only this installed app and its
/// extensions, under an ID Game Bridge gives it, never under a name the app states itself.
pub fn scope() -> String {
    match entitlements::proven_team() {
        Some(team) => team.to_string(),
        None => installation().to_string(),
    }
}

/// This installation's own ID, kept in the app's home: made once, then read by the app and its extensions.
fn installation() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| {
        let file = app_home().join(INSTALLATION);
        let kept = || {
            let text = std::fs::read_to_string(&file).ok()?;
            let whole = text.len() == ID_LENGTH && text.bytes().all(|byte| byte.is_ascii_hexdigit());
            whole.then(|| format!("local-{text}"))
        };
        if let Some(id) = kept() {
            return id;
        }
        let made = random_name();
        // Written whole beside its place, then linked there: of two processes at once, the first one's stays.
        let part = file.with_extension(format!("{}.part", std::process::id()));
        if write_atomically(&part, made.as_bytes(), 0o600).is_ok() {
            let _ = std::fs::hard_link(&part, &file);
            let _ = std::fs::remove_file(&part);
        }
        kept().unwrap_or_else(|| {
            crate::log!("shared data: the app's home can't be written; what is shared lasts for this run only");
            format!("local-{made}")
        })
    })
}

fn random_name() -> String {
    (0..ID_LENGTH / 8).map(|_| format!("{:08x}", arc4random())).collect()
}

/// A name as one file name that can't leave its folder.
pub fn safe(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|character| match character {
            '/' | '\\' | '\0' => '_',
            other => other,
        })
        .take(180)
        .collect();
    match clean.as_str() {
        "" | "." | ".." => "_".to_string(),
        _ => clean,
    }
}

/// Whether the phone app runs this, where several processes share the folder.
pub fn on_phone() -> bool {
    std::env::var_os(FOLDER_SETTING).is_some()
}

pub fn root() -> PathBuf {
    match std::env::var_os(FOLDER_SETTING) {
        Some(folder) => PathBuf::from(folder),
        None => {
            let home = PathBuf::from(foundation::home());
            home.parent().unwrap_or(&home).join("gamebridge-shared")
        }
    }
}

/// Where `name` of a kind ("groups", "keychain", "pasteboards") lies for this app's scope.
pub fn path(kind: &str, name: &str) -> PathBuf {
    root().join(scope()).join(kind).join(safe(name))
}

/// As `path`, for what a backup must keep: it is noted, and a restored copy is put in place first.
pub fn kept_path(kind: &str, name: &str) -> PathBuf {
    let relative = format!("{}/{kind}/{}", scope(), safe(name));
    let shared = root().join(&relative);
    static NOTED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut noted = NOTED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if noted.contains(&relative) {
        return shared;
    }
    let home = app_home();
    // Busy: asked again at the next use, so that the restored copy is not lost.
    if adopt(&home.join(RESTORED).join(&relative), &relative) {
        note(&home.join(USED_LIST), &relative);
        noted.push(relative);
    }
    shared
}

/// The app's own home. An extension's home lies inside it, at `Library/gamebridge-extensions/<name>`.
fn app_home() -> PathBuf {
    let home = PathBuf::from(foundation::home());
    let outer = containing_folder().and_then(|_| home.ancestors().nth(3).map(Path::to_path_buf));
    outer.unwrap_or(home)
}

/// Puts a restored copy where the shared folder or file `relative` is.
///
/// It takes the place of what is there. `false` when another process is busy with a swap.
///
/// What is there waits aside until the copy is in place, so a swap that is interrupted loses neither: `settle`
/// puts it back, and the copy is tried again.
fn adopt(restored: &Path, relative: &str) -> bool {
    let root = root();
    let aside = root.join(ASIDE).join(relative);
    if !restored.exists() && !aside.exists() {
        return true;
    }
    let Some(_held) = lock(&root.join(ASIDE)) else {
        return false;
    };
    let shared = root.join(relative);
    settle(&aside, &shared);
    if !restored.exists() {
        return true;
    }
    for folder in [shared.parent(), aside.parent()].into_iter().flatten() {
        let _ = std::fs::create_dir_all(folder);
    }
    match std::fs::rename(&shared, &aside) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            crate::log!("shared data: what is there can't be moved for the restored copy: {error}");
            return false;
        }
        _ => {}
    }
    if let Err(error) = std::fs::rename(restored, &shared) {
        crate::log!("shared data: the restored copy could not be put in place: {error}");
    }
    settle(&aside, &shared);
    true
}

/// What is aside of a swap: put back when nothing took its place, else done with.
fn settle(aside: &Path, shared: &Path) {
    if !aside.exists() {
        return;
    }
    if shared.exists() {
        let _ = std::fs::remove_dir_all(aside);
        let _ = std::fs::remove_file(aside);
    } else if let Err(error) = std::fs::rename(aside, shared) {
        crate::log!("shared data: what a swap set aside can't be put back: {error}");
    }
}

/// Puts right what an interrupted swap left, at a start and before anything reads a shared folder.
pub fn finish_swaps() {
    let root = root();
    let aside = root.join(ASIDE);
    if !aside.is_dir() {
        return;
    }
    let Some(_held) = lock(&aside) else { return };
    let inside = |folder: &Path| -> Vec<PathBuf> {
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
        entries.map(|entry| entry.path()).collect()
    };
    // As they lie in the shared folder: scope, kind, name.
    for item in inside(&aside)
        .iter()
        .flat_map(|scope| inside(scope))
        .flat_map(|kind| inside(&kind))
    {
        if let Ok(relative) = item.strip_prefix(&aside) {
            settle(&item, &root.join(relative));
        }
    }
}

fn note(list: &Path, relative: &str) {
    let known = std::fs::read_to_string(list).unwrap_or_default();
    if known.lines().any(|line| line == relative) {
        return;
    }
    if let Some(folder) = list.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let _ = write_atomically(list, format!("{known}{relative}\n").as_bytes(), 0o600);
}

/// A lock held until it is dropped, when its file is closed.
pub struct Held {
    _locked: File,
}

/// Takes the lock beside `file`, trying for up to `LOCK_WAIT`. `None`: it is busy.
pub fn lock(file: &Path) -> Option<Held> {
    lock_for(file, LOCK_WAIT)
}

/// Takes the lock beside `file`, trying at least once and for up to `wait_limit`.
pub fn lock_for(file: &Path, wait_limit: Duration) -> Option<Held> {
    let mut name = file.as_os_str().to_os_string();
    name.push(".lock");
    let name = PathBuf::from(name);
    if let Some(folder) = name.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let opened = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&name)
        .inspect_err(|error| crate::log!("shared data: no lock for {}: {error}", file.display()))
        .ok()?;
    let until = Instant::now() + wait_limit;
    loop {
        // SAFETY: the descriptor is open; the call takes no memory of ours.
        if unsafe { libc::flock(opened.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Some(Held { _locked: opened });
        }
        if Instant::now() >= until {
            crate::log!("shared data: {} stays locked; it is busy", file.display());
            return None;
        }
        std::thread::sleep(LOCK_PAUSE);
    }
}

/// Writes beside `file` and renames over it, so a reader always finds a whole file.
pub fn write_atomically(file: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut name = file.as_os_str().to_os_string();
    name.push(format!(".{}.part", std::process::id()));
    let temporary = PathBuf::from(name);
    let _ = std::fs::remove_file(&temporary);
    let mut made = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&temporary)?;
    made.write_all(bytes)?;
    drop(made);
    std::fs::rename(&temporary, file)
}

/// What tells whether a file another process writes has changed: its time, length and file number.
pub fn stamp(file: &Path) -> (i64, i64, u64, u64) {
    use std::os::unix::fs::MetadataExt;
    match std::fs::metadata(file) {
        Ok(found) => (found.mtime(), found.mtime_nsec(), found.len(), found.ino()),
        Err(_) => (0, 0, 0, 0),
    }
}
