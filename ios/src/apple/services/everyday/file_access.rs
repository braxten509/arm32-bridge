//! `NSFileCoordinator` and `NSFileAccessIntent`: in-process reader/writer file coordination.
//!
//! Used by `super::register`. Uses `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, described, object, properties}`, `crate::apple_objects::runtime`,
//! and `crate::apple_system::mach`.
//!
//! Readers share access to a path while writers hold exclusive access across the full accessor
//! callback. Multiple intents acquire locks in deterministic path order to prevent deadlocks,
//! file moves update waiting intent URLs, and invalid intents or cancellations deliver errors.
//!
//! Main parts, in order: constants and `PathLock`, global coordination registries, `register`,
//! intent factories, synchronous and queued coordination methods, and move/cancel handlers.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::Strong;
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};

const COCOA_ERROR_DOMAIN: &str = "NSCocoaErrorDomain";
const INVALID_URL_ERROR: isize = 258;
const USER_CANCELLED_ERROR: isize = 3072;

const INTENTS: &[Described] = &[Described {
    name: "NSFileAccessIntent",
    properties: &[("URL", Strong)],
    ..BARE
}];

#[derive(Default)]
struct LockState {
    readers: usize,
    writer: bool,
    waiting_writers: usize,
}

struct PathLock {
    state: Mutex<LockState>,
    changed: Condvar,
}

impl PathLock {
    fn new() -> Self {
        Self {
            state: Mutex::new(LockState::default()),
            changed: Condvar::new(),
        }
    }

    fn acquire(self: &Arc<Self>, exclusive: bool, coordinator: Id) -> Result<OwnedPathGuard, ()> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if exclusive {
            guard.waiting_writers += 1;
            while guard.writer || guard.readers > 0 {
                if is_cancelled(coordinator) {
                    guard.waiting_writers = guard.waiting_writers.saturating_sub(1);
                    self.changed.notify_all();
                    return Err(());
                }
                guard = self.changed.wait(guard).unwrap_or_else(PoisonError::into_inner);
            }
            guard.waiting_writers = guard.waiting_writers.saturating_sub(1);
            if is_cancelled(coordinator) {
                self.changed.notify_all();
                return Err(());
            }
            guard.writer = true;
        } else {
            while guard.writer || guard.waiting_writers > 0 {
                if is_cancelled(coordinator) {
                    return Err(());
                }
                guard = self.changed.wait(guard).unwrap_or_else(PoisonError::into_inner);
            }
            if is_cancelled(coordinator) {
                return Err(());
            }
            guard.readers += 1;
        }
        Ok(OwnedPathGuard {
            lock: Arc::clone(self),
            exclusive,
        })
    }
}

struct OwnedPathGuard {
    lock: Arc<PathLock>,
    exclusive: bool,
}

impl Drop for OwnedPathGuard {
    fn drop(&mut self) {
        let mut guard = self.lock.state.lock().unwrap_or_else(PoisonError::into_inner);
        if self.exclusive {
            guard.writer = false;
        } else {
            guard.readers = guard.readers.saturating_sub(1);
        }
        self.lock.changed.notify_all();
    }
}

struct WaitingIntent {
    group: u64,
    intent: Id,
    path: String,
}

static PATH_LOCKS: Mutex<Option<HashMap<String, Arc<PathLock>>>> = Mutex::new(None);
static WAITING_INTENTS: Mutex<Option<Vec<WaitingIntent>>> = Mutex::new(None);
static CANCELLED_COORDINATORS: Mutex<Option<HashSet<Id>>> = Mutex::new(None);
static NEXT_GROUP: AtomicU64 = AtomicU64::new(1);

/// Registers `NSFileAccessIntent` and the coordination methods of `NSFileCoordinator`.
pub(super) fn register() {
    describe(INTENTS);
    class_methods(
        runtime::class_named("NSFileAccessIntent"),
        &[
            ("readingIntentWithURL:options:", reading_intent as usize),
            ("writingIntentWithURL:options:", writing_intent as usize),
        ],
    );
    methods(
        runtime::class_named("NSFileCoordinator"),
        &[
            (
                "coordinateReadingItemAtURL:options:error:byAccessor:",
                coordinate_reading_one as usize,
            ),
            (
                "coordinateWritingItemAtURL:options:error:byAccessor:",
                coordinate_writing_one as usize,
            ),
            (
                "coordinateReadingItemAtURL:options:writingItemAtURL:options:error:byAccessor:",
                coordinate_read_write as usize,
            ),
            (
                "coordinateWritingItemAtURL:options:writingItemAtURL:options:error:byAccessor:",
                coordinate_write_write as usize,
            ),
            ("coordinateAccessWithIntents:queue:byAccessor:", with_intents as usize),
            (
                "prepareForReadingItemsAtURLs:options:writingItemsAtURLs:options:error:byAccessor:",
                prepare_batch as usize,
            ),
            ("itemAtURL:willMoveToURL:", item_will_or_did_move as usize),
            ("itemAtURL:didMoveToURL:", item_will_or_did_move as usize),
            ("itemAtURL:didChangeUbiquityAttributes:", noop_two as usize),
            ("cancel", cancel_coordinator as usize),
        ],
    );
    runtime::on_object_finished(coordinator_finished);
}

fn coordinator_finished(object: Id) {
    if let Some(set) = CANCELLED_COORDINATORS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        set.remove(&object);
    }
}

fn is_cancelled(coordinator: Id) -> bool {
    coordinator != 0
        && CANCELLED_COORDINATORS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_some_and(|set| set.contains(&coordinator))
}

fn path_lock_for(path: &str) -> Arc<PathLock> {
    let mut table = PATH_LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
    table
        .get_or_insert_with(HashMap::new)
        .entry(path.to_string())
        .or_insert_with(|| Arc::new(PathLock::new()))
        .clone()
}

fn normalize_path(raw: &str) -> String {
    let input = Path::new(raw);
    if let Ok(canonical) = std::fs::canonicalize(input) {
        return canonical.to_string_lossy().into_owned();
    }
    if let (Some(parent), Some(name)) = (input.parent(), input.file_name()) {
        if !parent.as_os_str().is_empty() {
            if let Ok(canonical_parent) = std::fs::canonicalize(parent) {
                return canonical_parent.join(name).to_string_lossy().into_owned();
            }
        }
    }
    let mut normalized = PathBuf::new();
    for component in input.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized.to_string_lossy().into_owned()
}

fn url_path(url: Id) -> Option<String> {
    if url == 0 {
        return None;
    }
    let path_object = runtime::send(url, "path", &[]);
    if path_object == 0 {
        return None;
    }
    let raw = string::get(path_object);
    if raw.is_empty() {
        None
    } else {
        Some(normalize_path(&raw))
    }
}

fn make_error(code: isize, message: &str) -> Id {
    let domain = counted::autorelease(string::make(COCOA_ERROR_DOMAIN));
    let key = counted::autorelease(string::make("NSLocalizedDescription"));
    let description = counted::autorelease(string::make(message));
    let info = counted::autorelease(collections::dictionary_from(&[(key, description)]));
    runtime::send(
        runtime::class_named("NSError"),
        "errorWithDomain:code:userInfo:",
        &[domain, code as usize, info],
    )
}

fn write_error(slot: *mut Id, error: Id) {
    if !slot.is_null() {
        // SAFETY: caller passed a valid out-error pointer when non-null.
        unsafe { *slot = error };
    }
}

fn acquire_paths(coordinator: Id, requests: &BTreeMap<String, bool>) -> Result<Vec<OwnedPathGuard>, Id> {
    if is_cancelled(coordinator) {
        return Err(make_error(
            USER_CANCELLED_ERROR,
            "The file coordination operation was cancelled.",
        ));
    }
    let mut guards = Vec::with_capacity(requests.len());
    for (path, &exclusive) in requests {
        let lock = path_lock_for(path);
        match lock.acquire(exclusive, coordinator) {
            Ok(guard) => guards.push(guard),
            Err(()) => {
                return Err(make_error(
                    USER_CANCELLED_ERROR,
                    "The file coordination operation was cancelled.",
                ));
            }
        }
    }
    Ok(guards)
}

// ----- NSFileAccessIntent -----

fn make_intent(class: Class, url: Id, options: usize, is_writing: bool) -> Id {
    let allocated = runtime::send(class, "alloc", &[]);
    let intent = counted::autorelease(runtime::send(allocated, "init", &[]));
    runtime::send(intent, "setURL:", &[url]);
    property_set(intent, "intentOptions", options as u64);
    property_set(intent, "intentIsWriting", u64::from(is_writing));
    intent
}

extern "C" fn reading_intent(class: Class, _: Sel, url: Id, options: usize) -> Id {
    make_intent(class, url, options, false)
}

extern "C" fn writing_intent(class: Class, _: Sel, url: Id, options: usize) -> Id {
    make_intent(class, url, options, true)
}

// ----- NSFileCoordinator -----

fn coordinate_one(coordinator: Id, link: Id, exclusive: bool, error: *mut Id, block: usize) {
    let Some(path) = url_path(link) else {
        write_error(
            error,
            make_error(INVALID_URL_ERROR, "Cannot coordinate access to a nil or invalid URL."),
        );
        return;
    };
    let mut requests = BTreeMap::new();
    requests.insert(path, exclusive);
    let guards = match acquire_paths(coordinator, &requests) {
        Ok(guards) => guards,
        Err(problem) => {
            write_error(error, problem);
            return;
        }
    };
    run(block, link, 0);
    drop(guards);
}

extern "C" fn coordinate_reading_one(this: Id, _: Sel, link: Id, _options: usize, error: *mut Id, block: usize) {
    coordinate_one(this, link, false, error, block);
}

extern "C" fn coordinate_writing_one(this: Id, _: Sel, link: Id, _options: usize, error: *mut Id, block: usize) {
    coordinate_one(this, link, true, error, block);
}

fn coordinate_two(
    coordinator: Id,
    first: Id,
    first_exclusive: bool,
    second: Id,
    second_exclusive: bool,
    error: *mut Id,
    block: usize,
) {
    let (Some(first_path), Some(second_path)) = (url_path(first), url_path(second)) else {
        write_error(
            error,
            make_error(INVALID_URL_ERROR, "Cannot coordinate access to a nil or invalid URL."),
        );
        return;
    };
    let mut requests = BTreeMap::new();
    requests
        .entry(first_path)
        .and_modify(|write| *write |= first_exclusive)
        .or_insert(first_exclusive);
    requests
        .entry(second_path)
        .and_modify(|write| *write |= second_exclusive)
        .or_insert(second_exclusive);
    let guards = match acquire_paths(coordinator, &requests) {
        Ok(guards) => guards,
        Err(problem) => {
            write_error(error, problem);
            return;
        }
    };
    run(block, first, second);
    drop(guards);
}

#[allow(clippy::too_many_arguments)]
extern "C" fn coordinate_read_write(
    this: Id,
    _: Sel,
    first: Id,
    _first_options: usize,
    second: Id,
    _second_options: usize,
    error: *mut Id,
    block: usize,
) {
    coordinate_two(this, first, false, second, true, error, block);
}

#[allow(clippy::too_many_arguments)]
extern "C" fn coordinate_write_write(
    this: Id,
    _: Sel,
    first: Id,
    _first_options: usize,
    second: Id,
    _second_options: usize,
    error: *mut Id,
    block: usize,
) {
    coordinate_two(this, first, true, second, true, error, block);
}

/// Known moves of the files a group of intents waits for; forgets the group when dropped.
struct WaitingGroup(u64);

impl WaitingGroup {
    fn new(waiting: &[(Id, String, bool)]) -> Self {
        let group = NEXT_GROUP.fetch_add(1, Ordering::Relaxed);
        let mut table = WAITING_INTENTS.lock().unwrap_or_else(PoisonError::into_inner);
        let entries = table.get_or_insert_with(Vec::new);
        entries.extend(waiting.iter().map(|(intent, path, _)| WaitingIntent {
            group,
            intent: *intent,
            path: path.clone(),
        }));
        WaitingGroup(group)
    }

    /// Where the intents' files are now, in the order they were given.
    fn paths(&self) -> Vec<String> {
        let table = WAITING_INTENTS.lock().unwrap_or_else(PoisonError::into_inner);
        let entries = table.iter().flatten().filter(|entry| entry.group == self.0);
        entries.map(|entry| entry.path.clone()).collect()
    }
}

impl Drop for WaitingGroup {
    fn drop(&mut self) {
        let mut table = WAITING_INTENTS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entries) = table.as_mut() {
            entries.retain(|entry| entry.group != self.0);
        }
    }
}

/// Waits for all the files. One that moved meanwhile is waited for again at its new place; once access is
/// given, moves no longer change the intents, as with Apple.
fn acquire_waiting(coordinator: Id, waiting: &mut [(Id, String, bool)]) -> Result<Vec<OwnedPathGuard>, Id> {
    let group = WaitingGroup::new(waiting);
    loop {
        let mut requests: BTreeMap<String, bool> = BTreeMap::new();
        for (_, path, is_writing) in waiting.iter() {
            *requests.entry(path.clone()).or_default() |= *is_writing;
        }
        let guards = acquire_paths(coordinator, &requests)?;
        let paths = group.paths();
        if waiting.iter().map(|(_, path, _)| path).eq(&paths) {
            return Ok(guards);
        }
        for ((_, path, _), moved) in waiting.iter_mut().zip(paths) {
            *path = moved;
        }
    }
}

fn execute_intents(coordinator: Id, kept_intents: Vec<Id>, copied_block: usize) {
    let mut waiting: Vec<(Id, String, bool)> = Vec::with_capacity(kept_intents.len());
    let mut problem: Id = 0;

    for &intent in &kept_intents {
        let url = runtime::send(intent, "URL", &[]);
        let Some(path) = url_path(url) else {
            problem = make_error(
                INVALID_URL_ERROR,
                "An NSFileAccessIntent has a nil or invalid file URL.",
            );
            break;
        };
        let is_writing = property_get(intent, "intentIsWriting").unwrap_or(0) != 0;
        waiting.push((intent, path, is_writing));
    }

    if problem != 0 {
        for intent in kept_intents {
            counted::release(intent);
        }
        invoke_error_block(copied_block, problem);
        mach::block_release(copied_block as *mut BlockHeader);
        return;
    }

    let guards = match acquire_waiting(coordinator, &mut waiting) {
        Ok(guards) => guards,
        Err(cancel_error) => {
            for intent in kept_intents {
                counted::release(intent);
            }
            invoke_error_block(copied_block, cancel_error);
            mach::block_release(copied_block as *mut BlockHeader);
            return;
        }
    };

    invoke_error_block(copied_block, 0);
    for intent in kept_intents {
        counted::release(intent);
    }
    drop(guards);
    mach::block_release(copied_block as *mut BlockHeader);
}

extern "C" fn with_intents(this: Id, _: Sel, intents: Id, queue: Id, accessor: usize) {
    if accessor == 0 {
        return;
    }
    let copied = mach::block_copy(accessor as *mut BlockHeader) as usize;
    let items = if intents == 0 {
        Vec::new()
    } else {
        collections::array_items(intents)
    };
    let mut kept_intents = Vec::with_capacity(items.len());
    for intent in items {
        if intent != 0 {
            counted::keep(intent);
            kept_intents.push(intent);
        }
    }
    if queue == 0 {
        execute_intents(this, kept_intents, copied);
        return;
    }
    counted::keep(this);
    let wrapper = mach::closure_block(Box::new(move || {
        execute_intents(this, kept_intents, copied);
        counted::release(this);
    }));
    runtime::send(queue, "addOperationWithBlock:", &[wrapper]);
    mach::block_release(wrapper as *mut BlockHeader);
}

#[allow(clippy::too_many_arguments)]
extern "C" fn prepare_batch(
    this: Id,
    _: Sel,
    reading: Id,
    _reading_options: usize,
    writing: Id,
    _writing_options: usize,
    error: *mut Id,
    batch_accessor: usize,
) {
    if batch_accessor == 0 {
        return;
    }
    let mut requests: BTreeMap<String, bool> = BTreeMap::new();
    for (list, exclusive) in [(reading, false), (writing, true)] {
        if list == 0 {
            continue;
        }
        for url in collections::array_items(list) {
            let Some(path) = url_path(url) else {
                write_error(
                    error,
                    make_error(INVALID_URL_ERROR, "Cannot coordinate access to a nil or invalid URL."),
                );
                return;
            };
            requests
                .entry(path)
                .and_modify(|write| *write |= exclusive)
                .or_insert(exclusive);
        }
    }
    let guards = match acquire_paths(this, &requests) {
        Ok(guards) => guards,
        Err(problem) => {
            write_error(error, problem);
            return;
        }
    };
    let held = Arc::new(Mutex::new(Some(guards)));
    let held_for_done = Arc::clone(&held);
    let done = mach::closure_block(Box::new(move || {
        if let Ok(mut locked) = held_for_done.lock() {
            locked.take();
        }
    }));
    // SAFETY: `batch_accessor` takes one `void (^)(void)` completion block.
    let invoke: extern "C" fn(usize, usize) =
        unsafe { std::mem::transmute((*(batch_accessor as *const BlockHeader)).invoke) };
    invoke(batch_accessor, done);
    mach::block_release(done as *mut BlockHeader);
}

extern "C" fn item_will_or_did_move(_: Id, _: Sel, old_url: Id, new_url: Id) {
    let (Some(old_path), Some(new_path)) = (url_path(old_url), url_path(new_url)) else {
        return;
    };
    let old_prefix = format!("{old_path}/");
    let updates: Vec<(Id, Option<String>)> = {
        let mut table = WAITING_INTENTS.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(entries) = table.as_mut() else {
            return;
        };
        let mut matches = Vec::new();
        for entry in entries.iter_mut() {
            if entry.path == old_path {
                entry.path = new_path.clone();
                counted::keep(entry.intent);
                matches.push((entry.intent, None));
            } else if let Some(suffix) = entry.path.strip_prefix(&old_prefix) {
                let updated_path = format!("{new_path}/{suffix}");
                entry.path = updated_path.clone();
                counted::keep(entry.intent);
                matches.push((entry.intent, Some(updated_path)));
            }
        }
        matches
    };
    for (intent, maybe_subpath) in updates {
        let target_url = match maybe_subpath {
            None => new_url,
            Some(updated_path) => {
                let path_string = counted::autorelease(string::make(&updated_path));
                runtime::send(runtime::class_named("NSURL"), "fileURLWithPath:", &[path_string])
            }
        };
        runtime::send(intent, "setURL:", &[target_url]);
        counted::release(intent);
    }
}

extern "C" fn cancel_coordinator(this: Id, _: Sel) {
    if this == 0 {
        return;
    }
    CANCELLED_COORDINATORS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashSet::new)
        .insert(this);
    let locks: Vec<Arc<PathLock>> = {
        let table = PATH_LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
        table
            .as_ref()
            .map_or_else(Vec::new, |map| map.values().cloned().collect())
    };
    for lock in locks {
        let _guard = lock.state.lock().unwrap_or_else(PoisonError::into_inner);
        lock.changed.notify_all();
    }
}

extern "C" fn noop_two(_: Id, _: Sel, _first: Id, _second: Id) {}

fn invoke_error_block(block: usize, error: Id) {
    if block == 0 {
        return;
    }
    // SAFETY: Apple's `byAccessor:` block takes one `NSError *` argument (nil on success).
    let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    invoke(block, error);
}

fn run(block: usize, first: Id, second: Id) {
    if block == 0 {
        return;
    }
    // SAFETY: the caller hands over a block that takes one or two links; one more argument does no harm.
    let invoke: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    invoke(block, first, second);
}
