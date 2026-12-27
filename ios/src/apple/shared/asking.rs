//! Asks an object for something its methods answer by value: a number, a size, a rectangle.
//!
//! Used wherever a program's own class may answer in place of ours. Uses `apple_objects::runtime`.
//!
//! Main parts, in order: `ask`.

use crate::apple_objects::runtime::{self, Id, Sel};

/// What the method `name`, which takes nothing, answers; the zero value if there is no such method or object.
pub(crate) fn ask<Answer: Copy + Default>(object: Id, name: &str) -> Answer {
    let selector = runtime::sel(name);
    match runtime::imp_to_tell(object, selector) {
        Some(imp) if object != 0 => {
            let method: extern "C" fn(Id, Sel) -> Answer = unsafe { std::mem::transmute(imp) };
            method(object, selector)
        }
        _ => Answer::default(),
    }
}
