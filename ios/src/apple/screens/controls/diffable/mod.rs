//! Data sources of collection views and tables that work out by themselves what changed.
//!
//! Used by `super::register` and `super::collections`. Uses `core_data`, `shared::described` and
//! `apple_objects::runtime`.
//!
//! A program describes each state as a snapshot, a list of sections and items named by identifiers. `changing`
//! compares the new one with the one on screen, and `sources` has the view insert, remove and move accordingly.
//!
//! Main parts, in order: `register`, calling a program's blocks, and wrong use.

mod changing;
mod identified;
mod outlines;
mod reordering;
mod section_snapshot;
mod snapshot;
mod sources;
mod transactions;

pub(super) use outlines::{level_at, toggle};

use crate::apple::core_data::{collections, string};
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::BlockHeader;

/// `NSNotFound`
const NOT_FOUND: usize = isize::MAX as usize;

pub(super) fn register() {
    snapshot::register();
    section_snapshot::register();
    transactions::register();
    sources::register();
    outlines::register();
    reordering::register();
}

/// Calls a block and gives back its answer. A block that takes fewer arguments ignores the others.
fn answer_of(block: usize, arguments: [usize; 3]) -> usize {
    let header = block as *const BlockHeader;
    let invoke: extern "C-unwind" fn(usize, usize, usize, usize) -> usize =
        unsafe { std::mem::transmute((*header).invoke) };
    invoke(block, arguments[0], arguments[1], arguments[2])
}

/// What a yes-or-no block answers, or `usual` without one.
fn agrees(block: usize, arguments: [usize; 3], usual: bool) -> bool {
    match block {
        0 => usual,
        block => answer_of(block, arguments) as u8 != 0,
    }
}

/// Ends the program with the reason, like on an iPhone.
fn refuse(reason: &str) -> ! {
    collections::raise_named("NSInternalInconsistencyException", reason.to_string());
    unreachable!("an exception does not come back")
}

/// Identifiers as text for a person.
fn list_text(list: &[Id]) -> String {
    let names: Vec<String> = list.iter().map(|&identifier| string::describe(identifier)).collect();
    format!("(\n    {}\n)", names.join(",\n    "))
}

/// Identifiers formatted as an `NSSet` description for exception messages.
fn set_text(list: &[Id]) -> String {
    format!("{{{}}}", list_text(list))
}
