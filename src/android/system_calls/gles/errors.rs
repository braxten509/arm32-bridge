//! Keeps the errors a game reads with `glGetError` in order, though the bridge asks for errors itself.
//!
//! Used by `super` and `super::dispatch`. Uses the host's `glGetError` and the game's `Bindings`.
//!
//! Main parts, in order: the game's own question, keeping what is waiting, dropping the bridge's own
//! errors, and `host_supplies_capabilities` (the iPhone layer answers those questions itself).

use super::{with_bindings, CURRENT_CONTEXT};

pub(super) fn game_error() -> u32 {
    with_bindings(|bindings| bindings.errors.pop_front()).unwrap_or_else(host_error)
}

pub(super) fn capture_error() -> u32 {
    let error = host_error();
    if error != 0 {
        with_bindings(|bindings| bindings.errors.push_back(error));
    }
    error
}

pub(super) fn preserve_errors() {
    while capture_error() != 0 {}
}

pub(super) fn drop_probe_errors() {
    while host_error() != 0 {}
}

pub(super) fn host_supplies_capabilities() -> bool {
    CURRENT_CONTEXT.get().is_some()
}

fn host_error() -> u32 {
    unsafe { host!("glGetError", fn() -> u32)() }
}
