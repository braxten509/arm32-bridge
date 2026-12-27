//! Residency sets and log states: what a program wants kept on the chip, and who hears its shaders.
//!
//! Used by `super::register` and `super::fourth`. Uses `shared`, `core_data`, `apple_system::mach`
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the set table, the set's methods, attaching sets to queues and
//! command buffers, and log states.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::super::{alloc_tracked, define_metal_class};
use crate::apple::core_data::collections;
use crate::apple::shared::object::methods;
use crate::apple::shared::{counted, properties};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, BlockHeader};

/// Each set's members.
static SETS: Mutex<Option<HashMap<Id, Vec<Id>>>> = Mutex::new(None);

fn sets() -> MutexGuard<'static, Option<HashMap<Id, Vec<Id>>>> {
    SETS.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn register() {
    let set = define_metal_class("MTLResidencySet", "NSObject", &["MTLResidencySet"]);
    methods(
        set,
        &[
            ("addAllocation:", add_one as usize),
            ("addAllocations:count:", add_many as usize),
            ("removeAllocation:", remove_one as usize),
            ("removeAllocations:count:", remove_many as usize),
            ("removeAllAllocations", remove_all as usize),
            ("containsAllocation:", contains as usize),
            ("allAllocations", all_members as usize),
            ("allocationCount", member_count as usize),
            ("allocatedSize", allocated_size as usize),
            ("commit", nothing as usize),
            ("requestResidency", nothing as usize),
            ("endResidency", nothing as usize),
            ("label", label_of as usize),
            ("device", device_of as usize),
        ],
    );
    methods(
        runtime::class_named("MTLDevice"),
        &[
            ("newResidencySetWithDescriptor:error:", new_set as usize),
            ("newLogStateWithDescriptor:error:", new_log_state as usize),
        ],
    );
    for class in ["MTLCommandQueue", "MTLCommandBuffer"] {
        let attach = if class == "MTLCommandQueue" {
            ["addResidencySet:", "addResidencySets:count:"]
        } else {
            ["useResidencySet:", "useResidencySets:count:"]
        };
        methods(
            runtime::class_named(class),
            &[(attach[0], keep_one as usize), (attach[1], keep_many as usize)],
        );
    }
    methods(
        runtime::class_named("MTLCommandQueue"),
        &[
            ("removeResidencySet:", nothing_one as usize),
            ("removeResidencySets:count:", nothing_two as usize),
        ],
    );
    let log = define_metal_class("MTLLogState", "NSObject", &["MTLLogState"]);
    methods(log, &[("addLogHandler:", add_log_handler as usize)]);
}

extern "C" fn new_set(this: Id, _: Sel, descriptor: Id, _error: *mut Id) -> Id {
    let set = runtime::alloc_instance(runtime::class_named("MTLResidencySet"));
    sets().get_or_insert_with(HashMap::new).insert(set, Vec::new());
    counted::track(set, |dead| {
        let members = sets().as_mut().and_then(|all| all.remove(&dead));
        members.into_iter().flatten().for_each(counted::release);
    });
    properties::property_set_object(set, "device", this);
    let label = properties::property_get(descriptor, "label").unwrap_or(0) as Id;
    properties::property_set_object(set, "label", label);
    set
}

fn add(set: Id, member: Id) {
    if member == 0 {
        return;
    }
    let mut all = sets();
    let Some(list) = all.as_mut().and_then(|all| all.get_mut(&set)) else {
        return;
    };
    if !list.contains(&member) {
        list.push(counted::retain(member));
    }
}

fn remove(set: Id, member: Id) {
    let gone = sets().as_mut().and_then(|all| {
        let list = all.get_mut(&set)?;
        let place = list.iter().position(|&own| own == member)?;
        Some(list.remove(place))
    });
    gone.into_iter().for_each(counted::release);
}

/// The objects of a C array the game gives with its length.
pub(super) fn listed(pointer: *const Id, count: usize) -> Vec<Id> {
    if pointer.is_null() {
        return Vec::new();
    }
    // SAFETY: the game gives `count` objects at `pointer`.
    unsafe { std::slice::from_raw_parts(pointer, count) }.to_vec()
}

extern "C" fn add_one(this: Id, _: Sel, member: Id) {
    add(this, member);
}

extern "C" fn add_many(this: Id, _: Sel, members: *const Id, count: usize) {
    listed(members, count).into_iter().for_each(|member| add(this, member));
}

extern "C" fn remove_one(this: Id, _: Sel, member: Id) {
    remove(this, member);
}

extern "C" fn remove_many(this: Id, _: Sel, members: *const Id, count: usize) {
    listed(members, count)
        .into_iter()
        .for_each(|member| remove(this, member));
}

extern "C" fn remove_all(this: Id, _: Sel) {
    let gone = sets().as_mut().and_then(|all| all.get_mut(&this)).map(std::mem::take);
    gone.into_iter().flatten().for_each(counted::release);
}

fn members(set: Id) -> Vec<Id> {
    sets()
        .as_ref()
        .and_then(|all| all.get(&set))
        .cloned()
        .unwrap_or_default()
}

extern "C" fn contains(this: Id, _: Sel, member: Id) -> bool {
    members(this).contains(&member)
}

extern "C" fn all_members(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&members(this))
}

extern "C" fn member_count(this: Id, _: Sel) -> usize {
    members(this).len()
}

extern "C" fn allocated_size(this: Id, _: Sel) -> usize {
    members(this)
        .into_iter()
        .filter(|&member| runtime::responds(member, "allocatedSize"))
        .map(|member| runtime::send(member, "allocatedSize", &[]))
        .sum()
}

extern "C" fn label_of(this: Id, _: Sel) -> Id {
    properties::property_get(this, "label").unwrap_or(0) as Id
}

extern "C" fn device_of(this: Id, _: Sel) -> Id {
    properties::property_get(this, "device").unwrap_or(0) as Id
}

// Everything is resident here, so attaching a set only keeps it alive while its holder lives.
extern "C" fn keep_one(this: Id, _: Sel, set: Id) {
    keep(this, set);
}

extern "C" fn keep_many(this: Id, _: Sel, list: *const Id, count: usize) {
    listed(list, count).into_iter().for_each(|set| keep(this, set));
}

fn keep(holder: Id, set: Id) {
    properties::property_set_object(holder, "residencySet", set);
}

extern "C" fn nothing(_: Id, _: Sel) {}
extern "C" fn nothing_one(_: Id, _: Sel, _first: usize) {}
extern "C" fn nothing_two(_: Id, _: Sel, _first: usize, _second: usize) {}

extern "C" fn new_log_state(_: Id, _: Sel, descriptor: Id, _error: *mut Id) -> Id {
    let state = alloc_tracked("MTLLogState");
    let level = properties::property_get(descriptor, "level").unwrap_or(0);
    properties::property_set(state, "level", level);
    state
}

/// Keeps the handler; shaders translated here log nothing, so it is never called.
extern "C" fn add_log_handler(this: Id, _: Sel, handler: usize) {
    if handler == 0 {
        return;
    }
    let block = block_copy(handler as *mut BlockHeader) as usize;
    properties::property_set(this, "handler", block as u64);
}
