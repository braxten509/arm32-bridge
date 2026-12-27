//! Dragging things from one view and dropping them on another: interactions, sessions, and lists that take part.
//!
//! Used by `super::register`, `super::collections` and `screens::tables`. Uses `super::{helpers, menus}`,
//! `screens::{touch, views}`, `shared` and `apple_objects::runtime`.
//!
//! `items` are what is dragged and how it should land, `session` is one drag, `interactions` are the objects views
//! have, `carrying` moves the picture with the finger and tells the views below it, `lists` and `landing` do this
//! for tables and collection views.
//!
//! `extra_rows` keeps the rows lists show for this that their data source does not know.
//!
//! Main parts, in order: `register`, calling a block, and `Operation`.

mod carrying;
pub(in crate::apple::screens) mod extra_rows;
mod interactions;
mod items;
mod landing;
mod lists;
mod session;
mod spring_loading;
mod url_preview;

pub(in crate::apple::screens) use lists::extra_cell;

use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::BlockHeader;

pub(super) fn register() {
    items::register();
    session::register();
    interactions::register();
    landing::register();
    lists::register();
    spring_loading::register();
    url_preview::register();
}

/// Calls a block with one object, right now.
fn call_with(block: usize, object: Id) {
    let header = block as *const BlockHeader;
    let call: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
    call(block, object);
}

/// `UIDropOperation`
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Operation {
    Cancel,
    Forbidden,
    Copy,
    Move,
}

impl Operation {
    fn of(number: usize) -> Self {
        match number {
            1 => Operation::Forbidden,
            2 => Operation::Copy,
            3 => Operation::Move,
            _ => Operation::Cancel,
        }
    }

    fn is_done(self) -> bool {
        matches!(self, Operation::Copy | Operation::Move)
    }
}
