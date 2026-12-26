//! Message forwarding in Apple's exact four-step order for 64-bit and 32-bit senders.
//!
//! [`steps`] is shared by both kinds of game; this file drives it for 64-bit senders
//! (`objc_msgSend`'s lookup, `runtime::send`, and `fw/touch.rs`), while
//! `guest32/objc/forward.rs` drives it for 32-bit ones. Uses `super::runtime` and
//! `crate::apple::core_data::invocation`.
//!
//! 1. +resolveInstanceMethod: / +resolveClassMethod: may add the method;
//! 2. -forwardingTargetForSelector: may name another receiver for the same
//!    message (same registers: objc_msgSend's saved receiver is replaced);
//! 3. -methodSignatureForSelector: gives the types: the message becomes an
//!    NSInvocation for -forwardInvocation:, whose result goes back;
//! 4. otherwise -doesNotRecognizeSelector:.
//!
//! Steps 2-4 are only taken for classes that take part (a forwarding method
//! of their own, or an NSProxy). A plain class missing a method keeps the
//! missing-method report: usually our layer lacks an Apple method there.
//!
//! Main parts, in order: the `Forwarding` trait, `Outcome` and `Frame` types,
//! shared step drivers, host proxy checks, `after_miss` entry point, and the
//! ARM64 forwarding trampoline.

use std::cell::Cell;

use super::runtime::{self, lock, Class, Id, Imp, Sel};

const MAX_SUPERCLASS_DEPTH: usize = 256;
const FORWARDING_SELECTORS: [&str; 3] = [
    "forwardingTargetForSelector:",
    "methodSignatureForSelector:",
    "forwardInvocation:",
];

thread_local! {
    /// The signature step 3 found, for the forwarding trampoline that runs
    /// next on this thread: (receiver, selector, NSMethodSignature).
    static PENDING: Cell<Option<(Id, Sel, Id)>> = const { Cell::new(None) };
}

/// What a sender gives the shared steps: messages to the receiver.
pub trait Forwarding {
    type Value: Copy + PartialEq + Default;
    fn receiver(&self) -> Self::Value;
    /// Step 1: give the lookup class's resolver the selector.
    fn resolve(&self) -> Result<(), String>;
    /// Whether the method can be found now, whatever the resolver returned
    /// (objc4 looks it up again either way).
    fn found(&self) -> Result<bool, String>;
    /// Whether steps 2-4 apply (see the file's notes).
    fn takes_part(&self) -> Result<bool, String>;
    /// Whether the receiver answers `selector` itself (forwarding methods
    /// are only sent when it does, as Apple's runtime checks).
    fn responds(&self, selector: &str) -> Result<bool, String>;
    /// [receiver selector:_cmd] for the forwarding methods.
    fn ask(&self, selector: &str) -> Result<Self::Value, String>;
}

/// Where a message that found no method goes.
#[derive(Debug, PartialEq)]
pub enum Outcome<V> {
    /// The method exists now: send it again.
    Resolved,
    /// The same message to another receiver.
    Target(V),
    /// An NSInvocation by this NSMethodSignature for -forwardInvocation:.
    Signature(V),
    /// -doesNotRecognizeSelector:.
    Unrecognized,
    /// Not forwarded: the missing-method report.
    Missing,
}

/// The registers of a forwarded call, filled by the trampoline: x0-x8,
/// d0-d7, the caller's stack arguments, and the result registers. The same
/// layout as the 32-bit bridge's HostFrame.
#[repr(C)]
#[derive(Debug, Default)]
pub struct Frame {
    pub x: [u64; 9],
    pub d: [u64; 8],
    pub stack: usize,
    pub ret_x: [u64; 2],
    pub ret_d: [u64; 4],
}

/// A 64-bit message: the receiver, its class and the class the method was
/// looked up from (a super call's start).
struct HostMessage {
    receiver: Id,
    isa: Class,
    start: Class,
    selector: Sel,
}

impl Forwarding for HostMessage {
    type Value = Id;

    fn receiver(&self) -> Id {
        self.receiver
    }

    fn resolve(&self) -> Result<(), String> {
        let (start, meta, nonmeta) = {
            let runtime = lock();
            match runtime.classes.get(&self.start) {
                Some(record) => (self.start, record.meta, record.partner),
                None => return Ok(()),
            }
        };
        if lock().resolution_refused(start, self.selector) {
            return Ok(());
        }
        if meta {
            // The class object answers +resolveClassMethod:.
            if runtime::responds(nonmeta, "resolveClassMethod:") {
                runtime::send(nonmeta, "resolveClassMethod:", &[self.selector]);
            }
            // objc4 then sends +resolveInstanceMethod: to the metaclass and
            // looks again (the metaclass's class methods are the root's).
            if lock().lookup(start, self.selector).is_none() && runtime::responds(start, "resolveInstanceMethod:") {
                runtime::send(start, "resolveInstanceMethod:", &[self.selector]);
            }
        } else if runtime::responds(start, "resolveInstanceMethod:") {
            runtime::send(start, "resolveInstanceMethod:", &[self.selector]);
        }
        if lock().lookup(start, self.selector).is_none() {
            lock().refuse_resolution(start, self.selector);
        }
        Ok(())
    }

    fn found(&self) -> Result<bool, String> {
        Ok(lock().lookup(self.start, self.selector).is_some())
    }

    fn takes_part(&self) -> Result<bool, String> {
        Ok(host_class_forwards(self.isa))
    }

    fn responds(&self, selector: &str) -> Result<bool, String> {
        Ok(runtime::responds(self.receiver, selector))
    }

    fn ask(&self, selector: &str) -> Result<Id, String> {
        Ok(runtime::send(self.receiver, selector, &[self.selector]))
    }
}

/// Step 1 alone, for `class_getMethodImplementation`: the class's resolver may add the method.
pub(crate) fn resolve_method(class: Class, selector: Sel) {
    let message = HostMessage {
        receiver: 0,
        isa: class,
        start: class,
        selector,
    };
    if let Err(error) = message.resolve() {
        crate::log!("resolving {}: {error}", lock().sel_name(selector));
    }
}

/// Apple's forwarding steps, in order.
pub fn steps<F: Forwarding>(forwarding: &F) -> Result<Outcome<F::Value>, String> {
    forwarding.resolve()?;
    if forwarding.found()? {
        return Ok(Outcome::Resolved);
    }
    if !forwarding.takes_part()? {
        return Ok(Outcome::Missing);
    }
    let nil = F::Value::default();
    if forwarding.responds("forwardingTargetForSelector:")? {
        let target = forwarding.ask("forwardingTargetForSelector:")?;
        if target != nil && target != forwarding.receiver() {
            return Ok(Outcome::Target(target));
        }
    }
    steps_after_target(forwarding)
}

/// The steps after -forwardingTargetForSelector: answered nil or the
/// receiver itself.
pub fn steps_after_target<F: Forwarding>(forwarding: &F) -> Result<Outcome<F::Value>, String> {
    let nil = F::Value::default();
    if forwarding.responds("methodSignatureForSelector:")? {
        let signature = forwarding.ask("methodSignatureForSelector:")?;
        if signature != nil {
            return Ok(Outcome::Signature(signature));
        }
    }
    Ok(Outcome::Unrecognized)
}

/// Whether a host class (or metaclass) takes part in forwarding: one of the
/// forwarding methods is not a root class's default, or its root is NSProxy.
pub fn host_class_forwards(class: Class) -> bool {
    let runtime = lock();
    let is_default = |owner: Class| {
        runtime
            .classes
            .get(&owner)
            .is_some_and(|record| !record.from_game && matches!(record.name.as_str(), "NSObject" | "NSProxy"))
    };
    let overrides = FORWARDING_SELECTORS.iter().any(|name| {
        let Some(selector) = runtime.selector(name) else {
            return false;
        };
        runtime
            .owner_of(class, selector)
            .is_some_and(|owner| !is_default(owner))
    });
    drop(runtime);
    overrides || is_proxy_class(class)
}

/// Whether a host object (or class) is an NSProxy (or a proxy class).
pub fn is_proxy_object(object: Id) -> bool {
    let class = lock().class_of(object);
    is_proxy_class(class)
}

/// Whether a host class (or metaclass) has NSProxy at its root.
pub fn is_proxy_class(class: Class) -> bool {
    let runtime = lock();
    let mut root = class;
    for _ in 0..MAX_SUPERCLASS_DEPTH {
        match runtime.classes.get(&root).map(|record| record.superclass) {
            Some(parent) if parent != 0 => root = parent,
            _ => break,
        }
    }
    runtime
        .classes
        .get(&root)
        .is_some_and(|record| record.name == "NSProxy" && !record.from_game)
}

/// A 64-bit message found no method from `start`: the method to run
/// instead, with `*receiver` possibly replaced (a forwarding target).
/// None: report it as missing.
pub(crate) fn after_miss(receiver: &mut Id, start: Class, selector: Sel, caller: usize) -> Option<Imp> {
    if let Some(answer) = super::endings::answer_for(*receiver, selector, caller) {
        return Some(answer);
    }
    let isa = lock().class_of(*receiver);
    let message = HostMessage {
        receiver: *receiver,
        isa,
        start,
        selector,
    };
    let outcome = match steps(&message) {
        Ok(outcome) => outcome,
        Err(error) => {
            crate::log!("forwarding {}: {error}", lock().sel_name(selector));
            Outcome::Missing
        }
    };
    match outcome {
        Outcome::Resolved => lock().lookup(start, selector),
        Outcome::Target(target) => {
            *receiver = target;
            Some(runtime::find_method(receiver, selector, caller))
        }
        Outcome::Signature(signature) => {
            PENDING.with(|cell| cell.set(Some((*receiver, selector, signature))));
            Some(ios_objc_forward as usize)
        }
        Outcome::Unrecognized => Some(unrecognized as usize),
        Outcome::Missing => None,
    }
}

/// Step 4 as a method: the message's own registers come in.
extern "C" fn unrecognized(receiver: Id, selector: Sel) -> usize {
    runtime::send(receiver, "doesNotRecognizeSelector:", &[selector]);
    0
}

std::arch::global_asm!(
    // Frame: x[9] @0, d[8] @72, stack @136, ret_x @144, ret_d @160.
    ".globl ios_objc_forward",
    ".p2align 2",
    "ios_objc_forward:",
    "stp x29, x30, [sp, #-208]!",
    "mov x29, sp",
    "add x9, sp, #16",
    "stp x0, x1, [x9, #0]",
    "stp x2, x3, [x9, #16]",
    "stp x4, x5, [x9, #32]",
    "stp x6, x7, [x9, #48]",
    "str x8, [x9, #64]",
    "stp d0, d1, [x9, #72]",
    "stp d2, d3, [x9, #88]",
    "stp d4, d5, [x9, #104]",
    "stp d6, d7, [x9, #120]",
    "add x10, sp, #208",
    "str x10, [x9, #136]",
    "stp xzr, xzr, [x9, #144]",
    "stp xzr, xzr, [x9, #160]",
    "stp xzr, xzr, [x9, #176]",
    "mov x0, x9",
    "bl ios_objc_forward_invocation",
    "add x9, sp, #16",
    "ldr x8, [x9, #64]",
    "ldp x0, x1, [x9, #144]",
    "ldp d0, d1, [x9, #160]",
    "ldp d2, d3, [x9, #176]",
    "ldp x29, x30, [sp], #208",
    "ret",
);

extern "C" {
    fn ios_objc_forward();
}

/// Step 3 with the message's registers: the NSInvocation, -forwardInvocation:,
/// and the invocation's result in the result registers.
#[no_mangle]
extern "C" fn ios_objc_forward_invocation(frame: *mut Frame) {
    let frame = unsafe { &mut *frame };
    let (receiver, selector) = (frame.x[0] as Id, frame.x[1] as Sel);
    let pending = PENDING
        .with(|cell| cell.take())
        .filter(|entry| entry.0 == receiver && entry.1 == selector)
        .map(|entry| entry.2);
    let signature = pending.unwrap_or_else(|| runtime::send(receiver, "methodSignatureForSelector:", &[selector]));
    let Some(types) = crate::apple::core_data::invocation::signature_of(signature) else {
        unrecognized(receiver, selector);
        return;
    };
    if types.layout == crate::apple::core_data::invocation::Layout::Armv7 {
        // A 32-bit game object forwards it: its bridge converts the registers.
        if let Some(bridge) = crate::apple::core_data::invocation::guest_invocations() {
            if let Err(error) = bridge.forward_from_host(frame, signature) {
                crate::log!(
                    "forwarding {} to a 32-bit game object: {error}",
                    lock().sel_name(selector)
                );
            }
        }
        return;
    }
    let arguments: Vec<_> = types.parts[1..]
        .iter()
        .map(|(_, argument_type)| argument_type.clone())
        .collect();
    let general_registers: [u64; 8] = frame.x[..8].try_into().unwrap();
    let values = crate::apple::core_data::invocation::capture(&arguments, &general_registers, &frame.d, frame.stack);
    let invocation = crate::apple::core_data::invocation::new_invocation(signature);
    crate::apple::core_data::invocation::set_invocation_arguments(invocation, &values);
    runtime::send(receiver, "forwardInvocation:", &[invocation]);
    let result = crate::apple::core_data::invocation::invocation_result(invocation).unwrap_or_default();
    crate::apple::core_data::invocation::place_result(
        &types.parts[0].1,
        &result,
        frame.x[8] as usize,
        &mut frame.ret_x,
        &mut frame.ret_d,
    );
}
