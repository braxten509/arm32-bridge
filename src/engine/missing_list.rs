//! The lasting list of phone and Apple functions that games ask for and nothing provides yet.
//!
//! One text file, added to by every run, so a gap a game hits is still known weeks later. Used by the
//! Android bridge (`runtime::stubs`) and the iPhone layer (`ios/src/loader/`, `ios/src/iphone_32bit/`).
//! Uses only the standard library, `libc` and `super::log`.
//!
//! Where the file is: iPhone games share one in Download/Game Bridge/logs. A converted 32-bit Android
//! game is an app of its own, so it keeps one in its own Android/data folder.
//! `tools/missing_functions.py` collects them all on the PC. Nothing is ever sent anywhere.
//!
//! The file is written by a thread of its own, so the game never waits for the disk: when something
//! new turns up, and when a call count reaches 10, 100, 1000 and so on. `save_now` writes the rest.
//!
//! Main parts, in order: `keep_in`, `needed`, `called` and `save_now`; then the file's place, its
//! rows, and reading, joining and writing it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex, MutexGuard, OnceLock, TryLockError};
use std::time::Duration;

use super::log;

pub const FILE_NAME: &str = "missing-functions.txt";

const HEADER: &str = "game\tkind\tname\tstate\tcalls\tfirst seen\tlast seen\tcalled from";
const COLUMNS: usize = 8;
const LOCK_TRIES: usize = 50;
const LOCK_WAIT: Duration = Duration::from_millis(2);

/// How badly a game wants the name: later ones replace earlier ones in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    /// The game says it can do without it.
    Optional,
    /// The game's program lists it as required.
    Needed,
    /// The game really used it.
    Used,
}

/// What kind of thing a name is, and the name.
type Key = (&'static str, String);

#[derive(Clone)]
struct Found {
    state: State,
    calls: u64,
    calls_saved: u64,
    called_from: String,
    changed: bool,
}

struct Row {
    state: State,
    calls: u64,
    first_seen: String,
    last_seen: String,
    called_from: String,
}

struct Place {
    file: PathBuf,
    game: String,
}

static FOUND: Mutex<BTreeMap<Key, Found>> = Mutex::new(BTreeMap::new());
static PLACE: OnceLock<Option<Place>> = OnceLock::new();
/// Held while the file is read and written again.
static FILE: Mutex<()> = Mutex::new(());

/// Keeps the list in `file` under the game's name. Only the first call counts, and it has to come
/// before the first save.
pub fn keep_in(file: &Path, game: &str) {
    let _ = PLACE.set(Some(Place {
        file: file.to_path_buf(),
        game: game.to_string(),
    }));
}

/// Notes names a program lists that nothing provides.
pub fn needed(kind: &'static str, state: State, names: impl IntoIterator<Item = String>) {
    let mut changed = false;
    {
        let mut found = lock(&FOUND);
        for name in names {
            let entry = found.entry((kind, name)).or_insert_with(|| Found::new(state));
            entry.state = entry.state.max(state);
            changed |= entry.changed;
        }
    }
    if changed {
        save_soon();
    }
}

/// Notes one call to something nothing provides. `called_from` is asked for the first time only,
/// with no lock held.
pub fn called(kind: &'static str, name: &str, called_from: impl FnOnce() -> String) {
    let calls = {
        let mut found = lock(&FOUND);
        let entry = found
            .entry((kind, name.to_string()))
            .or_insert_with(|| Found::new(State::Used));
        entry.state = State::Used;
        entry.calls += 1;
        entry.changed = true;
        entry.calls
    };
    if calls == 1 {
        let place = called_from();
        if let Some(entry) = lock(&FOUND).get_mut(&(kind, name.to_string())) {
            entry.called_from = place;
        }
    }
    if is_power_of_ten(calls) {
        save_soon();
    }
}

/// Writes what is not saved yet, for a game that is stopping. Gives up when a lock stays busy: the
/// stopping code may be what holds it.
pub fn save_now() {
    let Some(place) = place() else {
        return;
    };
    let Some(_file) = lock_briefly(&FILE) else {
        return;
    };
    let Some(found) = lock_briefly(&FOUND).map(|found| unsaved(&found)) else {
        return;
    };
    write_found(place, &found);
}

impl Found {
    fn new(state: State) -> Found {
        Found {
            state,
            calls: 0,
            calls_saved: 0,
            called_from: String::new(),
            changed: true,
        }
    }
}

impl State {
    fn text(self) -> &'static str {
        match self {
            State::Optional => "optional",
            State::Needed => "needed",
            State::Used => "used",
        }
    }

    fn from_text(text: &str) -> State {
        match text {
            "used" => State::Used,
            "needed" => State::Needed,
            _ => State::Optional,
        }
    }
}

fn place() -> Option<&'static Place> {
    PLACE.get_or_init(default_place).as_ref()
}

/// A converted Android game's own folder on the phone's shared storage; nowhere on the PC.
fn default_place() -> Option<Place> {
    let command = std::fs::read("/proc/self/cmdline").unwrap_or_default();
    let command = String::from_utf8_lossy(command.split(|&byte| byte == 0).next().unwrap_or_default()).into_owned();
    if !cfg!(target_os = "android") || command.contains('/') || !command.contains('.') {
        return None;
    }
    // "com.maker.game:second" is a second process of com.maker.game.
    let package = command.split(':').next().unwrap_or(&command).to_string();
    let storage = std::env::var("EXTERNAL_STORAGE").unwrap_or_else(|_| "/sdcard".to_string());
    Some(Place {
        file: PathBuf::from(format!("{storage}/Android/data/{package}/files/{FILE_NAME}")),
        game: package,
    })
}

/// Asks the list's own thread to write the file.
fn save_soon() {
    static ASK: OnceLock<Option<mpsc::Sender<()>>> = OnceLock::new();
    if place().is_none() {
        return;
    }
    let ask = ASK.get_or_init(|| {
        let (ask, asked) = mpsc::channel::<()>();
        std::thread::Builder::new()
            .name("missing-list".into())
            .spawn(move || {
                while asked.recv().is_ok() {
                    // Everything asked for meanwhile goes into one write.
                    while asked.try_recv().is_ok() {}
                    save();
                }
            })
            .ok()
            .map(|_| ask)
    });
    if let Some(ask) = ask {
        let _ = ask.send(());
    }
}

fn save() {
    if let Some(place) = place() {
        let _file = lock(&FILE);
        let found = unsaved(&lock(&FOUND));
        write_found(place, &found);
    }
}

fn unsaved(found: &BTreeMap<Key, Found>) -> Vec<(Key, Found)> {
    found
        .iter()
        .filter(|(_, entry)| entry.changed)
        .map(|(key, entry)| (key.clone(), entry.clone()))
        .collect()
}

/// Joins `found` into the file, then marks it saved. The caller holds `FILE`.
fn write_found(place: &Place, found: &[(Key, Found)]) {
    if found.is_empty() {
        return;
    }
    if let Err(error) = join_into_file(place, found) {
        static TOLD: AtomicBool = AtomicBool::new(false);
        if !TOLD.swap(true, Ordering::Relaxed) {
            log::line(&format!("missing list: can't write {}: {error}", place.file.display()));
        }
        return;
    }
    let Some(mut now) = lock_briefly(&FOUND) else {
        return;
    };
    for (key, saved) in found {
        if let Some(entry) = now.get_mut(key) {
            entry.calls_saved = saved.calls;
            entry.changed =
                entry.calls != saved.calls || entry.state != saved.state || entry.called_from != saved.called_from;
        }
    }
}

fn join_into_file(place: &Place, found: &[(Key, Found)]) -> std::io::Result<()> {
    let old = match std::fs::read(&place.file) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        // Never replace a list that is there but can't be read.
        Err(error) => return Err(error),
    };
    let text = joined(&old, &one_cell(&place.game), found, &today());
    if let Some(folder) = place.file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    // Written beside the list and then swapped in, so a crash never leaves half a list. Each process has its own
    // new file, as several iPhone games may run at once.
    let fresh = place.file.with_extension(format!("{}.new.txt", std::process::id()));
    std::fs::write(&fresh, text)?;
    std::fs::rename(&fresh, &place.file)
}

/// The file's text with this run's finds added to the rows of earlier runs.
fn joined(old: &str, game: &str, found: &[(Key, Found)], today: &str) -> String {
    let mut rows: BTreeMap<(String, String, String), Row> = BTreeMap::new();
    for line in old.lines().skip(1) {
        let cells: Vec<&str> = line.split('\t').collect();
        if cells.len() != COLUMNS {
            continue;
        }
        rows.insert(
            (cells[0].into(), cells[1].into(), cells[2].into()),
            Row {
                state: State::from_text(cells[3]),
                calls: cells[4].parse().unwrap_or(0),
                first_seen: cells[5].into(),
                last_seen: cells[6].into(),
                called_from: cells[7].into(),
            },
        );
    }
    for ((kind, name), entry) in found {
        let row = rows
            .entry((game.to_string(), kind.to_string(), one_cell(name)))
            .or_insert_with(|| Row {
                state: entry.state,
                calls: 0,
                first_seen: today.to_string(),
                last_seen: String::new(),
                called_from: String::new(),
            });
        row.state = row.state.max(entry.state);
        row.calls += entry.calls - entry.calls_saved;
        row.last_seen = today.to_string();
        if !entry.called_from.is_empty() {
            row.called_from = one_cell(&entry.called_from);
        }
    }
    let mut text = format!("{HEADER}\n");
    for ((game, kind, name), row) in &rows {
        text += &format!(
            "{game}\t{kind}\t{name}\t{}\t{}\t{}\t{}\t{}\n",
            row.state.text(),
            row.calls,
            row.first_seen,
            row.last_seen,
            row.called_from
        );
    }
    text
}

/// Text that stays inside one column of one line.
fn one_cell(text: &str) -> String {
    text.replace(['\t', '\n', '\r'], " ")
}

fn today() -> String {
    let mut text = [0u8; 16];
    let length = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut parts: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut parts);
        libc::strftime(text.as_mut_ptr().cast(), text.len(), c"%Y-%m-%d".as_ptr(), &parts)
    };
    String::from_utf8_lossy(&text[..length]).into_owned()
}

fn is_power_of_ten(number: u64) -> bool {
    number != 0 && 10u64.pow(number.ilog10()) == number
}

fn lock<Item>(mutex: &Mutex<Item>) -> MutexGuard<'_, Item> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn lock_briefly<Item>(mutex: &Mutex<Item>) -> Option<MutexGuard<'_, Item>> {
    (0..LOCK_TRIES).find_map(|_| match mutex.try_lock() {
        Ok(guard) => Some(guard),
        Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
        Err(TryLockError::WouldBlock) => {
            std::thread::sleep(LOCK_WAIT);
            None
        }
    })
}
