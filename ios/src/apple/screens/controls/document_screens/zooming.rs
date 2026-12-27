//! `UIDocumentBrowserTransitionController`: the document's screen grows out of its cell, and back into it.
//!
//! Used by `super`. Uses `super::path_of`, `controls::helpers`, `core_data`, `apple_system::mach`,
//! `graphics`, `shared` and `apple_objects::runtime`.
//!
//! A document that is not in the grid fades in and out instead.
//!
//! Main parts, in order: `register`, the controller, where the cell is, and the animation.

use super::path_of;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{frame_of, get_id, set_frame, tell, OBJECT_INSTANCE_SIZE};
use crate::apple::shared::answer_blocks::answer_block;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach;

const TRANSITION: &str = "UIDocumentBrowserTransitionController";
const SECONDS: f64 = 0.35;
/// Where the cell is kept, as four numbers.
const FROM: [&str; 4] = ["cellLeft", "cellTop", "cellWidth", "cellHeight"];

pub(super) fn register() {
    let transition = define_class(TRANSITION, "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        transition,
        &[
            ("loadingProgress", loading_progress as usize),
            ("setLoadingProgress:", set_loading_progress as usize),
            ("targetView", target_view as usize),
            ("setTargetView:", set_target_view as usize),
            ("transitionDuration:", duration as usize),
            ("animateTransition:", animate as usize),
        ],
    );
    methods(
        runtime::class_named("UIDocumentBrowserViewController"),
        &[
            ("transitionControllerForDocumentURL:", transition_for as usize),
            ("transitionControllerForDocumentAtURL:", transition_for as usize),
        ],
    );
}

// ----- The controller -----

/// The controller that brings in the screen of the document at `url`.
extern "C" fn transition_for(this: Id, _: Sel, url: Id) -> Id {
    let made = runtime::send(runtime::class_named(TRANSITION), "alloc", &[]);
    let made = runtime::send(made, "init", &[]);
    if let Some(cell) = cell_frame(this, &path_of(url)) {
        let numbers = [cell.origin.x, cell.origin.y, cell.size.width, cell.size.height];
        for (key, number) in FROM.into_iter().zip(numbers) {
            property_set(made, key, number.to_bits());
        }
    }
    counted::autorelease(made)
}

extern "C" fn loading_progress(this: Id, _: Sel) -> Id {
    get_id(this, "loadingProgress")
}

extern "C" fn set_loading_progress(this: Id, _: Sel, value: Id) {
    property_set_object(this, "loadingProgress", value);
}

extern "C" fn target_view(this: Id, _: Sel) -> Id {
    get_id(this, "targetView")
}

extern "C" fn set_target_view(this: Id, _: Sel, value: Id) {
    property_set(this, "targetView", value as u64);
}

extern "C" fn duration(_this: Id, _: Sel, _context: Id) -> f64 {
    SECONDS
}

// ----- Where the cell is -----

/// `convertRect:toView:` or `convertRect:fromView:` with the window as the other side.
fn convert(view: Id, message: &str, rect: Rect) -> Rect {
    let selector = runtime::sel(message);
    match runtime::imp_for(view, selector) {
        Some(imp) => {
            // SAFETY: both methods of `UIView` take a rectangle and a view and answer a rectangle.
            let ask: extern "C" fn(Id, Sel, Rect, Id) -> Rect = unsafe { std::mem::transmute(imp) };
            ask(view, selector, rect, 0)
        }
        None => rect,
    }
}

/// The cell of the document at `path`, in the window.
fn cell_frame(browser: Id, path: &str) -> Option<Rect> {
    let shown = get_id(browser, "grid");
    let index = collections::array_items(get_id(browser, "paths"))
        .into_iter()
        .position(|found| string::get(found) == path)?;
    let class = runtime::class_named("NSIndexPath");
    let at = runtime::send(class, "indexPathForItem:inSection:", &[index, 0]);
    let cell = runtime::send(shown, "cellForItemAtIndexPath:", &[at]);
    if cell == 0 {
        return None;
    }
    let bounds = Rect::new(0.0, 0.0, frame_of(cell).size.width, frame_of(cell).size.height);
    Some(convert(cell, "convertRect:toView:", bounds))
}

// ----- The animation -----

fn view_for(context: Id, key: &str) -> Id {
    tell(context, "viewForKey:", &[string::hand_out(key)]).unwrap_or(0)
}

/// Whether the transition takes the document's screen away.
fn is_leaving(context: Id) -> bool {
    let key = string::hand_out("UITransitionContextFromViewControllerKey");
    let leaving = tell(context, "viewControllerForKey:", &[key]).unwrap_or(0);
    leaving != 0 && runtime::send(leaving, "isBeingDismissed", &[]) & 0xFF != 0
}

/// Grows the coming screen out of the cell, or shrinks the leaving one into it.
extern "C" fn animate(this: Id, _: Sel, context: Id) {
    let container = runtime::send(context, "containerView", &[]);
    let coming = view_for(context, "UITransitionContextToViewKey");
    let leaving = is_leaving(context);
    let moving = if leaving {
        view_for(context, "UITransitionContextFromViewKey")
    } else {
        coming
    };
    if moving == 0 || container == 0 {
        runtime::send(context, "completeTransition:", &[1]);
        return;
    }
    let size = frame_of(container).size;
    let whole = Rect::new(0.0, 0.0, size.width, size.height);
    let cell = property_get(this, FROM[0]).map(|_| {
        let [left, top, width, height] = FROM.map(|key| property_get(this, key).map_or(0.0, f64::from_bits));
        convert(container, "convertRect:fromView:", Rect::new(left, top, width, height))
    });
    if leaving && coming != 0 {
        set_frame(coming, whole);
        runtime::send(container, "addSubview:", &[coming]);
    }
    runtime::send(container, "addSubview:", &[moving]);
    let (start, end, from_alpha, to_alpha) = if leaving {
        (whole, cell.unwrap_or(whole), 1.0f64, 0.0f64)
    } else {
        (cell.unwrap_or(whole), whole, 0.0f64, 1.0f64)
    };
    set_frame(moving, start);
    send_struct(moving, "setAlpha:", from_alpha);
    let change = answer_block(Box::new(move |_| {
        set_frame(moving, end);
        send_struct(moving, "setAlpha:", to_alpha);
    }));
    let done = answer_block(Box::new(move |_| {
        runtime::send(context, "completeTransition:", &[1]);
    }));
    let views = runtime::class_named("UIView");
    let selector = runtime::sel("animateWithDuration:animations:completion:");
    if let Some(imp) = runtime::imp_for(views, selector) {
        // SAFETY: `+[UIView animateWithDuration:animations:completion:]`.
        let animate: extern "C" fn(Id, Sel, f64, usize, usize) = unsafe { std::mem::transmute(imp) };
        animate(views, selector, SECONDS, change, done);
    }
    mach::block_release(change as *mut _);
    mach::block_release(done as *mut _);
}
