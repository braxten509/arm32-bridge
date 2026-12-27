//! The animators programs get with a menu that comes or goes: they add their own changes and what to do afterwards.
//!
//! Used by `super::{context, edit_menu}`. Uses `apple_system::mach` for blocks, `screens::views::animate_here`,
//! `shared::properties` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `Animator`, its methods, and running it.

use crate::apple::core_data::collections;
use crate::apple::screens::controls::helpers::{get_id, new_object};
use crate::apple::screens::views::animate_here;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach;

/// The class of the animators.
pub(in crate::apple::screens::controls) const CLASS: &str = "_UIMenuAnimator";
const CHANGES: &str = "menuChanges";
const AFTERWARDS: &str = "menuAfterwards";
const PREVIEW: &str = "previewViewController";
const COMMIT_STYLE: &str = "preferredCommitStyle";

pub(super) fn register() {
    let class = define_class(CLASS, "NSObject", 8);
    methods(
        class,
        &[
            ("addAnimations:", add_changes as usize),
            ("addCompletion:", add_afterwards as usize),
            (PREVIEW, preview as usize),
            (COMMIT_STYLE, commit_style as usize),
            ("setPreferredCommitStyle:", set_commit_style as usize),
        ],
    );
}

/// An animator while its menu comes or goes.
pub(in crate::apple::screens::controls) struct Animator(pub(in crate::apple::screens::controls) Id);

impl Animator {
    pub(in crate::apple::screens::controls) fn new(preview: Id) -> Animator {
        let object = new_object(CLASS);
        property_set_object(object, PREVIEW, preview);
        Animator(object)
    }

    /// Whether the program wants its preview to grow into the next screen (`…CommitStylePop`).
    pub(super) fn grows(&self) -> bool {
        property_get(self.0, COMMIT_STYLE) == Some(1)
    }

    /// Runs the program's changes in `seconds`, then what it wants done afterwards.
    pub(in crate::apple::screens::controls) fn run(self, seconds: f64) {
        let object = self.0;
        let call = |key: &'static str| {
            for block in collections::array_items(get_id(object, key)) {
                unsafe { mach::call_block(block) };
            }
        };
        let done = move |_| {
            for block in collections::array_items(get_id(object, AFTERWARDS)) {
                unsafe { mach::call_block(block) };
            }
            counted::release(object);
        };
        animate_here(seconds, None, || call(CHANGES), Some(Box::new(done)));
    }
}

fn add(this: Id, key: &'static str, block: usize) {
    if block == 0 {
        return;
    }
    let copy = mach::block_copy(block as *mut _) as Id;
    let mut blocks = collections::array_items(get_id(this, key));
    blocks.push(copy);
    let list = collections::array_from(&blocks);
    property_set_object(this, key, list);
    counted::release(list);
    mach::block_release(copy as *mut _);
}

extern "C" fn add_changes(this: Id, _: Sel, block: usize) {
    add(this, CHANGES, block);
}

extern "C" fn add_afterwards(this: Id, _: Sel, block: usize) {
    add(this, AFTERWARDS, block);
}

extern "C" fn preview(this: Id, _: Sel) -> Id {
    get_id(this, PREVIEW)
}

extern "C" fn commit_style(this: Id, _: Sel) -> usize {
    property_get(this, COMMIT_STYLE).unwrap_or(0) as usize
}

extern "C" fn set_commit_style(this: Id, _: Sel, style: usize) {
    property_set(this, COMMIT_STYLE, style as u64);
}

/// Tells a delegate that a menu comes or goes, with an animator that then runs.
pub(in crate::apple::screens::controls) fn tell_with_animator(
    delegate: Id,
    message: &str,
    first: Id,
    second: Id,
    seconds: f64,
) {
    if delegate != 0 && runtime::responds(delegate, message) {
        let animator = Animator::new(0);
        runtime::send(delegate, message, &[first, second, animator.0]);
        animator.run(seconds);
    }
}
