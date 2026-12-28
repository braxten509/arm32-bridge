//! `NSMethodSignature`, `NSInvocation`, Objective-C type encodings, and ARM64 call marshaling.
//!
//! Used by `crate::apple::register`, `crate::apple_objects::forward`, and the 32-bit guest bridge
//! (via `GuestInvocations`). Uses `crate::apple::shared::object`, `crate::apple_objects::{forward,
//! runtime}`, `crate::apple_system::mach`, and `crate::loader::{symbols, try_loaded}`.
//!
//! Main parts, in order: submodule declarations (`call`, `encoding`, `message`, `signature`, and
//! tests), public re-exports preserving the module API, and `register`.

mod call;
pub mod encoding;
pub mod message;
pub mod signature;

#[cfg(feature = "own_tests")]
mod invocation_tests;

use crate::loader::symbols::Registry;

pub use call::{call, capture, place_result};
pub use encoding::{parse_signature, parse_signature_in, parse_type, parse_type_in, Layout, Signature, Type};
pub(crate) use message::{
    guest_invocations, invocation_is_armv7, invocation_return_bytes, invocation_return_object,
    invocation_set_object_argument,
};
pub use message::{
    invocation_arguments, invocation_result, new_invocation, set_guest_invocations, set_invocation_arguments,
    GuestInvocations,
};
pub use signature::{make_signature_in, method_types, signature_of};

pub(super) const INSTANCE_SIZE: usize = 16;
pub(super) const STATE_OFFSET: usize = 8;

/// Registers `NSGetSizeAndAlignment`, `NSMethodSignature`, `NSInvocation`, and `NSObject` hooks.
pub fn register(registry: &mut Registry) {
    encoding::register(registry);
    signature::register();
    message::register();
}
