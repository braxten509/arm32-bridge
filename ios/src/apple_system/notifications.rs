//! Darwin notifications (`notify_*`): tokens a game registers to watch a system-wide name.
//!
//! Registered by `super::register`. Uses `crate::loader::symbols`.
//!
//! No other process posts notifications here. A name has one state that all its tokens share:
//! 0 until the game sets it, and forgotten with the name's last token, as Apple's server does.
//! Tokens are checked and cancelled with Apple's `NOTIFY_STATUS_*` answers.
//!
//! Main parts, in order: status numbers, the live tokens and states, `register`, and the four
//! entry points.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::loader::symbols::Registry;
use crate::loader::varargs;

const STATUS_OK: u32 = 0;
const STATUS_INVALID_NAME: u32 = 1;
const STATUS_INVALID_TOKEN: u32 = 2;
const STATUS_NULL_INPUT: u32 = 10;

struct Center {
    /// Each live token's name.
    tokens: Option<HashMap<i32, Vec<u8>>>,
    /// The names whose state has been set.
    states: Option<HashMap<Vec<u8>, u64>>,
    last_token: i32,
}

static CENTER: Mutex<Center> = Mutex::new(Center {
    tokens: None,
    states: None,
    last_token: 0,
});

pub(super) fn register(registry: &mut Registry) {
    registry.function("notify_register_check", register_check as usize);
    registry.function("notify_set_state", set_state as usize);
    registry.function("notify_get_state", get_state as usize);
    registry.function("notify_cancel", cancel as usize);
}

extern "C" fn register_check(name: *const libc::c_char, out_token: *mut i32) -> u32 {
    if name.is_null() {
        return STATUS_INVALID_NAME;
    }
    if out_token.is_null() {
        return STATUS_NULL_INPUT;
    }
    let name = unsafe { varargs::null_terminated_bytes(name) }.to_vec();
    let mut center = center();
    center.last_token += 1;
    let token = center.last_token;
    center.tokens.get_or_insert_with(HashMap::new).insert(token, name);
    unsafe { out_token.write_unaligned(token) };
    STATUS_OK
}

extern "C" fn set_state(token: i32, state: u64) -> u32 {
    let mut center = center();
    let Some(name) = center.tokens.as_ref().and_then(|tokens| tokens.get(&token)).cloned() else {
        return STATUS_INVALID_TOKEN;
    };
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
    let state = center.states.as_ref().and_then(|states| states.get(name)).copied();
    unsafe { out_state.write_unaligned(state.unwrap_or(0)) };
    STATUS_OK
}

extern "C" fn cancel(token: i32) -> u32 {
    let mut center = center();
    let Some(name) = center.tokens.as_mut().and_then(|tokens| tokens.remove(&token)) else {
        return STATUS_INVALID_TOKEN;
    };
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
