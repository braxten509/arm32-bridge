//! CoreFoundation `CFRunLoop` mode/run/block management.
//!
//! Used by `super::register` at startup and integrated with `core_data::run_loop` and
//! `super::run_loop_sources` for observer, source, and timer registration per mode.
//!
//! Uses `super::{run_loop_observers, run_loop_sources}`,
//! `crate::apple::core_data::{collections, run_loop, string}`,
//! `crate::apple::shared::{counted, type_ids}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: the loop state table, `register`, sibling helpers, and `CFRunLoop*`
//! mode/run/block calls.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use super::run_loop_observers::while_valid_add;
use super::run_loop_sources::{any_live_source, cf_run_loop_add_source, cf_run_loop_remove_source};
use crate::apple::core_data::run_loop::timer_bridge;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{block_copy, BlockHeader};
use crate::loader::symbols::Registry;

const DEFAULT_MODE_NAME: &str = "kCFRunLoopDefaultMode";
const COMMON_MODES_NAME: &str = "kCFRunLoopCommonModes";

#[derive(Default)]
pub(super) struct RunLoopExtras {
    common_modes: HashSet<String>,
    pub(super) observers: HashMap<String, Vec<Id>>,
    pub(super) sources: HashMap<String, Vec<Id>>,
}

static RUN_LOOP_TYPE_ID: OnceLock<usize> = OnceLock::new();

pub(super) fn loop_extras() -> &'static Mutex<HashMap<Id, RunLoopExtras>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, RunLoopExtras>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Removes `source` from every mode of every loop and returns each `(run_loop, mode)` it left.
pub(super) fn remove_source_everywhere(source: Id) -> Vec<(Id, String)> {
    let mut removed = Vec::new();
    let mut table = loop_extras().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for (&run_loop_id, extras) in table.iter_mut() {
        for (mode_name, list) in extras.sources.iter_mut() {
            let before = list.len();
            list.retain(|&item| item != source);
            if list.len() != before {
                removed.push((run_loop_id, mode_name.clone()));
            }
        }
    }
    removed
}

/// Whether a loop has any sources that can still fire in `mode` (or common modes if it is one).
///
/// Timers (both `NSTimer` and `CFRunLoopTimer`) live on `run_loop::Loop` and are checked there.
pub(in crate::apple::core_data) fn has_sources_or_timers_in(run_loop: Id, mode: &str) -> bool {
    // Copied out so that only one table is locked at a time.
    let source_ids: Vec<Id> = {
        let table = loop_extras().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(extras) = table.get(&run_loop) else {
            return false;
        };
        let matches_mode = |name: &String| {
            name == mode
                || (name == COMMON_MODES_NAME
                    && (run_loop::is_loop_common_mode(run_loop, mode) || extras.common_modes.contains(mode)))
        };
        extras
            .sources
            .iter()
            .filter(|(name, _)| matches_mode(name))
            .flat_map(|(_, list)| list.iter().copied())
            .collect()
    };
    any_live_source(&source_ids)
}

/// Whether a loop has sources of its own that can still fire, in any mode.
pub(in crate::apple::core_data) fn has_sources(run_loop: Id) -> bool {
    let source_ids: Vec<Id> = {
        let table = loop_extras().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let lists = table
            .get(&run_loop)
            .into_iter()
            .flat_map(|extras| extras.sources.values());
        lists.flatten().copied().collect()
    };
    any_live_source(&source_ids)
}

/// Registers `CFRunLoop*` control calls.
pub(super) fn register(registry: &mut Registry) {
    let run_loop_class = runtime::class_named("NSRunLoop");
    if run_loop_class != 0 {
        RUN_LOOP_TYPE_ID.set(type_ids::register(run_loop_class)).ok();
    }

    registry.function("CFRunLoopAddCommonMode", cf_run_loop_add_common_mode as usize);
    registry.function("CFRunLoopAddObserver", cf_run_loop_add_observer as usize);
    registry.function("CFRunLoopAddSource", cf_run_loop_add_source as usize);
    registry.function("CFRunLoopAddTimer", cf_run_loop_add_timer as usize);
    registry.function("CFRunLoopContainsObserver", cf_run_loop_contains_observer as usize);
    registry.function("CFRunLoopContainsSource", cf_run_loop_contains_source as usize);
    registry.function("CFRunLoopContainsTimer", cf_run_loop_contains_timer as usize);
    registry.function("CFRunLoopCopyAllModes", cf_run_loop_copy_all_modes as usize);
    registry.function("CFRunLoopCopyCurrentMode", cf_run_loop_copy_current_mode as usize);
    registry.function(
        "CFRunLoopGetNextTimerFireDate",
        cf_run_loop_get_next_timer_fire_date as usize,
    );
    registry.function("CFRunLoopGetTypeID", cf_run_loop_get_type_id as usize);
    registry.function("CFRunLoopIsWaiting", cf_run_loop_is_waiting as usize);
    registry.function("CFRunLoopPerformBlock", cf_run_loop_perform_block as usize);
    registry.function("CFRunLoopRemoveObserver", cf_run_loop_remove_observer as usize);
    registry.function("CFRunLoopRemoveSource", cf_run_loop_remove_source as usize);
    registry.function("CFRunLoopRemoveTimer", cf_run_loop_remove_timer as usize);
    registry.function("CFRunLoopWakeUp", cf_run_loop_wake_up as usize);
}

pub(super) fn mode_key(mode: Id) -> String {
    if mode == 0 {
        DEFAULT_MODE_NAME.to_string()
    } else {
        string::get(mode)
    }
}

extern "C" fn cf_run_loop_get_type_id() -> usize {
    *RUN_LOOP_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_run_loop_add_common_mode(run_loop_id: Id, mode: Id) {
    if run_loop_id == 0 || mode == 0 {
        return;
    }
    let key = mode_key(mode);
    run_loop::add_common_mode(run_loop_id, &key);
    loop_extras()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(run_loop_id)
        .or_default()
        .common_modes
        .insert(key);
}

pub(super) extern "C" fn cf_run_loop_add_observer(run_loop_id: Id, observer: Id, mode: Id) {
    if run_loop_id == 0 || observer == 0 {
        return;
    }
    let key = mode_key(mode);
    while_valid_add(observer, || {
        let mut table = loop_extras().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let list = table.entry(run_loop_id).or_default().observers.entry(key).or_default();
        if !list.contains(&observer) {
            list.push(observer);
            counted::retain(observer);
            true
        } else {
            false
        }
    });
}

extern "C" fn cf_run_loop_remove_observer(run_loop_id: Id, observer: Id, mode: Id) {
    if run_loop_id == 0 || observer == 0 {
        return;
    }
    let key = mode_key(mode);
    let removed = {
        let mut table = loop_extras().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .get_mut(&run_loop_id)
            .and_then(|entry| entry.observers.get_mut(&key))
            .is_some_and(|list| {
                let before = list.len();
                list.retain(|&item| item != observer);
                list.len() != before
            })
    };
    if removed {
        counted::release(observer);
    }
}

extern "C" fn cf_run_loop_contains_observer(run_loop_id: Id, observer: Id, mode: Id) -> bool {
    let key = mode_key(mode);
    loop_extras()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&run_loop_id)
        .and_then(|entry| entry.observers.get(&key))
        .is_some_and(|list| list.contains(&observer))
}

extern "C" fn cf_run_loop_contains_source(run_loop_id: Id, source: Id, mode: Id) -> bool {
    let key = mode_key(mode);
    loop_extras()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&run_loop_id)
        .and_then(|entry| entry.sources.get(&key))
        .is_some_and(|list| list.contains(&source))
}

extern "C" fn cf_run_loop_add_timer(run_loop_id: Id, timer: Id, mode: Id) {
    timer_bridge::add_timer(run_loop_id, timer, &mode_key(mode));
}

extern "C" fn cf_run_loop_remove_timer(run_loop_id: Id, timer: Id, mode: Id) {
    timer_bridge::remove_timer(run_loop_id, timer, &mode_key(mode));
}

extern "C" fn cf_run_loop_contains_timer(run_loop_id: Id, timer: Id, mode: Id) -> bool {
    timer_bridge::contains_timer(run_loop_id, timer, &mode_key(mode))
}

extern "C" fn cf_run_loop_copy_all_modes(run_loop_id: Id) -> Id {
    let mut modes = HashSet::new();
    modes.insert(DEFAULT_MODE_NAME.to_string());
    if let Some(entry) = loop_extras()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&run_loop_id)
    {
        modes.extend(entry.common_modes.iter().cloned());
        modes.extend(entry.observers.keys().cloned());
        modes.extend(entry.sources.keys().cloned());
    }
    modes.extend(timer_bridge::timer_modes(run_loop_id));
    let list: Vec<Id> = modes.into_iter().map(|mode| string::hand_out(&mode)).collect();
    collections::array_from(&list)
}

extern "C" fn cf_run_loop_copy_current_mode(run_loop_id: Id) -> Id {
    if run_loop_id == 0 {
        return 0;
    }
    let current = runtime::send(run_loop_id, "currentMode", &[]);
    if current == 0 {
        0
    } else {
        string::make(&string::get(current))
    }
}

extern "C" fn cf_run_loop_get_next_timer_fire_date(run_loop_id: Id, mode: Id) -> f64 {
    timer_bridge::next_timer_fire_date(run_loop_id, &mode_key(mode))
}

extern "C" fn cf_run_loop_is_waiting(_run_loop_id: Id) -> bool {
    false
}

extern "C" fn cf_run_loop_perform_block(run_loop_id: Id, _mode: Id, block: usize) {
    if block == 0 {
        return;
    }
    let copied = block_copy(block as *mut BlockHeader) as usize;
    run_loop::post_to_object(run_loop_id, run_loop::Work::Block(copied));
}

extern "C" fn cf_run_loop_wake_up(run_loop_id: Id) {
    run_loop::post_to_object(run_loop_id, run_loop::Work::Native(Box::new(|| {})));
}
