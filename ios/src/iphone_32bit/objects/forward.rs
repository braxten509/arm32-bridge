//! Message forwarding for 32-bit senders and armv7 `NSInvocation` bridging.
//!
//! Used by `objects::bridge` when message lookup misses, by `objects::wire` to install
//! `NSInvocation` hooks, and by `forward_tests.rs`. Uses `apple_objects::forward` for Apple's
//! four-step state machine, `apple::core_data::invocation` for `NSInvocation`, and sibling
//! `objects` modules for guest dispatch and argument conversion.
//!
//! A missed message runs `+resolveInstanceMethod:`, `-forwardingTargetForSelector:`, and
//! `-methodSignatureForSelector:` + `-forwardInvocation:`. Invocations use the host's
//! `NSInvocation` with an armv7 signature so arguments and results stay in guest layout.
//!
//! Main parts, in order: thread-local recursion guard, `GuestMessage` and `Hooks` adapters,
//! forwarding entry points (`forward_message`, `forward_remembered`, `forward_invocation`,
//! `root_forward_invocation`, `set_invocation_hooks`), private helpers, and layout tests.

use super::bridge::{forward_host_message, send_from_guest, throw_in_guest, Bridge, GuestSide, SendKind};
use super::classes::Lookup;
use super::convert::{self, GuestRet, HostFrame};
use super::encoding::Signature;
use super::functions::Ctx;
use crate::apple::core_data::invocation::{self, Layout};
use crate::apple::shared::object::proxy_abstract_exception;
use crate::apple_objects::forward::{self, steps, steps_after_target, Forwarding, Outcome};
use crate::apple_objects::runtime;
use crate::loader::trap::KEEP_GOING;
use std::cell::RefCell;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard};

thread_local! {
    /// `(start_class, selector)` pairs re-sent after resolution: a second miss is not resolved again.
    static RESOLVING: RefCell<Vec<(u32, u32)>> = const { RefCell::new(Vec::new()) };
}

/// A guest message that found no method during normal lookup.
struct GuestMessage<'a> {
    bridge: &'a Mutex<Bridge>,
    guest: &'a dyn GuestSide,
    receiver: u32,
    isa: u32,
    /// The class where lookup started (a `super` call's superclass).
    start: u32,
    selector: u32,
    name: String,
}

/// Runs the resolver for a reflection lookup that did not find a guest method.
pub(super) fn resolve_method(context: &Ctx, class: u32, selector: u32, name: &str) -> Result<(), String> {
    GuestMessage {
        bridge: context.bridge,
        guest: context.g,
        receiver: 0,
        isa: class,
        start: class,
        selector,
        name: name.to_owned(),
    }
    .resolve()
}

impl Forwarding for GuestMessage<'_> {
    type Value = u32;

    fn receiver(&self) -> u32 {
        self.receiver
    }

    fn resolve(&self) -> Result<(), String> {
        if RESOLVING.with(|resolving| resolving.borrow().contains(&(self.start, self.selector))) {
            return Ok(());
        }
        if lock(self.bridge).classes.resolution_refused(self.start, &self.name) {
            return Ok(());
        }
        let Some((meta, nonmeta)) = lock(self.bridge).class_pair(self.start) else {
            return Ok(());
        };
        let resolver = Ctx {
            bridge: self.bridge,
            g: self.guest,
        };
        if meta {
            // The class object answers +resolveClassMethod: (found in the metaclass).
            if lock(self.bridge).game_answers(self.start, "resolveClassMethod:") {
                resolver.send(nonmeta, "resolveClassMethod:", &[self.selector])?;
            }
            // objc4 then sends +resolveInstanceMethod: to the metaclass object via its root isa.
            if !lock(self.bridge).answers(self.start, &self.name) {
                let root_meta = u32_at(self.guest, self.start);
                if lock(self.bridge).game_answers(root_meta, "resolveInstanceMethod:") {
                    resolver.send(self.start, "resolveInstanceMethod:", &[self.selector])?;
                }
            }
        } else if lock(self.bridge).game_answers(u32_at(self.guest, self.start), "resolveInstanceMethod:") {
            resolver.send(self.start, "resolveInstanceMethod:", &[self.selector])?;
        }
        if !lock(self.bridge).answers(self.start, &self.name) {
            lock(self.bridge).classes.refuse_resolution(self.start, &self.name);
        }
        Ok(())
    }

    fn found(&self) -> Result<bool, String> {
        Ok(lock(self.bridge).answers(self.start, &self.name))
    }

    fn takes_part(&self) -> Result<bool, String> {
        let mut bridge_guard = lock(self.bridge);
        if [
            "forwardingTargetForSelector:",
            "methodSignatureForSelector:",
            "forwardInvocation:",
        ]
        .iter()
        .any(|selector| bridge_guard.game_answers(self.isa, selector))
        {
            return Ok(true);
        }
        let host = bridge_guard.host_object_for(self.guest, self.receiver)?;
        drop(bridge_guard);
        Ok(forward::is_proxy_object(host))
    }

    fn responds(&self, selector: &str) -> Result<bool, String> {
        Ok(lock(self.bridge).answers(self.isa, selector))
    }

    fn ask(&self, selector: &str) -> Result<u32, String> {
        Ctx {
            bridge: self.bridge,
            g: self.guest,
        }
        .send(self.receiver, selector, &[self.selector])
    }
}

/// The 32-bit game's side of `NSInvocation` (implements `invocation::GuestInvocations`).
struct Hooks {
    bridge: &'static Mutex<Bridge>,
    guest: &'static dyn GuestSide,
}

impl invocation::GuestInvocations for Hooks {
    fn invoke(&self, types: &str, arguments: &[Vec<u8>]) -> Result<Vec<u8>, String> {
        let (bridge, guest) = (self.bridge, self.guest);
        let signature = Signature::parse_method(types)?;
        let size = signature.ret.guest_size();
        let stret = signature.ret.guest_returns_in_memory();
        let mut words = vec![0u32; signature.guest_total_words() as usize];
        let buffer = stret.then(|| guest.alloc(size));
        if let Some(buffer) = buffer {
            guest.write(buffer, &vec![0; size as usize]);
            words[0] = buffer;
        }
        for ((argument_type, offset), bytes) in signature.args.iter().zip(signature.guest_arg_words()).zip(arguments) {
            let mut padded = bytes.clone();
            padded.resize((argument_type.guest_size().div_ceil(4).max(1) * 4) as usize, 0);
            for (word_index, chunk) in padded.chunks(4).enumerate() {
                words[offset as usize + word_index] = u32::from_le_bytes(chunk.try_into().unwrap());
            }
        }
        let get = |i: u32| words.get(i as usize).copied().unwrap_or(0);
        let kind = if stret { SendKind::Stret } else { SendKind::Normal };
        let keep_going = KEEP_GOING.load(Ordering::Relaxed);
        let return_value = super::functions::skip_missing(send_from_guest(bridge, guest, kind, &get), keep_going);
        let result = match (buffer, &return_value) {
            (Some(buffer), Ok(_)) => guest.read(buffer, size),
            _ => return_value
                .as_ref()
                .map(|pair| [pair.r0.to_le_bytes(), pair.r1.to_le_bytes()].concat())
                .unwrap_or_default(),
        };
        if let Some(buffer) = buffer {
            guest.free(buffer);
        }
        return_value.map(|_| result)
    }

    fn object_to_host(&self, guest_object: u32) -> usize {
        lock(self.bridge).host_object_for(self.guest, guest_object).unwrap_or(0)
    }

    fn object_to_guest(&self, host_object: usize) -> u32 {
        lock(self.bridge).guest_object(self.guest, host_object).unwrap_or(0)
    }

    fn selector_to_host(&self, guest_selector: u32) -> usize {
        if guest_selector == 0 {
            return 0;
        }
        let name = lock(self.bridge).selector_name(self.guest, guest_selector);
        runtime::sel(&name)
    }

    fn selector_to_guest(&self, host_selector: usize) -> u32 {
        if host_selector == 0 {
            return 0;
        }
        let name = unsafe { runtime::cstr(host_selector) };
        lock(self.bridge).guest_selector(self.guest, &name)
    }

    fn keep(&self, kind: &str, word: u32) -> u32 {
        let context = Ctx {
            bridge: self.bridge,
            g: self.guest,
        };
        let kept = match kind {
            "@?" => super::functions::block_copy(&context, word),
            "@" => context.send(word, "retain", &[]).map(|_| word),
            _ => {
                // A C string: copy into guest memory owned by the invocation.
                let text = unsafe { std::ffi::CStr::from_ptr(self.guest.host_address(word) as *const libc::c_char) }
                    .to_bytes_with_nul()
                    .to_vec();
                let copy = self.guest.alloc(text.len() as u32);
                self.guest.write(copy, &text);
                Ok(copy)
            }
        };
        kept.unwrap_or_else(|error| {
            crate::log!("32-bit Objective-C: -retainArguments: {error}");
            word
        })
    }

    fn forward_from_host(&self, frame: &mut forward::Frame, signature: usize) -> Result<(), String> {
        // Same register layout as HostFrame (verified by the unit test below).
        let frame = unsafe { &mut *(frame as *mut forward::Frame as *mut HostFrame) };
        forward_host_message(self.bridge, self.guest, frame, signature)
    }
}

/// Connects `NSInvocation` objects with armv7 signatures to this game's bridge.
pub fn set_invocation_hooks(bridge: &'static Mutex<Bridge>, guest: &'static dyn GuestSide) {
    invocation::set_guest_invocations(Arc::new(Hooks { bridge, guest }));
}

/// Forwards a guest message that found no method, or returns `missing` if not forwarding.
pub(super) fn forward_message(
    bridge: &Mutex<Bridge>,
    guest: &dyn GuestSide,
    kind: SendKind,
    words: &dyn Fn(u32) -> u32,
    receiver: u32,
    start: u32,
    missing: &str,
) -> Result<GuestRet, String> {
    let stret = matches!(kind, SendKind::Stret | SendKind::Super2Stret);
    let selector = words(u32::from(stret) + 1);
    let isa = u32_at(guest, receiver);
    let name = lock(bridge).selector_name(guest, selector);
    let message = GuestMessage {
        bridge,
        guest,
        receiver,
        isa,
        start,
        selector,
        name,
    };
    let outcome = steps(&message)?;
    // Cache direct target forwarding when resolution was refused so future sends skip lookups.
    if matches!(outcome, Outcome::Target(_)) && start == isa && matches!(kind, SendKind::Normal | SendKind::Stret) {
        let mut bridge_guard = lock(bridge);
        if bridge_guard.classes.resolution_refused(isa, &message.name) {
            if let Lookup::Guest(method) = bridge_guard.classes.lookup(isa, "forwardingTargetForSelector:") {
                let implementation = method.imp;
                let forwarder = (
                    implementation,
                    bridge_guard.guest_selector(guest, "forwardingTargetForSelector:"),
                );
                bridge_guard.classes.remember_forward(isa, selector, forwarder);
            }
        }
    }
    finish(bridge, guest, kind, words, receiver, start, outcome, missing)
}

/// Fast path for a cached target-forwarding selector remembered by [`forward_message`].
///
/// Calls `-forwardingTargetForSelector:` directly via `forwarder` (`(implementation, selector)`)
/// and falls back to Apple's later forwarding steps if it returns `nil` or `self`.
pub(super) fn forward_remembered(
    bridge: &Mutex<Bridge>,
    guest: &dyn GuestSide,
    kind: SendKind,
    words: &dyn Fn(u32) -> u32,
    receiver: u32,
    forwarder: (u32, u32),
) -> Result<GuestRet, String> {
    let stret = matches!(kind, SendKind::Stret | SendKind::Super2Stret);
    let selector = words(u32::from(stret) + 1);
    let target = guest.call(forwarder.0, &[receiver, forwarder.1, selector])? as u32;
    let isa = u32_at(guest, receiver);
    let outcome = if target != 0 && target != receiver {
        Outcome::Target(target)
    } else {
        let name = lock(bridge).selector_name(guest, selector);
        steps_after_target(&GuestMessage {
            bridge,
            guest,
            receiver,
            isa,
            start: isa,
            selector,
            name,
        })?
    };
    finish(bridge, guest, kind, words, receiver, isa, outcome, "")
}

/// Step 3: wraps `words` in an armv7 `NSInvocation` and sends `-forwardInvocation:`.
///
/// Returns the invocation's result in guest register layout (or writes it to `words(0)` when
/// `stret` is true).
pub(super) fn forward_invocation(
    bridge: &Mutex<Bridge>,
    guest: &dyn GuestSide,
    receiver: u32,
    signature: usize,
    stret: bool,
    words: &dyn Fn(u32) -> u32,
) -> Result<GuestRet, String> {
    let types = invocation::signature_of(signature)
        .ok_or("-methodSignatureForSelector: did not answer an NSMethodSignature")?;
    let parsed = Signature::parse_method(&types.text)?;
    if parsed.ret.guest_returns_in_memory() != stret {
        return Err(format!(
            "forwarding by signature {:?}: the call and the signature disagree on a struct result",
            types.text
        ));
    }
    // Rebuild host ARM64 signatures using armv7 layout so argument sizes match guest words.
    let signature = match types.layout {
        Layout::Armv7 => signature,
        Layout::Arm64 => invocation::make_signature_in(&types.text, Layout::Armv7),
    };
    let arguments: Vec<Vec<u8>> = parsed
        .args
        .iter()
        .zip(parsed.guest_arg_words())
        .map(|(argument_type, offset)| convert::guest_bytes(words, offset, argument_type.guest_size()).to_vec())
        .collect();
    let host_invocation = invocation::new_invocation(signature);
    invocation::set_invocation_arguments(host_invocation, &arguments);
    let guest_invocation = lock(bridge).guest_object(guest, host_invocation)?;
    Ctx { bridge, g: guest }.send(receiver, "forwardInvocation:", &[guest_invocation])?;
    let result = invocation::invocation_result(host_invocation).unwrap_or_default();
    if stret {
        let destination = words(0);
        guest.write(destination, &result[..parsed.ret.guest_size() as usize]);
        return Ok(GuestRet { r0: destination, r1: 0 });
    }
    Ok(convert::guest_ret_from_bytes(&parsed.ret, &result))
}

/// Handles `-forwardInvocation:` on root classes: `NSObject` calls `-doesNotRecognizeSelector:`
/// and `NSProxy` raises an abstract-method exception.
pub(super) fn root_forward_invocation(
    bridge: &Mutex<Bridge>,
    guest: &dyn GuestSide,
    receiver: u32,
    invocation_object: u32,
) -> Result<GuestRet, String> {
    let host_receiver = lock(bridge).host_object_for(guest, receiver)?;
    if forward::is_proxy_object(host_receiver) {
        let exception = proxy_abstract_exception("forwardInvocation:");
        return throw_in_guest(&mut lock(bridge), guest, exception);
    }
    let host_invocation = lock(bridge).host_object_for(guest, invocation_object)?;
    let host_selector = runtime::send(host_invocation, "selector", &[]);
    let name = unsafe { runtime::cstr(host_selector) };
    let guest_selector = lock(bridge).guest_selector(guest, &name);
    Ctx { bridge, g: guest }.send(receiver, "doesNotRecognizeSelector:", &[guest_selector])?;
    Ok(GuestRet { r0: 0, r1: 0 })
}

fn lock(bridge: &Mutex<Bridge>) -> MutexGuard<'_, Bridge> {
    bridge.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn u32_at(guest: &dyn GuestSide, address: u32) -> u32 {
    guest.read_u32(address)
}

/// Completes forwarding according to the [`Outcome`] from Apple's four-step sequence.
#[allow(clippy::too_many_arguments)]
fn finish(
    bridge: &Mutex<Bridge>,
    guest: &dyn GuestSide,
    kind: SendKind,
    words: &dyn Fn(u32) -> u32,
    receiver: u32,
    start: u32,
    outcome: Outcome<u32>,
    missing: &str,
) -> Result<GuestRet, String> {
    let stret = matches!(kind, SendKind::Stret | SendKind::Super2Stret);
    let first = u32::from(stret);
    let selector = words(first + 1);
    // Replace the receiver word (a super send stores its objc_super pair there).
    let as_sent = |target: u32| move |i: u32| if i == first { target } else { words(i) };
    let plain = if stret { SendKind::Stret } else { SendKind::Normal };
    match outcome {
        Outcome::Resolved => {
            RESOLVING.with(|resolving| resolving.borrow_mut().push((start, selector)));
            let result = send_from_guest(bridge, guest, kind, words);
            RESOLVING.with(|resolving| resolving.borrow_mut().retain(|entry| *entry != (start, selector)));
            result
        }
        Outcome::Target(target) => send_from_guest(bridge, guest, plain, &as_sent(target)),
        Outcome::Signature(signature) => {
            let host = lock(bridge).host_object_for(guest, signature)?;
            forward_invocation(bridge, guest, receiver, host, stret, &as_sent(receiver))
        }
        Outcome::Unrecognized => {
            Ctx { bridge, g: guest }.send(receiver, "doesNotRecognizeSelector:", &[selector])?;
            Ok(GuestRet {
                r0: if stret { words(0) } else { 0 },
                r1: 0,
            })
        }
        Outcome::Missing => Err(missing.to_string()),
    }
}

#[cfg(feature = "own_tests")]
mod tests {
    #[own_test]
    fn forwarding_frame_matches_bridge_host_frame() {
        use crate::apple_objects::forward::Frame;
        use std::mem::{offset_of, size_of};
        assert_eq!(size_of::<Frame>(), size_of::<super::HostFrame>());
        assert_eq!(offset_of!(Frame, d), offset_of!(super::HostFrame, d));
        assert_eq!(offset_of!(Frame, stack), offset_of!(super::HostFrame, stack));
        assert_eq!(offset_of!(Frame, ret_x), offset_of!(super::HostFrame, ret));
        assert_eq!(offset_of!(Frame, ret_d), offset_of!(super::HostFrame, ret) + 16);
    }
}
