//! ARC ownership, property accessors, autorelease pools, weak slots, and associated objects.
//!
//! Used by `objects::functions` to serve `objc_storeStrong`, `objc_getProperty`/`setProperty`,
//! `objc_autoreleasePoolPush`/`Pop`, `objc_sync_enter`/`exit`, weak reference slots, associated
//! objects, and dealloc teardown (`object_dying`), plus exception formatting (`describe_exception`).
//! Uses `objects::{convert, mirror}`, `super::{ok, Ctx, Words}`, and `loader::symbols`.
//!
//! Main parts, in order: policy constants and thread/global storage, ARC/property helpers,
//! autorelease pool and sync wrappers, associated-object and weak-reference tables, and
//! private table-locking helpers.

use super::super::convert::HostArgs;
use super::super::mirror;
use super::{ok, Ctx, Words};
use crate::loader::symbols;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

/// Mask extracting the retention policy byte from `objc_AssociationPolicy`.
const ASSOCIATION_POLICY_MASK: u32 = 0xff;
/// `OBJC_ASSOCIATION_RETAIN_NONATOMIC` / `OBJC_ASSOCIATION_RETAIN` low byte.
const ASSOCIATION_RETAIN: u32 = 1;
/// `OBJC_ASSOCIATION_COPY_NONATOMIC` / `OBJC_ASSOCIATION_COPY` low byte.
const ASSOCIATION_COPY: u32 = 3;
/// `objc_setProperty` copy mode requesting `-mutableCopy`.
const PROPERTY_MUTABLE_COPY: i8 = 2;

/// Monotonic guest token counter for autorelease pools (host tokens are 64-bit).
static NEXT_POOL: AtomicU32 = AtomicU32::new(1);

thread_local! {
    /// This thread's nested autorelease pools, innermost last: `(guest_token, host_token)`.
    static POOLS: RefCell<Vec<(u32, usize)>> = const { RefCell::new(Vec::new()) };
}

/// Implements `objc_storeStrong(location, object)`.
pub(super) fn store_strong(context: &Ctx, words: Words) -> Result<u64, String> {
    let (location, object) = (words(0), words(1));
    let previous = context.word(location);
    if previous != object {
        context.retain(object)?;
        context.set_word(location, object);
        context.release(previous)?;
    }
    ok(0)
}

/// Implements `objc_getProperty(self, _cmd, offset, atomic)`.
pub(super) fn get_property(context: &Ctx, words: Words) -> Result<u64, String> {
    let value = context.word(words(0).wrapping_add(words(2)));
    if words(3) & 0xff != 0 {
        return ok(context.autorelease(context.retain(value)?)?);
    }
    ok(value)
}

/// Implements `objc_setProperty(self, _cmd, offset, newValue, atomic, shouldCopy)`.
pub(super) fn set_property(context: &Ctx, words: Words) -> Result<u64, String> {
    set_property_with(context, words(0), words(2), words(3), words(5) as i8)
}

/// Retains or copies `value` into `object + offset` and releases the previous slot value.
pub(super) fn set_property_with(
    context: &Ctx,
    object: u32,
    offset: u32,
    value: u32,
    copy_mode: i8,
) -> Result<u64, String> {
    let replacement = match copy_mode {
        0 => context.retain(value)?,
        PROPERTY_MUTABLE_COPY => context.send(value, "mutableCopy", &[])?,
        _ => context.send(value, "copy", &[])?,
    };
    let slot = object.wrapping_add(offset);
    let previous = context.word(slot);
    context.set_word(slot, replacement);
    context.release(previous)?;
    ok(0)
}

/// Implements `objc_autoreleasePoolPush`, pairing a 32-bit guest token with the host pool token.
pub(super) fn pool_push(_: &Ctx, _: Words) -> Result<u64, String> {
    let token = match host_function("_objc_autoreleasePoolPush") {
        Some(function) => mirror::call_host(function, &Default::default()).x[0] as usize,
        None => 0,
    };
    let guest_token = NEXT_POOL.fetch_add(1, Ordering::Relaxed);
    POOLS.with(|pools| pools.borrow_mut().push((guest_token, token)));
    ok(guest_token)
}

/// Implements `objc_autoreleasePoolPop`, popping `words(0)` and any inner pools on this thread.
pub(super) fn pool_pop(_: &Ctx, words: Words) -> Result<u64, String> {
    let guest_token = words(0);
    let token = POOLS.with(|pools| {
        let mut stack = pools.borrow_mut();
        let position = stack.iter().rposition(|(token_id, _)| *token_id == guest_token)?;
        let host_token = stack[position].1;
        stack.truncate(position);
        Some(host_token)
    });
    let Some(token) = token else {
        return Err(format!(
            "objc_autoreleasePoolPop: pool {guest_token} is not one of this thread's"
        ));
    };
    if let Some(function) = host_function("_objc_autoreleasePoolPop") {
        let mut args = HostArgs::default();
        args.x[0] = token as u64;
        mirror::call_host(function, &args);
    }
    ok(0)
}

/// Calls a host C helper taking one object (`_objc_sync_enter`, `_objc_sync_exit`).
pub(super) fn host_object_call(context: &Ctx, name: &str, object: u32) -> Result<u64, String> {
    let host = context.lock().host_object_for(context.g, object)?;
    let function = host_function(name).ok_or_else(|| format!("the host layer has no {name}"))?;
    let mut args = HostArgs::default();
    args.x[0] = host as u64;
    ok(mirror::call_host(function, &args).x[0] as u32)
}

/// Formats `"Name: reason"` for a guest `NSException` object.
pub(in super::super) fn describe_exception(context: &Ctx, exception: u32) -> String {
    let name = context
        .send(exception, "name", &[])
        .ok()
        .and_then(|value| context.lock().object_text(context.g, value))
        .unwrap_or_default();
    let reason = context
        .send(exception, "reason", &[])
        .ok()
        .and_then(|value| context.lock().object_text(context.g, value))
        .unwrap_or_default();
    format!("{name}: {reason}")
}

/// Implements `objc_getAssociatedObject(object, key)`.
pub(super) fn get_associated(context: &Ctx, words: Words) -> Result<u64, String> {
    ok(with_associated(context, |table| {
        table.get(&(words(0), words(1))).map_or(0, |entry| entry.0)
    }))
}

/// Implements `objc_setAssociatedObject(object, key, value, policy)`.
pub(super) fn set_associated(context: &Ctx, words: Words) -> Result<u64, String> {
    let (object, key, value, policy) = (words(0), words(1), words(2), words(3));
    let stored = match policy & ASSOCIATION_POLICY_MASK {
        ASSOCIATION_RETAIN => context.retain(value)?,
        ASSOCIATION_COPY => context.send(value, "copy", &[])?,
        _ => value,
    };
    let previous = with_associated(context, |table| {
        if stored == 0 {
            table.remove(&(object, key))
        } else {
            table.insert((object, key), (stored, policy))
        }
    });
    if let Some(previous) = previous {
        release_associated(context, previous)?;
    }
    ok(0)
}

/// Removes every value associated with `object`, releasing each according to its stored policy.
pub(super) fn remove_associated(context: &Ctx, object: u32) -> Result<(), String> {
    let removed: Vec<(u32, u32)> = with_associated(context, |table| {
        let keys: Vec<_> = table.keys().filter(|key| key.0 == object).copied().collect();
        keys.iter().filter_map(|key| table.remove(key)).collect()
    });
    for previous in removed {
        release_associated(context, previous)?;
    }
    Ok(())
}

/// Implements `objc_storeWeak(location, object)`, updating the weak-slot tracking table.
pub(super) fn store_weak(context: &Ctx, location: u32, object: u32) -> u32 {
    with_weak(context, |table| {
        let previous = context.word(location);
        if let Some(slots) = table.get_mut(&previous) {
            slots.retain(|&slot| slot != location);
            if slots.is_empty() {
                table.remove(&previous);
            }
        }
        if object != 0 {
            table.entry(object).or_default().push(location);
        }
        context.set_word(location, object);
    });
    object
}

/// Implements `objc_loadWeakRetained(location)` without a read-then-retain race against teardown.
pub(super) fn load_weak_retained(context: &Ctx, location: u32) -> Result<u64, String> {
    if location == 0 {
        return ok(0);
    }
    enum WeakOutcome {
        Zero,
        Retained(u32),
        Fallback(u32),
    }
    let outcome: Result<WeakOutcome, String> = with_weak(context, |_| {
        let object = context.word(location);
        if object == 0 {
            return Ok(WeakOutcome::Zero);
        }
        let host = context.lock().host_object_for(context.g, object)?;
        match crate::apple::shared::counted::try_retain_live(host) {
            Some(true) => Ok(WeakOutcome::Retained(object)),
            Some(false) => Ok(WeakOutcome::Zero),
            None => Ok(WeakOutcome::Fallback(object)),
        }
    });
    match outcome? {
        WeakOutcome::Zero => ok(0),
        WeakOutcome::Retained(object) => ok(object),
        WeakOutcome::Fallback(object) => ok(context.retain(object)?),
    }
}

/// Tears down a deallocating game object's associated objects and weak reference slots.
///
/// Matches Apple's `objc_destructInstance` step after C++ ivar destructors run.
pub(in super::super) fn object_dying(context: &Ctx, object: u32) -> Result<(), String> {
    remove_associated(context, object)?;
    with_weak(context, |table| {
        if let Some(slots) = table.remove(&object) {
            for slot in slots {
                if context.word(slot) == object {
                    context.set_word(slot, 0);
                }
            }
        }
    });
    Ok(())
}

fn host_function(name: &str) -> Option<usize> {
    symbols::lookup(name).map(|entry| entry.0)
}

/// One game's `(object, key) -> (value, policy)` for `objc_setAssociatedObject`.
type Associated = HashMap<(u32, u32), (u32, u32)>;
/// One game's `object -> guest_slot_addresses` for tracked weak references.
type WeakSlots = HashMap<u32, Vec<u32>>;

/// Runs `action` on the associated values of this game (`Ctx::game`).
fn with_associated<R>(context: &Ctx, action: impl FnOnce(&mut Associated) -> R) -> R {
    static MAP: Mutex<Option<HashMap<usize, Associated>>> = Mutex::new(None);
    action(
        MAP.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .entry(context.game())
            .or_default(),
    )
}

/// Runs `action` on the weak references of this game (`Ctx::game`).
fn with_weak<R>(context: &Ctx, action: impl FnOnce(&mut WeakSlots) -> R) -> R {
    static MAP: Mutex<Option<HashMap<usize, WeakSlots>>> = Mutex::new(None);
    action(
        MAP.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .entry(context.game())
            .or_default(),
    )
}

fn release_associated(context: &Ctx, (value, policy): (u32, u32)) -> Result<(), String> {
    if matches!(policy & ASSOCIATION_POLICY_MASK, ASSOCIATION_RETAIN | ASSOCIATION_COPY) {
        context.release(value)?;
    }
    Ok(())
}
