//! Host-to-guest Objective-C message dispatch and host-side forwarding into 32-bit guest code.
//!
//! Used by `wire::install_program` (as the mirror trampoline hook), `forward` (for forwarding
//! host messages into guest `NSInvocation`s), and unit tests. Uses `crate::apple::core_data::invocation`,
//! `crate::apple_objects::runtime`, `crate::iphone_32bit::game_fixes`, and sibling `bridge`
//! and `objects` modules.
//!
//! Main parts, in order: block layout offsets, `forward_host_message`, and `dispatch_from_host`.

use std::sync::{Arc, Mutex};

use crate::apple::core_data::invocation;
use crate::apple_objects::runtime;
use crate::iphone_32bit::game_fixes;

use super::super::classes::{GuestEntry, Lookup};
use super::super::convert::{self, HostFrame};
use super::super::encoding::Signature;
use super::super::{forward, functions};
use super::block_signatures::has_plain_floats;
use super::blocks::{wrapper_fallback_signature, wrapper_guest};
use super::lifecycle::{class_to_initialize, construct_pending, initialize};
use super::proxies::Session;
use super::{guest_cstr, lock, u32_at, Bridge, GuestSide, BLOCK_HAS_COPY_DISPOSE, BLOCK_HAS_SIGNATURE};

/// After the receiver and the selector.
const FIRST_ARGUMENT: usize = 2;
const BLOCK_FLAGS_OFFSET: u32 = 4;
const BLOCK_INVOKE_OFFSET: u32 = 12;
const BLOCK_DESCRIPTOR_OFFSET: u32 = 16;
const DESCRIPTOR_BASE_BYTES: u32 = 8;
const DESCRIPTOR_COPY_DISPOSE_BYTES: u32 = 8;

/// A host message the game object `frame.x[0]` has no method for and
/// forwards by `signature` (an armv7 `NSMethodSignature`): the registers as
/// guest words, the invocation's result back in the host's registers.
pub fn forward_host_message(
    bridge: &Mutex<Bridge>,
    guest: &dyn GuestSide,
    frame: &mut HostFrame,
    signature: usize,
) -> Result<(), String> {
    let types = invocation::signature_of(signature).ok_or("forwarding without a method signature")?;
    let parsed = Signature::parse_method(&types.text)?;
    let mut state = lock(bridge);
    let receiver = state.guest_object(guest, frame.x[0] as usize)?;
    let call = convert::prepare_guest_call(
        &parsed,
        frame,
        &mut Session {
            bridge: &mut state,
            guest,
        },
    )?;
    drop(state);
    let words = call.words.clone();
    let get = |i: u32| words.get(i as usize).copied().unwrap_or(0);
    let result = forward::forward_invocation(
        bridge,
        guest,
        receiver,
        signature,
        parsed.ret.guest_returns_in_memory(),
        &get,
    )?;
    let mut state = lock(bridge);
    convert::finish_guest_call(
        call,
        result.r0,
        result.r1,
        frame,
        &mut Session {
            bridge: &mut state,
            guest,
        },
    )
}

/// Whether a method checks a value and may put a better one in its place, as `-validateName:error:` does.
fn is_check(selector: &str) -> bool {
    selector.starts_with("validate") && selector.ends_with(":error:")
}

/// The mirror trampoline's hook: a host message to a game object (or a guest
/// block wrapper) converts registers and runs the guest method by its encoding.
pub fn dispatch_from_host(bridge: &Mutex<Bridge>, guest: &dyn GuestSide, frame: &mut HostFrame) -> Result<(), String> {
    let mut state = lock(bridge);
    let host_self = frame.x[0] as usize;
    if let Some(block) = wrapper_guest(host_self) {
        let signature = guest_block_signature(guest, host_self, block)?;
        let invoke = u32_at(guest, block + BLOCK_INVOKE_OFFSET);
        let plain_floats = wrapper_fallback_signature(host_self).is_some_and(has_plain_floats);
        let host_types = signature
            .args
            .iter()
            .map(|kind| convert::host_ty(kind, plain_floats))
            .collect::<Result<Vec<_>, _>>()?;
        let call = convert::prepare_guest_call_typed(
            &signature,
            &host_types,
            None,
            frame,
            &mut Session {
                bridge: &mut state,
                guest,
            },
        )?;
        drop(state);
        construct_pending(bridge, guest)?;
        let raw = guest.call(invoke, &call.words)?;
        let mut state = lock(bridge);
        return convert::finish_guest_call(
            call,
            raw as u32,
            (raw >> 32) as u32,
            frame,
            &mut Session {
                bridge: &mut state,
                guest,
            },
        );
    }
    let host_selector = frame.x[1] as usize;
    let guest_self = state.guest_object(guest, host_self)?;
    // A deallocated game object: a message to nil (a holder that didn't
    // retain it, as Apple's delegates and observers don't, sends late).
    if guest_self == 0 {
        frame.ret = Default::default();
        return Ok(());
    }
    let isa = u32_at(guest, guest_self);
    // `IOS_TRACE_MESSAGES` also names the host's calls into game methods
    // (control actions, timers, delegate calls).
    let tracing = runtime::message_trace_on();
    if tracing {
        let name = unsafe { runtime::cstr(host_selector) };
        let (class_name, class_is_meta) = state.class_display(isa);
        if let Some(text) = runtime::traced_message_text(&class_name, class_is_meta, &name) {
            crate::log!("32-bit message from the host {text}");
        }
    }
    if let Some(class) = class_to_initialize(&state, isa) {
        drop(state);
        initialize(bridge, guest, class)?;
        state = lock(bridge);
    }
    // The same call as before: the method found then (forgotten whenever
    // the game's methods change).
    let (entry, fixed) = match state.classes.cached_guest_entry(isa, host_selector) {
        Some(entry) => (entry, false),
        None => {
            let name = unsafe { runtime::cstr(host_selector) };
            // The host runtime's own `+initialize`: run once through the state above.
            if name == "initialize" {
                return Ok(());
            }
            // A game method, or a game category method on a framework class (the
            // receiver's own framework class or one its game class inherits from).
            let found = match state.classes.lookup(isa, &name) {
                Lookup::Guest(method) => Some((method.imp, method.types.clone())),
                Lookup::Framework { class, meta } => state.framework_category(&class, meta, &name),
                Lookup::Missing => state
                    .framework_by_guest
                    .get(&isa)
                    .cloned()
                    .and_then(|(class, meta)| state.framework_category(&class, meta, &name)),
            };
            let Some((implementation, types)) = found else {
                return Err(format!(
                    "host sent {name} to guest object {guest_self:#x}, which has no such method"
                ));
            };
            let signature = Signature::parse_method(&types)?;
            let host_types = signature
                .args
                .iter()
                .map(|kind| convert::host_ty(kind, false))
                .collect::<Result<Vec<_>, _>>()?;
            let entry = GuestEntry {
                imp: implementation,
                signature,
                host_types,
                given_argument: is_check(&name).then_some(FIRST_ARGUMENT),
            };
            // A game method a fix follows (`game_fixes.rs`), sent by our frameworks:
            // looked up each time, so the fix always runs.
            let fixed = game_fixes::follows(&name, || state.class_display(isa).0);
            if fixed {
                (Arc::new(entry), true)
            } else {
                (state.classes.remember_guest_entry(isa, host_selector, entry), false)
            }
        }
    };
    let call = convert::prepare_guest_call_typed(
        &entry.signature,
        &entry.host_types,
        entry.given_argument,
        frame,
        &mut Session {
            bridge: &mut state,
            guest,
        },
    )?;
    drop(state);
    // Constructed before its first method runs (`-init` sent by the host's `+new`).
    construct_pending(bridge, guest)?;
    let raw = guest.call(entry.imp, &call.words)?;
    if fixed {
        game_fixes::after_message(bridge, guest, guest_self, call.words.get(2).copied().unwrap_or(0))?;
    }
    let mut state = lock(bridge);
    convert::finish_guest_call(
        call,
        raw as u32,
        (raw >> 32) as u32,
        frame,
        &mut Session {
            bridge: &mut state,
            guest,
        },
    )
}

/// Resolves a guest block's Objective-C type signature, falling back to the API-boundary signature.
///
/// Older Apple compilers (such as GCC 4.2) omit `BLOCK_HAS_SIGNATURE` or leave the descriptor's
/// signature pointer null, so empty descriptor signatures fall back to the host wrapper metadata.
fn guest_block_signature(guest: &dyn GuestSide, host_self: usize, block: u32) -> Result<Signature, String> {
    let flags = functions::load_flags(guest, block + BLOCK_FLAGS_OFFSET);
    if flags & BLOCK_HAS_SIGNATURE != 0 {
        let descriptor = u32_at(guest, block + BLOCK_DESCRIPTOR_OFFSET);
        let signature_slot = descriptor
            + DESCRIPTOR_BASE_BYTES
            + if flags & BLOCK_HAS_COPY_DISPOSE != 0 {
                DESCRIPTOR_COPY_DISPOSE_BYTES
            } else {
                0
            };
        let signature_address = u32_at(guest, signature_slot);
        if signature_address != 0 {
            let text = guest_cstr(guest, signature_address);
            if !text.is_empty() {
                return Signature::parse(&text);
            }
        }
    }
    if let Some(fallback) = wrapper_fallback_signature(host_self).and_then(|text| text.to_str().ok()) {
        return Signature::parse(fallback);
    }
    Err(format!(
        "the host called guest block {block:#x}, which has no type signature"
    ))
}
