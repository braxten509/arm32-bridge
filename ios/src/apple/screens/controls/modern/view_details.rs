//! What later systems let a `UIView`, a responder, a window and a screen do: masks, anchors, menus.
//!
//! Used by `super::register`. Uses `super::list`, `shared::{object, counted, properties}`,
//! `graphics::geometry`, `screens::views` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `UIView`'s own methods, the responder chain's actions,
//! `UIApplication`'s events, and `UIScreen`'s methods.

use super::list;
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect, Transform3D, IDENTITY};
use crate::apple::graphics::layers::{affine_to_3d, send_struct};
use crate::apple::screens::controls::Insets;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach;

/// How far up a chain of responders a search goes.
const MAX_RESPONDERS: usize = 256;

pub(super) fn register() {
    methods(
        runtime::class_named("UITableViewCell"),
        &[("setEditing:animated:", cell_set_editing as usize)],
    );
    let view = runtime::class_named("UIView");
    class_methods(
        view,
        &[
            (
                "performSystemAnimation:onViews:options:animations:completion:",
                system_animation as usize,
            ),
            (
                "modifyAnimationsWithRepeatCount:autoreverses:animations:",
                repeated_animations as usize,
            ),
        ],
    );
    methods(
        view,
        &[
            ("maskView", mask_view as usize),
            ("setMaskView:", set_mask_view as usize),
            ("transform3D", transform_3d as usize),
            ("setTransform3D:", set_transform_3d as usize),
            ("anchorPoint", anchor_point as usize),
            ("setAnchorPoint:", set_anchor_point as usize),
            ("interactions", interactions as usize),
            ("addInteraction:", add_interaction as usize),
            ("removeInteraction:", remove_interaction as usize),
            ("keyboardLayoutGuide", keyboard_guide as usize),
            ("viewForFirstBaselineLayout", itself as usize),
            ("viewForLastBaselineLayout", itself as usize),
            (
                "resizableSnapshotViewFromRect:afterScreenUpdates:withCapInsets:",
                part_snapshot as usize,
            ),
        ],
    );
    let responder = runtime::class_named("UIResponder");
    methods(
        responder,
        &[
            ("canPerformAction:withSender:", can_perform as usize),
            ("targetForAction:withSender:", target_for as usize),
            ("undoManager", undo_manager as usize),
        ],
    );
    let application = runtime::class_named("UIApplication");
    methods(
        application,
        &[
            ("sendEvent:", send_event as usize),
            ("sendAction:to:from:forEvent:", send_action as usize),
        ],
    );
    let screen = runtime::class_named("UIScreen");
    methods(
        screen,
        &[
            ("displayLinkWithTarget:selector:", display_link as usize),
            ("coordinateSpace", itself as usize),
            ("fixedCoordinateSpace", itself as usize),
            ("snapshotViewAfterScreenUpdates:", screen_snapshot as usize),
        ],
    );
}

extern "C" fn itself(this: Id, _: Sel) -> Id {
    this
}

// ----- UIView -----

/// Apple's one system animation: the views shrink away, and leave when it is over.
extern "C" fn system_animation(
    class: Class,
    _: Sel,
    _animation: usize,
    views: Id,
    options: usize,
    animations: usize,
    completion: usize,
) {
    if views != 0 {
        for view in collections::array_items(views) {
            runtime::send(view, "removeFromSuperview", &[]);
        }
    }
    let name = "animateWithDuration:delay:options:animations:completion:";
    let selector = runtime::sel(name);
    if let Some(found) = runtime::imp_for(class, selector) {
        let animate: extern "C" fn(Class, Sel, f64, f64, usize, usize, usize) = unsafe { std::mem::transmute(found) };
        animate(class, selector, 0.2, 0.0, options, animations, completion);
    }
}

/// The animations run once: what is asked for here is only seen in the way they repeat.
extern "C" fn repeated_animations(_: Class, _: Sel, _count: f64, _autoreverses: u8, animations: usize) {
    if animations != 0 {
        unsafe { mach::call_block(animations) };
    }
}

fn layer_of(view: Id) -> Id {
    runtime::send(view, "layer", &[])
}

extern "C" fn mask_view(this: Id, _: Sel) -> Id {
    property_get(this, "maskView").unwrap_or(0) as Id
}

extern "C" fn set_mask_view(this: Id, _: Sel, mask: Id) {
    property_set_object(this, "maskView", mask);
    let shape = if mask == 0 { 0 } else { layer_of(mask) };
    runtime::send(layer_of(this), "setMask:", &[shape]);
}

extern "C" fn transform_3d(this: Id, _: Sel) -> Transform3D {
    let layer = layer_of(this);
    let selector = runtime::sel("transform");
    let Some(found) = runtime::imp_for(layer, selector) else {
        return affine_to_3d(IDENTITY);
    };
    let ask: extern "C" fn(Id, Sel) -> Transform3D = unsafe { std::mem::transmute(found) };
    ask(layer, selector)
}

extern "C" fn set_transform_3d(this: Id, _: Sel, transform: Transform3D) {
    send_struct(layer_of(this), "setTransform:", transform);
}

extern "C" fn anchor_point(this: Id, _: Sel) -> Point {
    let layer = layer_of(this);
    let selector = runtime::sel("anchorPoint");
    let Some(found) = runtime::imp_for(layer, selector) else {
        return Point { x: 0.5, y: 0.5 };
    };
    let ask: extern "C" fn(Id, Sel) -> Point = unsafe { std::mem::transmute(found) };
    ask(layer, selector)
}

extern "C" fn set_anchor_point(this: Id, _: Sel, point: Point) {
    send_struct(layer_of(this), "setAnchorPoint:", point);
}

fn kept_list(this: Id, key: &'static str) -> Vec<Id> {
    match property_get(this, key) {
        Some(list) if list != 0 => collections::array_items(list as Id),
        _ => Vec::new(),
    }
}

fn keep_list(this: Id, key: &'static str, items: &[Id]) {
    let list = collections::array_from(items);
    property_set_object(this, key, list);
    counted::release(list);
}

extern "C" fn interactions(this: Id, _: Sel) -> Id {
    list(&kept_list(this, "interactions"))
}

extern "C" fn add_interaction(this: Id, _: Sel, interaction: Id) {
    if interaction == 0 {
        return;
    }
    let mut kept = kept_list(this, "interactions");
    if kept.contains(&interaction) {
        return;
    }
    for message in ["willMoveToView:", "didMoveToView:"] {
        if message == "didMoveToView:" {
            kept.push(interaction);
            keep_list(this, "interactions", &kept);
        }
        if runtime::responds(interaction, message) {
            runtime::send(interaction, message, &[this]);
        }
    }
}

extern "C" fn remove_interaction(this: Id, _: Sel, interaction: Id) {
    let mut kept = kept_list(this, "interactions");
    let Some(place) = kept.iter().position(|&one| one == interaction) else {
        return;
    };
    if runtime::responds(interaction, "willMoveToView:") {
        runtime::send(interaction, "willMoveToView:", &[0]);
    }
    kept.remove(place);
    counted::retain(interaction);
    keep_list(this, "interactions", &kept);
    if runtime::responds(interaction, "didMoveToView:") {
        runtime::send(interaction, "didMoveToView:", &[0]);
    }
    counted::release(interaction);
}

/// While no keyboard covers the view, its guide is where the safe area ends.
extern "C" fn keyboard_guide(this: Id, _: Sel) -> Id {
    runtime::send(this, "safeAreaLayoutGuide", &[])
}

/// A window onto a snapshot of the whole view.
extern "C" fn part_snapshot(this: Id, _: Sel, part: Rect, after_updates: u8, _caps: Insets) -> Id {
    let whole = runtime::send(this, "snapshotViewAfterScreenUpdates:", &[usize::from(after_updates)]);
    let frame = Rect::new(0.0, 0.0, part.size.width, part.size.height);
    let window = runtime::send(runtime::class_named("UIView"), "alloc", &[]);
    let selector = runtime::sel("initWithFrame:");
    let Some(found) = runtime::imp_for(window, selector) else {
        return whole;
    };
    let make: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(found) };
    let window = make(window, selector, frame);
    runtime::send(window, "setClipsToBounds:", &[1]);
    if whole != 0 {
        let center = Point {
            x: bounds_of(this).size.width / 2.0 - part.origin.x,
            y: bounds_of(this).size.height / 2.0 - part.origin.y,
        };
        send_struct(whole, "setCenter:", center);
        runtime::send(window, "addSubview:", &[whole]);
    }
    counted::autorelease(window)
}

fn bounds_of(view: Id) -> Rect {
    let selector = runtime::sel("bounds");
    let Some(found) = runtime::imp_for(view, selector) else {
        return Rect::default();
    };
    let ask: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(found) };
    ask(view, selector)
}

// ----- UIResponder -----

extern "C" fn can_perform(this: Id, _: Sel, action: Sel, _sender: Id) -> bool {
    runtime::imp_for(this, action).is_some()
}

/// The first of the chain from `this` on that says it can do `action`.
extern "C" fn target_for(this: Id, _: Sel, action: Sel, sender: Id) -> Id {
    let mut current = this;
    for _ in 0..MAX_RESPONDERS {
        if current == 0 {
            break;
        }
        if runtime::send(current, "canPerformAction:withSender:", &[action, sender]) & 0xFF != 0 {
            return current;
        }
        current = runtime::send(current, "nextResponder", &[]);
    }
    0
}

/// A window has one of its own, which the views and controllers in it share.
extern "C" fn undo_manager(this: Id, _: Sel) -> Id {
    let next = runtime::send(this, "nextResponder", &[]);
    let application = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    if next != 0 && next != application && next != this {
        return runtime::send(next, "undoManager", &[]);
    }
    if let Some(known) = property_get(this, "undoManager") {
        return known as Id;
    }
    let made = runtime::send(runtime::class_named("NSUndoManager"), "alloc", &[]);
    let made = runtime::send(made, "init", &[]);
    property_set_object(this, "undoManager", made);
    counted::release(made);
    made
}

// ----- UIApplication -----

/// A touch goes to its window, as it does when it comes from the screen.
extern "C" fn send_event(this: Id, _: Sel, event: Id) {
    let window = runtime::send(this, "keyWindow", &[]);
    if window != 0 && event != 0 {
        runtime::send(window, "sendEvent:", &[event]);
    }
}

extern "C" fn send_action(this: Id, _: Sel, action: Sel, target: Id, sender: Id, event: Id) -> bool {
    let target = if target != 0 {
        target
    } else {
        let start = match sender {
            0 => runtime::send(this, "keyWindow", &[]),
            sender if runtime::responds(sender, "nextResponder") => sender,
            _ => 0,
        };
        target_for(start, 0, action, sender)
    };
    let Some(found) = (target != 0).then(|| runtime::imp_for(target, action)).flatten() else {
        return false;
    };
    let act: extern "C" fn(Id, Sel, Id, Id) = unsafe { std::mem::transmute(found) };
    act(target, action, sender, event);
    true
}

// ----- UIScreen -----

extern "C" fn display_link(_: Id, _: Sel, target: Id, action: Sel) -> Id {
    let class = runtime::class_named("CADisplayLink");
    runtime::send(class, "displayLinkWithTarget:selector:", &[target, action])
}

extern "C" fn screen_snapshot(_: Id, _: Sel, after_updates: u8) -> Id {
    let application = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    match runtime::send(application, "keyWindow", &[]) {
        0 => 0,
        window => runtime::send(window, "snapshotViewAfterScreenUpdates:", &[usize::from(after_updates)]),
    }
}

extern "C" fn cell_set_editing(this: Id, _: Sel, editing: u8, _animated: u8) {
    runtime::send(this, "setEditing:", &[usize::from(editing != 0)]);
}
