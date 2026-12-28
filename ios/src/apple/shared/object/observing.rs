//! Key-Value Observing (KVO) registry, key-path tracking, and change delivery for `NSObject`.
//!
//! Used by `super` (registered on `NSObject`), `super::coding`, `crate::apple_objects::runtime`,
//! `crate::apple::shared::counted`, framework classes calling `kvo_notify`, and the 32-bit bridge.
//! Uses `crate::apple_objects::runtime`, `crate::apple::shared::bridge_hooks`, and `crate::fw`.
//!
//! Instead of Apple's runtime isa-swizzling, message dispatchers ask `observed_setter_key` before
//! invoking a setter; multi-segment key paths and `+keyPathsForValuesAffecting<Key>` dependencies
//! are followed automatically and re-linked after every change.
//!
//! Main parts, in order: imports and KVO constants, observer types and global/thread-local state,
//! public KVO queries and change notifications, `NSObject` Objective-C handlers, and private
//! dependency/delivery helpers.

#[cfg(feature = "own_tests")]
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use crate::apple::shared::game_objects::note_named;
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

use super::{capitalized, exception_named};

/// `NSKeyValueObservingOptions` flags.
const OPTION_NEW: usize = 1;
const OPTION_OLD: usize = 2;
const OPTION_INITIAL: usize = 4;
const OPTION_PRIOR: usize = 8;
/// `NSKeyValueChangeSetting` kind value stored in KVO change dictionaries.
const CHANGE_KIND_SETTING: i64 = 1;
/// Guard against circular `+keyPathsForValuesAffecting<Key>` chains.
const MAX_DEPENDENCY_DEPTH: usize = 8;
/// Maximum number of indirect key-path notifications logged once per process.
const KEY_PATH_LOG_LIMIT: usize = 5;
/// Bitmask extracting an Objective-C `BOOL` byte from a register return value.
const BOOL_BYTE_MASK: usize = 0xFF;

/// A single `-willChangeValueForKey:` entry waiting on this thread for `-didChangeValueForKey:`.
type PendingChange = (Id, String, Vec<(u64, Id)>);

#[derive(Clone)]
struct KeyObserver {
    /// Distinguishes this registration from an otherwise identical one.
    serial: u64,
    object: Id,
    path: String,
    observer: Id,
    options: usize,
    context: usize,
    /// Objects along `path` starting at `object` (shorter when an intermediate key is nil).
    chain: Vec<Id>,
    /// Dependent `(object, key)` pairs discovered via `+keyPathsForValuesAffecting<Key>`.
    extra: Vec<(Id, String)>,
}

impl KeyObserver {
    fn keys(&self) -> impl Iterator<Item = &str> {
        self.path.split('.')
    }

    /// Every `(object, key)` link whose change counts as a change of this key path.
    fn links(&self) -> impl Iterator<Item = (Id, &str)> {
        self.chain
            .iter()
            .copied()
            .zip(self.keys())
            .chain(self.extra.iter().map(|(target, key)| (*target, key.as_str())))
    }

    /// Reports whether `key` of `object` is a watched link of this key path.
    fn watches(&self, object: Id, key: &str) -> bool {
        self.links()
            .any(|(target, link_key)| target == object && link_key == key)
    }
}

struct Observing {
    observers: Vec<KeyObserver>,
    /// Observed setter names (`setFoo:`, `_setFoo:`), indexed by string and selector.
    setters: BTreeSet<String>,
    setter_selectors: BTreeSet<Sel>,
    /// Reference counts of watched links per setter name.
    setter_counts: BTreeMap<String, usize>,
    /// Reference counts of watched links per object so unobserved targets skip scanning.
    link_objects: BTreeMap<Id, usize>,
    next_serial: u64,
}

/// Counts how many times a newly observed setter selector was added (invalidates 32-bit lanes).
pub static SETTERS_ADDED: AtomicU64 = AtomicU64::new(0);

static OBSERVING: Mutex<Observing> = Mutex::new(Observing {
    observers: Vec::new(),
    setters: BTreeSet::new(),
    setter_selectors: BTreeSet::new(),
    setter_counts: BTreeMap::new(),
    link_objects: BTreeMap::new(),
    next_serial: 0,
});

/// Total active KVO registrations so message dispatch skips locking at zero.
static OBSERVER_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Keys a class and those made from it tell of inside their own setters.
static TOLD_BY_CLASS: Mutex<Vec<(Class, &'static [&'static str])>> = Mutex::new(Vec::new());

thread_local! {
    /// Pending `-willChangeValueForKey:` changes on this thread (matches Apple's per-thread stack).
    static PENDING: RefCell<Vec<PendingChange>> = const { RefCell::new(Vec::new()) };
}

#[cfg(feature = "own_tests")]
thread_local! {
    /// Counts how often this thread scanned the full observer list for a setter (used by tests).
    pub(super) static WALKS: Cell<usize> = const { Cell::new(0) };
}

/// Counts KVO registrations naming `object` as either observer or observed target.
pub fn kvo_registrations_naming(object: Id) -> usize {
    observing()
        .observers
        .iter()
        .filter(|watcher| watcher.observer == object || watcher.object == object)
        .count()
}

/// Reports whether any KVO observer is currently registered (cheap fast-path check).
pub fn kvo_active() -> bool {
    OBSERVER_COUNT.load(Ordering::Relaxed) != 0
}

/// Reports whether `selector` is the setter of any currently observed key on any object.
pub fn is_observed_setter(selector: Sel) -> bool {
    kvo_active() && observing().setter_selectors.contains(&selector)
}

/// Returns the observed key when `selector` is an auto-notifying setter for an observed link on `object`.
pub fn observed_setter_key(object: Id, selector: &str) -> Option<String> {
    if !kvo_active() || !(selector.starts_with("set") || selector.starts_with("_set")) {
        return None;
    }
    let key = {
        let state = observing();
        if !state.setters.contains(selector) || !state.link_objects.contains_key(&object) {
            return None;
        }
        #[cfg(feature = "own_tests")]
        WALKS.with(|walks| walks.set(walks.get() + 1));
        let found = state
            .observers
            .iter()
            .flat_map(|watcher| watcher.links())
            .find(|(target, link_key)| *target == object && setter_names(link_key).iter().any(|name| name == selector))
            .map(|(_, link_key)| link_key.to_string());
        found?
    };
    notifies_automatically(object, &key).then_some(key)
}

/// Logs traced KVO paths that still point through a 32-bit game object being deallocated.
pub fn kvo_object_gone(object: Id) {
    if !kvo_active() {
        return;
    }
    let hits: Vec<(String, Vec<Id>)> = observing()
        .observers
        .iter()
        .filter(|watcher| watcher.links().any(|(target, _)| target == object))
        .map(|watcher| (watcher.path.clone(), watcher.chain.clone()))
        .collect();
    for (path, chain) in hits {
        if kvo_trace(&path) {
            crate::log!(
                "KVO trace: {object:#x} deallocated while {path} follows {}",
                describe_chain(&chain)
            );
        }
    }
}

/// Drops the registrations on an object being destroyed (on Apple they live with the object)
/// and cuts the key paths that run through it, so a new object at its address is not watched.
pub fn kvo_forget_object(object: Id) {
    if !kvo_active() {
        return;
    }
    let mut guard = observing();
    let state = &mut *guard;
    let mut index = 0;
    while index < state.observers.len() {
        if state.observers[index].object == object {
            let removed = state.observers.remove(index);
            count_setters(state, link_setters(&removed), false);
            count_links(state, link_objects(&removed), false);
            continue;
        }
        let entry = &mut state.observers[index];
        index += 1;
        if !entry.links().any(|(target, _)| target == object) {
            continue;
        }
        let setters_before = link_setters(entry);
        let objects_before = link_objects(entry);
        if let Some(position) = entry.chain.iter().position(|&target| target == object) {
            entry.chain.truncate(position);
        }
        entry.extra.retain(|&(target, _)| target != object);
        let setters_after = link_setters(entry);
        let objects_after = link_objects(entry);
        count_setters(state, setters_before, false);
        count_setters(state, setters_after, true);
        count_links(state, objects_before, false);
        count_links(state, objects_after, true);
    }
}

/// Implements `-willChangeValueForKey:`: records each observer's old value and sends Prior notices.
pub fn will_change(object: Id, key: &str) {
    let watchers = observers_of(object, key);
    if watchers.is_empty() {
        return;
    }
    let old_values: Vec<(u64, Id)> = watchers
        .iter()
        .map(|watcher| {
            (
                watcher.serial,
                if watcher.options & OPTION_OLD != 0 {
                    value_at(watcher.object, &watcher.path)
                } else {
                    0
                },
            )
        })
        .collect();
    PENDING.with(|pending| {
        pending.borrow_mut().push((object, key.to_string(), old_values.clone()));
    });
    for (watcher, (_, old_value)) in watchers.iter().zip(&old_values) {
        if watcher.options & OPTION_PRIOR != 0 {
            tell(watcher, None, Some(*old_value), true);
        }
    }
}

/// Implements `-didChangeValueForKey:`: notifies observers recorded by the matching `will_change`.
///
/// Matches Apple's `_NSKeyValueDidChange`: without a pending `will_change` entry on this thread,
/// no observer is notified. Re-links multi-segment key paths before fetching new values.
pub fn did_change(object: Id, key: &str) {
    let popped = PENDING.with(|pending| {
        let mut pending = pending.borrow_mut();
        let position = pending
            .iter()
            .rposition(|(pending_object, pending_key, _)| *pending_object == object && pending_key == key)?;
        Some(pending.remove(position).2)
    });
    let Some(old_values) = popped else { return };
    let watchers: Vec<KeyObserver> = observing()
        .observers
        .iter()
        .filter(|watcher| old_values.iter().any(|(serial, _)| *serial == watcher.serial))
        .cloned()
        .collect();
    refollow(&watchers);
    if let Some(watcher) = watchers.iter().find(|watcher| watcher.object != object) {
        static LOGGED: AtomicUsize = AtomicUsize::new(0);
        if LOGGED.fetch_add(1, Ordering::Relaxed) < KEY_PATH_LOG_LIMIT {
            crate::log!("KVO: a change of {key} along an observed key path ({})", watcher.path);
        }
    }
    for watcher in &watchers {
        if kvo_trace(&watcher.path) {
            let chain = observing()
                .observers
                .iter()
                .find(|entry| entry.serial == watcher.serial)
                .map(|entry| entry.chain.clone())
                .unwrap_or_default();
            crate::log!(
                "KVO trace: {key} of {} {object:#x} changed; {} now follows {}",
                crate::apple::core_data::string::describe_class_of(object),
                watcher.path,
                describe_chain(&chain)
            );
        }
        let old_value = old_values
            .iter()
            .find(|(serial, _)| *serial == watcher.serial)
            .map(|(_, value)| *value)
            .unwrap_or(0);
        let new_value = if watcher.options & OPTION_NEW != 0 {
            value_at(watcher.object, &watcher.path)
        } else {
            0
        };
        tell(watcher, Some(new_value), Some(old_value), false);
    }
}

/// Runs `change` between the two halves of telling who watches `key`; hold no lock around this.
pub fn changing<R>(object: Id, key: &str, change: impl FnOnce() -> R) -> R {
    will_change(object, key);
    let result = change();
    did_change(object, key);
    result
}

/// `class` tells of these keys inside its own setters, so its setters aren't told about again.
pub fn tells_itself(class: Class, keys: &'static [&'static str]) {
    let mut told = TOLD_BY_CLASS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    told.push((class, keys));
}

/// Announces a framework-initiated value change on `object` for `key` (Prior, then final change).
pub fn kvo_notify(object: Id, key: &str, old: Id, new: Id) {
    let watchers = observers_of(object, key);
    if watchers.is_empty() {
        return;
    }
    let is_direct = |watcher: &KeyObserver| watcher.object == object && watcher.path == key;
    for watcher in watchers.iter().filter(|watcher| watcher.options & OPTION_PRIOR != 0) {
        tell(watcher, None, is_direct(watcher).then_some(old), true);
    }
    refollow(&watchers);
    for watcher in &watchers {
        let value = if is_direct(watcher) {
            new
        } else {
            value_at(watcher.object, &watcher.path)
        };
        tell(watcher, Some(value), is_direct(watcher).then_some(old), false);
    }
}

/// Reports whether `object`'s class notifies KVO observers automatically for `key`.
pub(super) fn notifies_automatically(object: Id, key: &str) -> bool {
    let class = lock().class_of(object);
    runtime::send(
        class,
        "automaticallyNotifiesObserversForKey:",
        &[crate::apple::core_data::string::make(key)],
    ) & BOOL_BYTE_MASK
        != 0
}

/// Reports whether any observer is currently watching `key` on `object`.
pub(super) fn has_observers(object: Id, key: &str) -> bool {
    !observers_of(object, key).is_empty()
}

pub(super) extern "C" fn add_key_observer(this: Id, _: Sel, observer: Id, path: Id, options: usize, context: usize) {
    note_named(observer);
    let path = crate::apple::core_data::string::get(path);
    let chain = chain_of(this, &path);
    let extra = dependents_of(&chain, &path);
    let watcher = {
        let mut state = observing();
        state.next_serial += 1;
        let watcher = KeyObserver {
            serial: state.next_serial,
            object: this,
            path,
            observer,
            options,
            context,
            chain,
            extra,
        };
        state.observers.push(watcher.clone());
        count_setters(&mut state, link_setters(&watcher), true);
        count_links(&mut state, link_objects(&watcher), true);
        watcher
    };
    if kvo_trace(&watcher.path) {
        crate::log!(
            "KVO trace: {} watches {} along {}",
            crate::apple::core_data::string::describe_class_of(observer),
            watcher.path,
            describe_chain(&watcher.chain)
        );
    }
    if options & OPTION_INITIAL != 0 {
        let new_value = if options & OPTION_NEW != 0 {
            value_at(this, &watcher.path)
        } else {
            0
        };
        tell(&watcher, Some(new_value), None, false);
    }
}

pub(super) extern "C" fn remove_key_observer(this: Id, _: Sel, observer: Id, path: Id) {
    remove_observer(this, observer, path, None);
}

pub(super) extern "C" fn remove_key_observer_context(this: Id, _: Sel, observer: Id, path: Id, context: usize) {
    remove_observer(this, observer, path, Some(context));
}

pub(super) extern "C" fn will_change_value_for_key(this: Id, _: Sel, key: Id) {
    will_change(this, &crate::apple::core_data::string::get(key));
}

pub(super) extern "C" fn did_change_value_for_key(this: Id, _: Sel, key: Id) {
    did_change(this, &crate::apple::core_data::string::get(key));
}

/// Part of a list is about to change; watchers hear of it as a new list, not as which items moved.
pub(super) extern "C" fn will_change_values_at(this: Id, selector: Sel, _kind: usize, _indexes: Id, key: Id) {
    will_change_value_for_key(this, selector, key);
}

pub(super) extern "C" fn did_change_values_at(this: Id, selector: Sel, _kind: usize, _indexes: Id, key: Id) {
    did_change_value_for_key(this, selector, key);
}

pub(super) extern "C" fn automatically_notifies(class: Class, _: Sel, key: Id) -> bool {
    let key = crate::apple::core_data::string::get(key);
    let told = TOLD_BY_CLASS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let owners: Vec<Class> = told
        .iter()
        .filter(|(_, keys)| keys.contains(&key.as_str()))
        .map(|&(owner, _)| owner)
        .collect();
    drop(told);
    owners.is_empty() || !owners.into_iter().any(|owner| lock().is_subclass(class, owner))
}

/// `+keyPathsForValuesAffectingValueForKey:` forwards to `+keyPathsForValuesAffecting<Key>` if defined.
pub(super) extern "C" fn key_paths_affecting(class: Class, _: Sel, key: Id) -> Id {
    let name = format!(
        "keyPathsForValuesAffecting{}",
        capitalized(&crate::apple::core_data::string::get(key))
    );
    if runtime::responds(class, &name) {
        return runtime::send(class, &name, &[]);
    }
    crate::apple::services::extras::set_autoreleased(&[])
}

fn observing() -> MutexGuard<'static, Observing> {
    OBSERVING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Returns the dependent key paths for `key` on `object` (cached once per class and key).
fn affecting_paths(object: Id, key: &str) -> Vec<String> {
    static ASKED: Mutex<Option<HashMap<(Class, String), Vec<String>>>> = Mutex::new(None);
    let class = lock().class_of(object);
    let cache_key = (class, key.to_string());
    if let Some(paths) = ASKED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|cache| cache.get(&cache_key))
    {
        return paths.clone();
    }
    // `NSProxy` is its own root and does not implement `+keyPathsForValuesAffectingValueForKey:`.
    let set = if runtime::responds(class, "keyPathsForValuesAffectingValueForKey:") {
        runtime::send(
            class,
            "keyPathsForValuesAffectingValueForKey:",
            &[crate::apple::core_data::string::make(key)],
        )
    } else {
        0
    };
    let paths: Vec<String> = if set == 0 {
        Vec::new()
    } else {
        // Apple ignores a key that claims to depend on itself.
        crate::apple::core_data::collections::array_items(runtime::send(set, "allObjects", &[]))
            .into_iter()
            .map(crate::apple::core_data::string::get)
            .filter(|path| path != key)
            .collect()
    };
    ASKED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(cache_key, paths.clone());
    paths
}

/// Resolves all transitive dependent `(object, key)` links for `path` along `chain`.
fn dependents_of(chain: &[Id], path: &str) -> Vec<(Id, String)> {
    fn collect_dependents(object: Id, key: &str, results: &mut Vec<(Id, String)>, depth: usize) {
        if depth > MAX_DEPENDENCY_DEPTH {
            return;
        }
        for dependent in affecting_paths(object, key) {
            let sub_chain = chain_of(object, &dependent);
            for (target, dependent_key) in sub_chain.iter().zip(dependent.split('.')) {
                if !results
                    .iter()
                    .any(|(existing_object, existing_key)| existing_object == target && existing_key == dependent_key)
                {
                    results.push((*target, dependent_key.to_string()));
                    collect_dependents(*target, dependent_key, results, depth + 1);
                }
            }
        }
    }
    let mut results = Vec::new();
    for (object, key) in chain.iter().zip(path.split('.')) {
        collect_dependents(*object, key, &mut results, 0);
    }
    results
}

/// Follows each intermediate key of `path` starting from `object` to build the watched chain.
fn chain_of(object: Id, path: &str) -> Vec<Id> {
    let keys: Vec<&str> = path.split('.').collect();
    let mut chain = vec![object];
    for key in &keys[..keys.len() - 1] {
        let next = runtime::send(
            *chain.last().unwrap(),
            "valueForKey:",
            &[crate::apple::core_data::string::make(key)],
        );
        if next == 0 {
            break;
        }
        chain.push(next);
    }
    chain
}

/// Re-walks multi-segment or derived paths after a link changes so watchers track the new targets.
fn refollow(watchers: &[KeyObserver]) {
    for watcher in watchers
        .iter()
        .filter(|watcher| watcher.path.contains('.') || !watcher.extra.is_empty())
    {
        let chain = chain_of(watcher.object, &watcher.path);
        let extra = dependents_of(&chain, &watcher.path);
        let mut guard = observing();
        let state = &mut *guard;
        if let Some(entry) = state.observers.iter_mut().find(|entry| entry.serial == watcher.serial) {
            let before = link_setters(entry);
            let objects_before = link_objects(entry);
            entry.chain = chain;
            entry.extra = extra;
            let after = link_setters(entry);
            let objects_after = link_objects(entry);
            // Most updates swap intermediate objects without changing which setter names are watched.
            if before != after {
                count_setters(state, before, false);
                count_setters(state, after, true);
            }
            count_links(state, objects_before, false);
            count_links(state, objects_after, true);
        }
    }
}

fn setter_names(key: &str) -> [String; 2] {
    let capitalized_key = capitalized(key);
    [format!("set{capitalized_key}:"), format!("_set{capitalized_key}:")]
}

/// Returns one setter-name pair per link of `watcher` so add and remove counts balance.
fn link_setters(watcher: &KeyObserver) -> Vec<String> {
    watcher.links().flat_map(|(_, key)| setter_names(key)).collect()
}

/// Returns the target object of every link watched by `watcher`.
fn link_objects(watcher: &KeyObserver) -> Vec<Id> {
    watcher.links().map(|(object, _)| object).collect()
}

/// Increments or decrements per-object link counts in `state`.
fn count_links(state: &mut Observing, objects: Vec<Id>, add: bool) {
    for object in objects {
        let count = state.link_objects.entry(object).or_insert(0);
        if add {
            *count += 1;
        } else {
            *count = count.saturating_sub(1);
            if *count == 0 {
                state.link_objects.remove(&object);
            }
        }
    }
}

/// Increments or decrements observed setter counts and invalidates 32-bit send lanes on new setters.
fn count_setters(state: &mut Observing, names: Vec<String>, add: bool) {
    for name in names {
        let count = state.setter_counts.entry(name.clone()).or_insert(0);
        if add {
            *count += 1;
            if *count == 1 {
                state.setter_selectors.insert(runtime::sel(&name));
                state.setters.insert(name);
                // 32-bit games' cached `objc_msgSend` lanes may already hold this setter.
                SETTERS_ADDED.fetch_add(1, Ordering::SeqCst);
                crate::apple::shared::bridge_hooks::forget_lanes();
            }
        } else {
            *count = count.saturating_sub(1);
            if *count == 0 {
                state.setter_counts.remove(&name);
                state.setter_selectors.remove(&runtime::sel(&name));
                state.setters.remove(&name);
            }
        }
    }
    OBSERVER_COUNT.store(state.observers.len(), Ordering::SeqCst);
}

fn observers_of(object: Id, key: &str) -> Vec<KeyObserver> {
    observing()
        .observers
        .iter()
        .filter(|watcher| watcher.watches(object, key))
        .cloned()
        .collect()
}

/// Boxes nil as `NSNull` for KVO change dictionary entries, as Apple does.
fn change_value(value: Id) -> Id {
    if value == 0 {
        runtime::send(runtime::class_named("NSNull"), "null", &[])
    } else {
        value
    }
}

/// Delivers one KVO notification to `watcher` with the requested `new`, `old`, and `prior` entries.
fn tell(watcher: &KeyObserver, new_value: Option<Id>, old_value: Option<Id>, prior: bool) {
    let make_string = crate::apple::core_data::string::make;
    let mut entries = vec![(
        make_string("kind"),
        crate::apple::core_data::collections::number_int(CHANGE_KIND_SETTING),
    )];
    if let Some(new_value) = new_value.filter(|_| watcher.options & OPTION_NEW != 0) {
        entries.push((make_string("new"), change_value(new_value)));
    }
    if let Some(old_value) = old_value.filter(|_| watcher.options & OPTION_OLD != 0) {
        entries.push((make_string("old"), change_value(old_value)));
    }
    if prior {
        entries.push((
            make_string("notificationIsPrior"),
            crate::apple::core_data::collections::number_bool(true),
        ));
    }
    let change = crate::apple::core_data::collections::dictionary_from(&entries);
    runtime::send(
        watcher.observer,
        "observeValueForKeyPath:ofObject:change:context:",
        &[make_string(&watcher.path), watcher.object, change, watcher.context],
    );
}

/// Checks whether `IOS_TRACE_KVO=<regex>` matches `path`.
fn kvo_trace(path: &str) -> bool {
    static TRACE: OnceLock<Option<regex::Regex>> = OnceLock::new();
    TRACE
        .get_or_init(|| {
            std::env::var("IOS_TRACE_KVO")
                .ok()
                .filter(|pattern| !pattern.is_empty())
                .and_then(|pattern| regex::Regex::new(&pattern).ok())
        })
        .as_ref()
        .is_some_and(|regex| regex.is_match(path))
}

fn describe_chain(chain: &[Id]) -> String {
    chain
        .iter()
        .map(|&item| format!("{} {item:#x}", crate::apple::core_data::string::describe_class_of(item)))
        .collect::<Vec<_>>()
        .join(" -> ")
}

fn value_at(object: Id, path: &str) -> Id {
    runtime::send(
        object,
        "valueForKeyPath:",
        &[crate::apple::core_data::string::make(path)],
    )
}

/// Removes the latest matching registration (optionally filtered by `context`), or raises `NSRangeException`.
fn remove_observer(this: Id, observer: Id, path: Id, context: Option<usize>) {
    let text = crate::apple::core_data::string::get(path);
    {
        let mut state = observing();
        if let Some(position) = state.observers.iter().rposition(|watcher| {
            watcher.object == this
                && watcher.observer == observer
                && watcher.path == text
                && context.is_none_or(|expected| expected == watcher.context)
        }) {
            let removed = state.observers.remove(position);
            count_setters(&mut state, link_setters(&removed), false);
            count_links(&mut state, link_objects(&removed), false);
            return;
        }
    }
    let describe = |object: Id| {
        format!(
            "<{} {object:#x}>",
            crate::apple::core_data::string::describe_class_of(object)
        )
    };
    let reason = format!(
        "Cannot remove an observer {} for the key path \"{text}\" from {} because it is not registered as an observer.",
        describe(observer),
        describe(this)
    );
    crate::log!("removeObserver:forKeyPath: {reason} Raising NSRangeException");
    crate::apple::core_data::exception::raise(exception_named("NSRangeException", &reason));
}
