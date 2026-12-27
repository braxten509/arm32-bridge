//! Groups of two to four vectors, such as `simd_float4x4` or a box of two corners, the way Apple's calls pass them.
//!
//! Apple's calls hand such a group over in the registers v0 to v3. Rust passes it through memory instead, so a method
//! that is written plainly reads a wrong address or leaves its answer where nobody looks.
//!
//! A method that takes a group names each vector as a parameter of its own.
//! One that returns a group is registered through `gives_vectors!`, and one that is asked for a group through `ask_vectors`.
//!
//! Used by Model I/O, MetalFX, GameplayKit and spatial sound. Uses `apple_objects::runtime`.
//!
//! Main parts, in order: `gives_vectors`, `ask_vectors`.

use std::arch::aarch64::{float32x4_t, vdupq_n_f64, vreinterpretq_f32_f64};

use crate::apple_objects::runtime::{Id, Sel};

/// The address to register for `$work`, a method that returns two to four vectors as a struct.
///
/// Rust writes such an answer to the address in x8. This gives it a place there and loads the registers from it. The
/// parameters stay where they are.
macro_rules! gives_vectors {
    ($work:path) => {{
        #[unsafe(naked)]
        unsafe extern "C" fn entry() {
            std::arch::naked_asm!(
                "stp x29, x30, [sp, #-80]!",
                "mov x29, sp",
                "add x8, sp, #16",
                "bl {work}",
                "ldp q0, q1, [sp, #16]",
                "ldp q2, q3, [sp, #48]",
                "ldp x29, x30, [sp], #80",
                "ret",
                work = sym $work,
            )
        }
        entry as *const () as usize
    }};
}
pub(crate) use gives_vectors;

/// What a method that returns up to four vectors answers; the unused ones hold nothing of use.
///
/// `time` is for the methods that take one, the others do not look at it.
///
/// # Safety
/// `method` has to be the address of a method of `object` with the name `selector`, that takes at most a `double`.
pub(crate) unsafe fn ask_vectors(method: usize, object: Id, selector: Sel, time: f64) -> [float32x4_t; 4] {
    let (first, second, third, fourth);
    std::arch::asm!(
        "blr {method}",
        method = in(reg) method,
        in("x0") object,
        in("x1") selector,
        inlateout("v0") vreinterpretq_f32_f64(vdupq_n_f64(time)) => first,
        lateout("v1") second,
        lateout("v2") third,
        lateout("v3") fourth,
        clobber_abi("C"),
    );
    [first, second, third, fourth]
}
