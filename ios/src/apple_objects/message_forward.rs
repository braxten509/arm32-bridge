//! `_objc_msgForward`: the code that stands for "this method is not implemented".
//!
//! Games compare method implementations with its address, and install it as a method to have
//! a selector forwarded. Used by `apple_objects::register` and by
//! `class_getMethodImplementation` (`address`). Uses `super::runtime` and the invocation
//! trampoline of `super::forward`.
//!
//! Main parts, in order: the ARM64 entry (every argument register kept), `register`,
//! `address`, and the step that asks `-forwardingTargetForSelector:`.

use crate::loader::symbols::Registry;

use super::runtime::{self, Id, Sel};

std::arch::global_asm!(
    ".globl ios_objc_message_forward",
    ".p2align 2",
    "ios_objc_message_forward:",
    ".cfi_startproc",
    "stp x29, x30, [sp, #-224]!",
    ".cfi_def_cfa_offset 224",
    ".cfi_offset x29, -224",
    ".cfi_offset x30, -216",
    "mov x29, sp",
    "stp x0, x1, [sp, #16]",
    "stp x2, x3, [sp, #32]",
    "stp x4, x5, [sp, #48]",
    "stp x6, x7, [sp, #64]",
    "str x8, [sp, #80]",
    "stp q0, q1, [sp, #96]",
    "stp q2, q3, [sp, #128]",
    "stp q4, q5, [sp, #160]",
    "stp q6, q7, [sp, #192]",
    // The saved receiver, which a forwarding target replaces; x1 is still the selector.
    "add x0, sp, #16",
    "bl ios_objc_forward_target",
    "mov x16, x0",
    "ldp q6, q7, [sp, #192]",
    "ldp q4, q5, [sp, #160]",
    "ldp q2, q3, [sp, #128]",
    "ldp q0, q1, [sp, #96]",
    "ldr x8, [sp, #80]",
    "ldp x6, x7, [sp, #64]",
    "ldp x4, x5, [sp, #48]",
    "ldp x2, x3, [sp, #32]",
    "ldp x0, x1, [sp, #16]",
    "ldp x29, x30, [sp], #224",
    ".cfi_def_cfa_offset 0",
    ".cfi_restore x29",
    ".cfi_restore x30",
    // Stack and return address are the caller's again: the next step runs as if called directly.
    "br x16",
    ".cfi_endproc",
);

extern "C" {
    fn ios_objc_message_forward();
    /// `super::forward`'s step 3: the message as an NSInvocation for `-forwardInvocation:`.
    fn ios_objc_forward();
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("_objc_msgForward", address());
}

/// The one address of `_objc_msgForward`.
pub(crate) fn address() -> usize {
    ios_objc_message_forward as usize
}

/// Picks where a forwarded message goes on: the same message to another receiver, or the
/// invocation steps (which end in `-doesNotRecognizeSelector:`). Code set with
/// `objc_setForwardHandler` takes the message instead, with its arguments as they came.
#[no_mangle]
extern "C-unwind" fn ios_objc_forward_target(saved_receiver: *mut Id, selector: Sel) -> usize {
    let handler = super::hooks::forward_handler();
    if handler != 0 {
        return handler;
    }
    let receiver = unsafe { *saved_receiver };
    // Only its own methods count here: asking the program would forward that question again.
    if runtime::imp_for(receiver, runtime::sel("forwardingTargetForSelector:")).is_some() {
        let target = runtime::send(receiver, "forwardingTargetForSelector:", &[selector]);
        if target != 0 && target != receiver {
            unsafe { *saved_receiver = target };
            return runtime::ios_objc_msgSend as usize;
        }
    }
    ios_objc_forward as usize
}
