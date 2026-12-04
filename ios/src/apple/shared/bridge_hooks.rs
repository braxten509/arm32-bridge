//! One-way callback hooks from the Apple framework layer to the 32-bit adapter.
//!
//! Used by Apple framework modules (`object`, `app`, `storyboard`, `graphics/render`)
//! so they never import `guest32` directly; the 32-bit adapter registers its
//! callbacks at startup. Main parts: hook storage, registration, and query helpers.

use std::sync::RwLock;

use crate::apple_objects::runtime::Class;

/// Callbacks supplied by the 32-bit iPhone adapter when a 32-bit game is loaded.
#[derive(Clone, Copy)]
pub struct Hooks32Bit {
    /// Returns the shared 32-bit mirror trampoline address (0 if none).
    pub trampoline_address: fn() -> usize,
    /// Reports whether `class` is a host mirror of a 32-bit game class.
    pub is_mirror_class: fn(Class) -> bool,
    /// Clears cached 32-bit message-send lanes after an observer list changes.
    pub forget_lanes: fn(),
}

static HOOKS: RwLock<Option<Hooks32Bit>> = RwLock::new(None);

/// Registers the 32-bit adapter's callbacks for the current process.
pub fn register(hooks: Hooks32Bit) {
    *HOOKS.write().unwrap_or_else(|error| error.into_inner()) = Some(hooks);
}

/// Reports whether `address` is the 32-bit Objective-C mirror trampoline.
pub fn is_trampoline(address: usize) -> bool {
    if address == 0 {
        return false;
    }
    let guard = HOOKS.read().unwrap_or_else(|error| error.into_inner());
    guard.is_some_and(|hooks| address == (hooks.trampoline_address)())
}

/// Reports whether `class` mirrors a 32-bit game class.
pub fn is_mirror_class(class: Class) -> bool {
    let guard = HOOKS.read().unwrap_or_else(|error| error.into_inner());
    guard.is_some_and(|hooks| (hooks.is_mirror_class)(class))
}

/// Invalidates cached 32-bit message-send lanes when observers change.
pub fn forget_lanes() {
    let guard = HOOKS.read().unwrap_or_else(|error| error.into_inner());
    if let Some(hooks) = *guard {
        (hooks.forget_lanes)();
    }
}
