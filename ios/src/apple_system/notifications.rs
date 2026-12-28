//! Darwin notifications (`notify_*`): tokens a game registers to watch a system-wide name.
//!
//! Registered by `super::register`. Uses `crate::loader::symbols` and `super::mach` (queues).
//!
//! Posts reach this app and, through `darwin_notices`, the other apps and extensions that run beside it.
//! A name has one state that all its tokens share: 0 until someone sets it, and forgotten here with the
//! name's last token, as Apple's server does.
//! Tokens are checked and cancelled with Apple's `NOTIFY_STATUS_*` answers.
//!
//! Main parts, in order: status numbers, the live tokens and states, `register`, and the
//! entry points.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};

use crate::apple_system::mach;
use crate::loader::symbols::Registry;
use crate::loader::varargs;

const STATUS_OK: u32 = 0;
const STATUS_INVALID_NAME: u32 = 1;
const STATUS_INVALID_TOKEN: u32 = 2;
const STATUS_NULL_INPUT: u32 = 10;

struct Center {
    /// Each live token's name.
    tokens: Option<HashMap<i32, Vec<u8>>>,
    /// The block and queue to call at a post, for tokens that have one.
    listeners: Option<HashMap<i32, (usize, usize)>>,
    /// Tokens not checked since their registration or the last post.
    unchecked: Option<HashSet<i32>>,
    /// The names whose state has been set.
    states: Option<HashMap<Vec<u8>, u64>>,
    last_token: i32,
}

static CENTER: Mutex<Center> = Mutex::new(Center {
    tokens: None,
    listeners: None,
    unchecked: None,
    states: None,
    last_token: 0,
});

pub(super) fn register(registry: &mut Registry) {
    registry.function("notify_register_check", register_check as usize);
    registry.function("notify_set_state", set_state as usize);
    registry.function("notify_get_state", get_state as usize);
    registry.function("notify_cancel", cancel as usize);
    registry.function("notify_post", post as usize);
    registry.function("notify_check", check as usize);
    registry.function("notify_register_dispatch", register_dispatch as usize);
    registry.function("notify_register_signal", register_signal as usize);
    registry.function("notify_is_valid_token", is_valid as usize);
    registry.function("notify_suspend", known_only as usize);
    registry.function("notify_resume", known_only as usize);
}

extern "C" fn register_check(name: *const libc::c_char, out_token: *mut i32) -> u32 {
    if name.is_null() {
        return STATUS_INVALID_NAME;
    }
    if out_token.is_null() {
        return STATUS_NULL_INPUT;
    }
    let name = unsafe { varargs::null_terminated_bytes(name) }.to_vec();
    super::darwin_notices::listen();
    let mut center = center();
    center.last_token += 1;
    let token = center.last_token;
    center.tokens.get_or_insert_with(HashMap::new).insert(token, name);
    center.unchecked.get_or_insert_with(HashSet::new).insert(token);
    unsafe { out_token.write_unaligned(token) };
    STATUS_OK
}

/// `notify_register_dispatch`: the block is called on the queue at every post of the name.
extern "C" fn register_dispatch(
    name: *const libc::c_char,
    out_token: *mut i32,
    queue: usize,
    block: *mut mach::BlockHeader,
) -> u32 {
    let status = register_check(name, out_token);
    if status == STATUS_OK && !block.is_null() {
        let token = unsafe { out_token.read_unaligned() };
        let block = mach::block_copy(block) as usize;
        let mut center = center();
        center
            .listeners
            .get_or_insert_with(HashMap::new)
            .insert(token, (queue, block));
    }
    status
}

/// No signal is sent for a post; the app can check the token.
extern "C" fn register_signal(name: *const libc::c_char, _signal: i32, out_token: *mut i32) -> u32 {
    register_check(name, out_token)
}

extern "C" fn post(name: *const libc::c_char) -> u32 {
    if name.is_null() {
        return STATUS_INVALID_NAME;
    }
    super::darwin_notices::post(unsafe { varargs::null_terminated_bytes(name) });
    STATUS_OK
}

/// The name was posted: the tokens that watch it hear.
pub(super) fn heard(name: &[u8]) {
    let mut center = center();
    let mut heard: Vec<i32> = center
        .tokens
        .iter()
        .flatten()
        .filter(|(_, watched)| watched.as_slice() == name)
        .map(|(&token, _)| token)
        .collect();
    heard.sort_unstable();
    center.unchecked.get_or_insert_with(HashSet::new).extend(&heard);
    let calls: Vec<(i32, usize, usize)> = heard
        .iter()
        .filter_map(|token| {
            let (queue, block) = *center.listeners.as_ref()?.get(token)?;
            Some((*token, queue, block))
        })
        .collect();
    drop(center);
    for (token, queue, block) in calls {
        let call = mach::closure_block(Box::new(move || {
            // Cancelled in the meantime: the block is not called.
            if is_valid(token) {
                let header = block as *const mach::BlockHeader;
                let invoke: extern "C" fn(usize, i32) = unsafe { std::mem::transmute((*header).invoke) };
                invoke(block, token);
            }
        }));
        mach::send_copied(queue, call);
    }
}

/// `notify_check`: whether the name was posted since the last check; always yes the first time.
extern "C" fn check(token: i32, out: *mut i32) -> u32 {
    if !is_valid(token) {
        return STATUS_INVALID_TOKEN;
    }
    if out.is_null() {
        return STATUS_NULL_INPUT;
    }
    let fresh = center().unchecked.as_mut().is_some_and(|tokens| tokens.remove(&token));
    unsafe { out.write_unaligned(i32::from(fresh)) };
    STATUS_OK
}

extern "C" fn is_valid(token: i32) -> bool {
    center()
        .tokens
        .as_ref()
        .is_some_and(|tokens| tokens.contains_key(&token))
}

extern "C" fn known_only(token: i32) -> u32 {
    if is_valid(token) {
        STATUS_OK
    } else {
        STATUS_INVALID_TOKEN
    }
}

extern "C" fn set_state(token: i32, state: u64) -> u32 {
    let mut center = center();
    let Some(name) = center.tokens.as_ref().and_then(|tokens| tokens.get(&token)).cloned() else {
        return STATUS_INVALID_TOKEN;
    };
    super::darwin_notices::keep_state(&name, state);
    center.states.get_or_insert_with(HashMap::new).insert(name, state);
    STATUS_OK
}

extern "C" fn get_state(token: i32, out_state: *mut u64) -> u32 {
    let center = center();
    let Some(name) = center.tokens.as_ref().and_then(|tokens| tokens.get(&token)) else {
        return STATUS_INVALID_TOKEN;
    };
    if out_state.is_null() {
        return STATUS_NULL_INPUT;
    }
    let own = || center.states.as_ref().and_then(|states| states.get(name)).copied();
    let state = super::darwin_notices::kept_state(name).or_else(own);
    unsafe { out_state.write_unaligned(state.unwrap_or(0)) };
    STATUS_OK
}

extern "C" fn cancel(token: i32) -> u32 {
    let mut center = center();
    let Some(name) = center.tokens.as_mut().and_then(|tokens| tokens.remove(&token)) else {
        return STATUS_INVALID_TOKEN;
    };
    if let Some(listeners) = center.listeners.as_mut() {
        listeners.remove(&token);
    }
    if let Some(unchecked) = center.unchecked.as_mut() {
        unchecked.remove(&token);
    }
    let still_watched = center
        .tokens
        .as_ref()
        .is_some_and(|tokens| tokens.values().any(|other| *other == name));
    if !still_watched {
        if let Some(states) = center.states.as_mut() {
            states.remove(&name);
        }
    }
    STATUS_OK
}

fn center() -> MutexGuard<'static, Center> {
    CENTER.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
