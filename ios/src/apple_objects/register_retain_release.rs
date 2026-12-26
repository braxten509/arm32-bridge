//! `objc_retain_xN` and `objc_release_xN`: retain and release for an object held in any register.
//!
//! Newer compilers call these instead of moving the object into `x0` first, so the caller may
//! keep live values in registers that an ordinary call would overwrite.
//!
//! Every entry therefore saves `x0`-`x15` and `q0`-`q31` around the Rust call. A retain entry
//! also leaves the object in `x0`, as `objc_retain` returns it.
//!
//! Used by `apple_objects::swift_bridge::register`. Uses `crate::apple::shared::counted` and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: the register-saving wrappers, the per-register entry points and their
//! registration, and the two Rust functions they reach.

use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

/// Assembles one wrapper: the object arrives in `x16`, `target` is called with it in `x0`, and
/// every register the game may still be using comes back unchanged.
macro_rules! keeping_registers {
    ($entry:literal, $target:literal, $keep_result:literal) => {
        std::arch::global_asm!(
            ".p2align 2",
            concat!(".globl ", $entry),
            concat!($entry, ":"),
            ".cfi_startproc",
            "sub sp, sp, #656",
            ".cfi_def_cfa_offset 656",
            "stp x29, x30, [sp]",
            ".cfi_offset x29, -656",
            ".cfi_offset x30, -648",
            "mov x29, sp",
            "stp x0, x1, [sp, #16]",
            "stp x2, x3, [sp, #32]",
            "stp x4, x5, [sp, #48]",
            "stp x6, x7, [sp, #64]",
            "stp x8, x9, [sp, #80]",
            "stp x10, x11, [sp, #96]",
            "stp x12, x13, [sp, #112]",
            "stp x14, x15, [sp, #128]",
            "stp q0, q1, [sp, #144]",
            "stp q2, q3, [sp, #176]",
            "stp q4, q5, [sp, #208]",
            "stp q6, q7, [sp, #240]",
            "stp q8, q9, [sp, #272]",
            "stp q10, q11, [sp, #304]",
            "stp q12, q13, [sp, #336]",
            "stp q14, q15, [sp, #368]",
            "stp q16, q17, [sp, #400]",
            "stp q18, q19, [sp, #432]",
            "stp q20, q21, [sp, #464]",
            "stp q22, q23, [sp, #496]",
            "stp q24, q25, [sp, #528]",
            "stp q26, q27, [sp, #560]",
            "stp q28, q29, [sp, #592]",
            "stp q30, q31, [sp, #624]",
            "mov x0, x16",
            concat!("bl ", $target),
            $keep_result,
            "ldp q30, q31, [sp, #624]",
            "ldp q28, q29, [sp, #592]",
            "ldp q26, q27, [sp, #560]",
            "ldp q24, q25, [sp, #528]",
            "ldp q22, q23, [sp, #496]",
            "ldp q20, q21, [sp, #464]",
            "ldp q18, q19, [sp, #432]",
            "ldp q16, q17, [sp, #400]",
            "ldp q14, q15, [sp, #368]",
            "ldp q12, q13, [sp, #336]",
            "ldp q10, q11, [sp, #304]",
            "ldp q8, q9, [sp, #272]",
            "ldp q6, q7, [sp, #240]",
            "ldp q4, q5, [sp, #208]",
            "ldp q2, q3, [sp, #176]",
            "ldp q0, q1, [sp, #144]",
            "ldp x14, x15, [sp, #128]",
            "ldp x12, x13, [sp, #112]",
            "ldp x10, x11, [sp, #96]",
            "ldp x8, x9, [sp, #80]",
            "ldp x6, x7, [sp, #64]",
            "ldp x4, x5, [sp, #48]",
            "ldp x2, x3, [sp, #32]",
            "ldp x0, x1, [sp, #16]",
            "ldp x29, x30, [sp]",
            "add sp, sp, #656",
            ".cfi_def_cfa_offset 0",
            ".cfi_restore x29",
            ".cfi_restore x30",
            "ret",
            ".cfi_endproc",
        );
    };
}

// The retain wrapper overwrites the saved x0 with the call's result.
keeping_registers!(
    "ios_retain_keeping_registers",
    "ios_register_objc_retain",
    "str x0, [sp, #16]"
);
keeping_registers!("ios_release_keeping_registers", "ios_register_objc_release", "");

macro_rules! register_entry_points {
    ($($register:ident: $retain:ident, $release:ident;)*) => {
        $(
            std::arch::global_asm!(
                ".p2align 2",
                concat!(".globl ", stringify!($retain)),
                concat!(stringify!($retain), ":"),
                concat!("mov x16, ", stringify!($register)),
                "b ios_retain_keeping_registers",
                concat!(".globl ", stringify!($release)),
                concat!(stringify!($release), ":"),
                concat!("mov x16, ", stringify!($register)),
                "b ios_release_keeping_registers",
            );
        )*
        extern "C" {
            $(
                fn $retain();
                fn $release();
            )*
        }

        /// Registers `objc_retain_xN` and `objc_release_xN` for every register a compiler uses.
        pub(super) fn register(registry: &mut Registry) {
            $(
                registry.function(concat!("objc_retain_", stringify!($register)), $retain as usize);
                registry.function(concat!("objc_release_", stringify!($register)), $release as usize);
            )*
        }
    };
}

register_entry_points! {
    x0: ios_objc_retain_x0, ios_objc_release_x0;
    x1: ios_objc_retain_x1, ios_objc_release_x1;
    x2: ios_objc_retain_x2, ios_objc_release_x2;
    x3: ios_objc_retain_x3, ios_objc_release_x3;
    x4: ios_objc_retain_x4, ios_objc_release_x4;
    x5: ios_objc_retain_x5, ios_objc_release_x5;
    x6: ios_objc_retain_x6, ios_objc_release_x6;
    x7: ios_objc_retain_x7, ios_objc_release_x7;
    x8: ios_objc_retain_x8, ios_objc_release_x8;
    x9: ios_objc_retain_x9, ios_objc_release_x9;
    x10: ios_objc_retain_x10, ios_objc_release_x10;
    x11: ios_objc_retain_x11, ios_objc_release_x11;
    x12: ios_objc_retain_x12, ios_objc_release_x12;
    x13: ios_objc_retain_x13, ios_objc_release_x13;
    x14: ios_objc_retain_x14, ios_objc_release_x14;
    x15: ios_objc_retain_x15, ios_objc_release_x15;
    x19: ios_objc_retain_x19, ios_objc_release_x19;
    x20: ios_objc_retain_x20, ios_objc_release_x20;
    x21: ios_objc_retain_x21, ios_objc_release_x21;
    x22: ios_objc_retain_x22, ios_objc_release_x22;
    x23: ios_objc_retain_x23, ios_objc_release_x23;
    x24: ios_objc_retain_x24, ios_objc_release_x24;
    x25: ios_objc_retain_x25, ios_objc_release_x25;
    x26: ios_objc_retain_x26, ios_objc_release_x26;
    x27: ios_objc_retain_x27, ios_objc_release_x27;
    x28: ios_objc_retain_x28, ios_objc_release_x28;
}

#[no_mangle]
extern "C-unwind" fn ios_register_objc_retain(object: Id) -> Id {
    counted::retain(object)
}

#[no_mangle]
extern "C-unwind" fn ios_register_objc_release(object: Id) {
    counted::release_for_game(object);
}
