//! Real ARM64 `getcontext`, `setcontext`, `makecontext`, and `swapcontext` with Darwin `ucontext_t`.
//!
//! Used by `super::register` (replacing the old `ENOTSUP` stubs in `super::remaining_calls`). Uses
//! `crate::apple_system::signals` for Darwin 32-bit signal mask save/restore, `crate::apple_system::set_host_errno`,
//! and `crate::loader::symbols::Registry`.
//!
//! Matches Darwin ARM64 `struct __darwin_ucontext` (with inline `struct __darwin_mcontext64` at
//! offset 64, total 880 bytes) and Apple's ARM64 variadic stack ABI for `makecontext`.
//!
//! Main parts, in order: Darwin `ucontext_t`/`mcontext64` structs and layout assertions, ARM64
//! assembly entry points and return trampoline, Rust helpers, and `register`.

use std::mem::{offset_of, size_of};

use crate::apple_system::set_host_errno;
use crate::apple_system::signals::{self, APPLE_SIG_BLOCK, APPLE_SIG_SETMASK};
use crate::loader::symbols::Registry;

const MACHINE_CONTEXT_BYTES: usize = 816;
const REGISTER_ARGUMENT_SLOTS: usize = 8;
const MINIMUM_STACK_BYTES: usize = 64;

/// Darwin `stack_t` (`struct __darwin_sigaltstack`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AppleStack {
    pub pointer: *mut libc::c_void,
    pub size: usize,
    pub flags: i32,
    pub padding: i32,
}

/// Darwin ARM64 `struct __darwin_mcontext64` (816 bytes, 16-byte aligned).
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct AppleMachineContext {
    pub exception: [u64; 2],
    pub registers: [u64; 29],
    pub frame_pointer: u64,
    pub link_register: u64,
    pub stack_pointer: u64,
    pub program_counter: u64,
    pub flags: u32,
    pub flags_padding: u32,
    pub vectors: [[u64; 2]; 32],
    pub fp_status: u32,
    pub fp_control: u32,
    pub neon_padding: u64,
}

/// Darwin ARM64 `ucontext_t` with inline `__mcontext_data` (880 bytes).
#[repr(C, align(16))]
pub struct AppleUserContext {
    pub on_stack: i32,
    pub signal_mask: u32,
    pub stack: AppleStack,
    pub link: *mut AppleUserContext,
    pub machine_size: usize,
    pub machine: *mut AppleMachineContext,
    pub machine_data: AppleMachineContext,
}

// Verify exact Darwin ARM64 offsets used by the assembly routines below.
const _: () = {
    assert!(size_of::<AppleStack>() == 24);
    assert!(size_of::<AppleMachineContext>() == MACHINE_CONTEXT_BYTES);
    assert!(offset_of!(AppleMachineContext, registers) == 16);
    assert!(offset_of!(AppleMachineContext, frame_pointer) == 248);
    assert!(offset_of!(AppleMachineContext, link_register) == 256);
    assert!(offset_of!(AppleMachineContext, stack_pointer) == 264);
    assert!(offset_of!(AppleMachineContext, program_counter) == 272);
    assert!(offset_of!(AppleMachineContext, vectors) == 288);
    assert!(offset_of!(AppleMachineContext, fp_status) == 800);
    assert!(offset_of!(AppleMachineContext, fp_control) == 804);
    assert!(offset_of!(AppleUserContext, signal_mask) == 4);
    assert!(offset_of!(AppleUserContext, stack) == 8);
    assert!(offset_of!(AppleUserContext, link) == 32);
    assert!(offset_of!(AppleUserContext, machine_size) == 40);
    assert!(offset_of!(AppleUserContext, machine) == 48);
    assert!(offset_of!(AppleUserContext, machine_data) == 64);
    assert!(size_of::<AppleUserContext>() == 880);
};

std::arch::global_asm!(
    // int getcontext(ucontext_t *ucp)
    ".globl gamebridge_getcontext",
    ".p2align 2",
    "gamebridge_getcontext:",
    "cbz x0, .Lgb_ucontext_einval",
    "stp x29, x30, [sp, #-32]!",
    "str x0, [sp, #16]",
    "mov x29, sp",
    "bl gamebridge_ucontext_save_mask",
    "ldr x0, [sp, #16]",
    "ldp x29, x30, [sp], #32",
    "add x1, x0, #64",
    "str x1, [x0, #48]",
    "mov x2, #816",
    "str x2, [x0, #40]",
    "str xzr, [x1, #16]",
    "stp x19, x20, [x1, #168]",
    "stp x21, x22, [x1, #184]",
    "stp x23, x24, [x1, #200]",
    "stp x25, x26, [x1, #216]",
    "stp x27, x28, [x1, #232]",
    "stp x29, x30, [x1, #248]",
    "mov x2, sp",
    "stp x2, x30, [x1, #264]",
    "str q8,  [x1, #416]",
    "str q9,  [x1, #432]",
    "str q10, [x1, #448]",
    "str q11, [x1, #464]",
    "str q12, [x1, #480]",
    "str q13, [x1, #496]",
    "str q14, [x1, #512]",
    "str q15, [x1, #528]",
    "mrs x2, fpsr",
    "mrs x3, fpcr",
    "str w2, [x1, #800]",
    "str w3, [x1, #804]",
    "mov w0, #0",
    "ret",
    // int setcontext(const ucontext_t *ucp)
    ".globl gamebridge_setcontext",
    ".p2align 2",
    "gamebridge_setcontext:",
    "cbz x0, .Lgb_ucontext_einval",
    "stp x29, x30, [sp, #-16]!",
    "mov x29, sp",
    "bl gamebridge_ucontext_restore_mask",
    "mov x17, x0",
    "ldr w2, [x17, #800]",
    "ldr w3, [x17, #804]",
    "msr fpsr, x2",
    "msr fpcr, x3",
    "ldr q8,  [x17, #416]",
    "ldr q9,  [x17, #432]",
    "ldr q10, [x17, #448]",
    "ldr q11, [x17, #464]",
    "ldr q12, [x17, #480]",
    "ldr q13, [x17, #496]",
    "ldr q14, [x17, #512]",
    "ldr q15, [x17, #528]",
    "ldp x19, x20, [x17, #168]",
    "ldp x21, x22, [x17, #184]",
    "ldp x23, x24, [x17, #200]",
    "ldp x25, x26, [x17, #216]",
    "ldp x27, x28, [x17, #232]",
    "ldp x29, x30, [x17, #248]",
    "ldp x15, x16, [x17, #264]",
    "mov sp, x15",
    "ldp x0, x1, [x17, #16]",
    "ldp x2, x3, [x17, #32]",
    "ldp x4, x5, [x17, #48]",
    "ldp x6, x7, [x17, #64]",
    "br x16",
    // int swapcontext(ucontext_t *oucp, const ucontext_t *ucp)
    ".globl gamebridge_swapcontext",
    ".p2align 2",
    "gamebridge_swapcontext:",
    "cbz x0, .Lgb_ucontext_einval",
    "cbz x1, .Lgb_ucontext_einval",
    "stp x29, x30, [sp, #-32]!",
    "stp x0, x1, [sp, #16]",
    "mov x29, sp",
    "bl gamebridge_ucontext_save_mask",
    "ldp x0, x1, [sp, #16]",
    "ldp x29, x30, [sp], #32",
    "add x2, x0, #64",
    "str x2, [x0, #48]",
    "mov x3, #816",
    "str x3, [x0, #40]",
    "str xzr, [x2, #16]",
    "stp x19, x20, [x2, #168]",
    "stp x21, x22, [x2, #184]",
    "stp x23, x24, [x2, #200]",
    "stp x25, x26, [x2, #216]",
    "stp x27, x28, [x2, #232]",
    "stp x29, x30, [x2, #248]",
    "mov x3, sp",
    "stp x3, x30, [x2, #264]",
    "str q8,  [x2, #416]",
    "str q9,  [x2, #432]",
    "str q10, [x2, #448]",
    "str q11, [x2, #464]",
    "str q12, [x2, #480]",
    "str q13, [x2, #496]",
    "str q14, [x2, #512]",
    "str q15, [x2, #528]",
    "mrs x3, fpsr",
    "mrs x4, fpcr",
    "str w3, [x2, #800]",
    "str w4, [x2, #804]",
    "mov x0, x1",
    "b gamebridge_setcontext",
    // void makecontext(ucontext_t *ucp, void (*func)(void), int argc, ...)
    ".globl gamebridge_makecontext",
    ".p2align 2",
    "gamebridge_makecontext:",
    "mov x3, sp",
    "b gamebridge_makecontext_impl",
    // Return landing pad for contexts built by makecontext: follows uc_link or exits.
    ".globl gamebridge_ucontext_trampoline",
    ".p2align 2",
    "gamebridge_ucontext_trampoline:",
    "cbz x19, .Lgb_ucontext_exit",
    "ldr x0, [x19, #32]",
    "cbnz x0, gamebridge_setcontext",
    ".Lgb_ucontext_exit:",
    "b gamebridge_ucontext_exit",
    ".Lgb_ucontext_einval:",
    "b gamebridge_ucontext_einval",
);

extern "C" {
    fn gamebridge_getcontext(context: *mut AppleUserContext) -> i32;
    fn gamebridge_setcontext(context: *const AppleUserContext) -> i32;
    fn gamebridge_swapcontext(old: *mut AppleUserContext, next: *const AppleUserContext) -> i32;
    fn gamebridge_makecontext();
    fn gamebridge_ucontext_trampoline();
}

#[no_mangle]
unsafe extern "C" fn gamebridge_ucontext_einval() -> i32 {
    set_host_errno(libc::EINVAL);
    -1
}

#[no_mangle]
unsafe extern "C" fn gamebridge_ucontext_save_mask(context: *mut AppleUserContext) {
    let mut mask = 0u32;
    signals::change_mask(APPLE_SIG_BLOCK, std::ptr::null(), &mut mask);
    (*context).signal_mask = mask;
}

#[no_mangle]
unsafe extern "C" fn gamebridge_ucontext_restore_mask(context: *const AppleUserContext) -> *const AppleMachineContext {
    let mask = (*context).signal_mask;
    signals::change_mask(APPLE_SIG_SETMASK, &mask, std::ptr::null_mut());
    if (*context).machine.is_null() {
        std::ptr::addr_of!((*context).machine_data)
    } else {
        (*context).machine
    }
}

#[no_mangle]
unsafe extern "C" fn gamebridge_makecontext_impl(
    context: *mut AppleUserContext,
    function: usize,
    argument_count: i32,
    stack_arguments: *const u64,
) {
    if context.is_null()
        || (*context).stack.pointer.is_null()
        || (*context).stack.size < MINIMUM_STACK_BYTES
        || argument_count < 0
    {
        set_host_errno(libc::EINVAL);
        return;
    }
    let stack_base = (*context).stack.pointer as usize;
    let Some(stack_end) = stack_base.checked_add((*context).stack.size) else {
        set_host_errno(libc::EINVAL);
        return;
    };
    let stack_top = stack_end & !15usize;
    let count = argument_count as usize;
    let overflow_count = count.saturating_sub(REGISTER_ARGUMENT_SLOTS);
    // Darwin's ARM64 variadic input uses 8-byte slots, while fixed `int` stack arguments pack in 4-byte slots.
    let Some(overflow_bytes) = overflow_count
        .checked_mul(size_of::<i32>())
        .and_then(|bytes| bytes.checked_add(15))
        .map(|bytes| bytes & !15usize)
    else {
        set_host_errno(libc::EINVAL);
        return;
    };
    let Some(required_bytes) = overflow_bytes.checked_add(MINIMUM_STACK_BYTES) else {
        set_host_errno(libc::EINVAL);
        return;
    };
    let Some(available_bytes) = stack_top.checked_sub(stack_base) else {
        set_host_errno(libc::EINVAL);
        return;
    };
    if available_bytes < required_bytes {
        set_host_errno(libc::EINVAL);
        return;
    }
    let stack_pointer = stack_top - overflow_bytes;

    if (*context).machine.is_null() {
        (*context).machine = std::ptr::addr_of_mut!((*context).machine_data);
        (*context).machine_size = MACHINE_CONTEXT_BYTES;
    }
    let machine = &mut *(*context).machine;

    for index in 0..count.min(REGISTER_ARGUMENT_SLOTS) {
        machine.registers[index] = stack_arguments.add(index).read_unaligned();
    }
    for index in 0..overflow_count {
        let value = stack_arguments.add(REGISTER_ARGUMENT_SLOTS + index).read_unaligned() as i32;
        (stack_pointer as *mut i32).add(index).write(value);
    }

    // Callee-saved x19 carries `context` across `function` so the trampoline can read `uc_link`.
    machine.registers[19] = context as usize as u64;
    machine.frame_pointer = 0;
    machine.link_register = gamebridge_ucontext_trampoline as usize as u64;
    machine.stack_pointer = stack_pointer as u64;
    machine.program_counter = function as u64;
}

#[no_mangle]
unsafe extern "C" fn gamebridge_ucontext_exit() -> ! {
    libc::exit(0);
}

/// Registers `getcontext`, `setcontext`, `makecontext`, and `swapcontext`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("getcontext", gamebridge_getcontext as usize);
    registry.function("setcontext", gamebridge_setcontext as usize);
    registry.function("makecontext", gamebridge_makecontext as usize);
    registry.function("swapcontext", gamebridge_swapcontext as usize);
}
