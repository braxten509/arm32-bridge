//! `UIPointerInteraction` and `UIButton`'s pointer: which region the pointer is in, and the style shown there.
//!
//! Used by `super`. Uses `super::{appearance, cursor, styles}`, `screens::{controls, views}`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the interaction, the buttons, following the pointer, asking the delegate,
//! showing a style, and the animator.

use std::sync::{Mutex, MutexGuard};

use super::appearance::{self, Look};
use super::{cursor, styles};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::controls::call_block_later;
use crate::apple::screens::touch::point_in_view;
use crate::apple::screens::views::view_state;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const OBJECT_SIZE: usize = 8;
const DEEPEST: usize = 64;
/// How long a region's animations run.
const SECONDS: f64 = 0.25;

/// The interaction or button the pointer is in, its region and the view its style is on.
#[derive(Default)]
struct Current {
    owner: Id,
    region: Id,
    view: Id,
    invalidated: bool,
}

static CURRENT: Mutex<Current> = Mutex::new(Current {
    owner: 0,
    region: 0,
    view: 0,
    invalidated: false,
});

fn current() -> MutexGuard<'static, Current> {
    CURRENT.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    let interaction = define_class("UIPointerInteraction", "NSObject", OBJECT_SIZE);
    methods(
        interaction,
        &[
            ("init", init as usize),
            ("initWithDelegate:", init_with_delegate as usize),
            ("delegate", delegate as usize),
            ("view", view_of as usize),
            ("isEnabled", enabled as usize),
            ("enabled", enabled as usize),
            ("setEnabled:", set_enabled as usize),
            ("invalidate", invalidate as usize),
            ("willMoveToView:", will_move as usize),
            ("didMoveToView:", did_move as usize),
        ],
    );
    let animator = define_class("_UIPointerAnimator", "NSObject", OBJECT_SIZE);
    methods(
        animator,
        &[
            ("addAnimations:", add_animations as usize),
            ("addCompletion:", add_completion as usize),
        ],
    );
    methods(
        runtime::class_named("UIButton"),
        &[
            ("isPointerInteractionEnabled", button_enabled as usize),
            ("pointerInteractionEnabled", button_enabled as usize),
            ("setPointerInteractionEnabled:", set_button_enabled as usize),
            ("pointerStyleProvider", button_provider as usize),
            ("setPointerStyleProvider:", set_button_provider as usize),
        ],
    );
}

// ----- The interaction -----

extern "C" fn init(this: Id, _: Sel) -> Id {
    this
}

extern "C" fn init_with_delegate(this: Id, _: Sel, delegate: Id) -> Id {
    if this != 0 {
        property_set(this, "delegate", delegate as u64);
    }
    this
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    property_get(this, "delegate").unwrap_or(0) as Id
}

extern "C" fn view_of(this: Id, _: Sel) -> Id {
    property_get(this, "view").unwrap_or(0) as Id
}

extern "C" fn enabled(this: Id, _: Sel) -> bool {
    property_get(this, "disabled").unwrap_or(0) == 0
}

extern "C" fn set_enabled(this: Id, _: Sel, value: u8) {
    property_set(this, "disabled", u64::from(value & 1 == 0));
    if value & 1 == 0 && current().owner == this {
        leave();
    }
}

/// Marks the active region stale so the next move asks for it again while keeping cleanup state.
extern "C" fn invalidate(this: Id, _: Sel) {
    let mut current = current();
    if current.owner == this {
        current.invalidated = true;
    }
}

extern "C" fn will_move(this: Id, _: Sel, view: Id) {
    if view == 0 && current().owner == this {
        leave();
    }
}

extern "C" fn did_move(this: Id, _: Sel, view: Id) {
    property_set(this, "view", view as u64);
}

// ----- Buttons -----

extern "C" fn button_enabled(this: Id, _: Sel) -> bool {
    property_get(this, "pointerEnabled").unwrap_or(0) != 0
}

extern "C" fn set_button_enabled(this: Id, _: Sel, value: u8) {
    property_set(this, "pointerEnabled", u64::from(value & 1));
}

extern "C" fn button_provider(this: Id, _: Sel) -> Id {
    property_get(this, "pointerProvider").unwrap_or(0) as Id
}

extern "C" fn set_button_provider(this: Id, _: Sel, block: Id) {
    let copy = match block {
        0 => 0,
        block => runtime::send(block, "copy", &[]),
    };
    property_set_object(this, "pointerProvider", copy);
    counted::release(copy);
}

// ----- Following the pointer -----

fn owner_at(view: Id) -> Option<Id> {
    let interaction_class = runtime::class_named("UIPointerInteraction");
    let button_class = runtime::class_named("UIButton");
    let mut current = view;
    for _ in 0..DEEPEST {
        if current == 0 {
            break;
        }
        let list = runtime::send(current, "interactions", &[]);
        let found = crate::apple::core_data::collections::array_items(list)
            .into_iter()
            .find(|&one| runtime::is_kind_of(one, interaction_class) && enabled(one, 0));
        if found.is_some() {
            return found;
        }
        if runtime::is_kind_of(current, button_class) && button_enabled(current, 0) {
            return Some(current);
        }
        current = view_state(current).superview;
    }
    None
}

/// The pointer is over `view` at `point` of its window.
pub(super) fn moved(view: Id, point: Point, modifiers: usize) {
    let Some(owner) = owner_at(view) else {
        return leave();
    };
    let is_button = runtime::is_kind_of(owner, runtime::class_named("UIButton"));
    let target = if is_button { owner } else { view_of(owner, 0) };
    if target == 0 {
        return leave();
    }
    let location = point_in_view(target, point);
    let bounds = ask::<Rect>(target, "bounds");
    let region = region_for(owner, is_button, location, bounds, modifiers);
    if region == 0 {
        return leave();
    }
    let previous = {
        let current = current();
        if current.owner == owner && !current.invalidated && current.region != 0 {
            Some(counted::retain(current.region))
        } else {
            None
        }
    };
    let same = if let Some(previous_region) = previous {
        let equal = same_region(previous_region, region);
        counted::release(previous_region);
        if equal {
            let current = current();
            current.owner == owner && !current.invalidated && current.region == previous_region
        } else {
            false
        }
    } else {
        false
    };
    if same {
        cursor::moved(point);
        return;
    }
    leave();
    counted::retain(region);
    {
        let mut current = current();
        current.owner = owner;
        current.region = region;
        current.invalidated = false;
    }
    if !is_button {
        tell_region(owner, "pointerInteraction:willEnterRegion:animator:", region);
    }
    let style = style_for(owner, is_button, region);
    apply(style, target, styles::region_rect(region, 0), point);
}

fn region_for(owner: Id, is_button: bool, location: Point, bounds: Rect, modifiers: usize) -> Id {
    let usual = styles::new_region(bounds, 0);
    if is_button {
        return usual;
    }
    let delegate = delegate(owner, 0);
    let name = "pointerInteraction:regionForRequest:defaultRegion:";
    if delegate == 0 || !runtime::responds(delegate, name) {
        return usual;
    }
    let request = styles::new_request(location, modifiers);
    runtime::send(delegate, name, &[owner, request, usual])
}

fn same_region(one: Id, other: Id) -> bool {
    let identifier = |region| property_get(region, "identifier").unwrap_or(0) as Id;
    let (first, second) = (identifier(one), identifier(other));
    let names = first == second || (first != 0 && runtime::send(first, "isEqual:", &[second]) & 0xFF != 0);
    names && styles::region_rect(one, 0) == styles::region_rect(other, 0)
}

fn style_for(owner: Id, is_button: bool, region: Id) -> Id {
    if is_button {
        return button_style(owner);
    }
    let delegate = delegate(owner, 0);
    let name = "pointerInteraction:styleForRegion:";
    if delegate != 0 && runtime::responds(delegate, name) {
        return runtime::send(delegate, name, &[owner, region]);
    }
    let effect = runtime::alloc_instance(runtime::class_named("UIPointerEffect"));
    counted::autorelease(effect);
    styles::new_style(effect, 0)
}

/// A button's style: what its provider makes of the usual highlight, or the highlight.
fn button_style(button: Id) -> Id {
    let effect = counted::autorelease(runtime::alloc_instance(runtime::class_named(
        "UIPointerHighlightEffect",
    )));
    let preview = runtime::send(runtime::class_named("UITargetedPreview"), "alloc", &[]);
    if preview != 0 {
        let preview = runtime::send(preview, "initWithView:", &[button]);
        property_set_object(effect, "preview", preview);
        counted::release(preview);
    }
    let provider = button_provider(button, 0);
    if provider == 0 {
        return styles::new_style(effect, 0);
    }
    // SAFETY: the provider takes the button, the usual effect and shape, and answers a style.
    let call: extern "C" fn(Id, Id, Id, Id) -> Id =
        unsafe { std::mem::transmute((*(provider as *const BlockHeader)).invoke) };
    call(provider, button, effect, 0)
}

/// Shows a style on the region: an effect on its view, a shape or nothing for the pointer itself.
fn apply(style: Id, target: Id, region: Rect, point: Point) {
    if style == 0 {
        return cursor::system(point);
    }
    let effect = property_get(style, "effect").unwrap_or(0) as Id;
    let shape = property_get(style, "shape").unwrap_or(0) as Id;
    let mut hides = false;
    if effect != 0 {
        let preview = property_get(effect, "preview").unwrap_or(0) as Id;
        let shown = match preview {
            0 => target,
            preview => match runtime::send(preview, "view", &[]) {
                0 => target,
                view => view,
            },
        };
        let look = look_of(effect, shown);
        // Highlight and lift take the pointer in; hovering keeps it over the view.
        hides = !matches!(look, Look::Hover { .. });
        appearance::show(shown, look, appearance::path_of(shape, shown));
        current().view = shown;
    }
    if property_get(style, "hidden").unwrap_or(0) != 0 || hides {
        return cursor::hidden(point);
    }
    let axes = property_get(style, "constrainedAxes").unwrap_or(0) as usize;
    let accessories = property_get(style, "accessories").unwrap_or(0) as Id;
    if shape == 0 && accessories == 0 {
        return cursor::system(point);
    }
    cursor::shaped(shape, accessories, axes, target, region, point);
}

fn look_of(effect: Id, view: Id) -> Look {
    let is = |name: &str| runtime::is_kind_of(effect, runtime::class_named(name));
    if is("UIPointerHighlightEffect") {
        Look::Highlight
    } else if is("UIPointerLiftEffect") && !appearance::is_glass_view(view) {
        Look::Lift
    } else if is("UIPointerHoverEffect") || is("UIPointerLiftEffect") {
        let number = |key, usual| property_get(effect, key).unwrap_or(usual);
        Look::Hover {
            tint: number("preferredTintMode", 0) as usize,
            shadow: number("prefersShadow", 0) != 0,
            scaled: number("prefersScaledContent", 1) != 0,
        }
    } else {
        let size = view_state(view).frame.size;
        // The system's own effect highlights small things and tints large ones.
        if size.width <= 120.0 && size.height <= 120.0 {
            Look::Highlight
        } else {
            Look::Hover {
                tint: 1,
                shadow: false,
                scaled: false,
            }
        }
    }
}

/// The pointer is in no region any more.
pub(super) fn leave() {
    let (owner, region, view) = {
        let mut current = current();
        current.invalidated = false;
        (
            std::mem::take(&mut current.owner),
            std::mem::take(&mut current.region),
            std::mem::take(&mut current.view),
        )
    };
    if view != 0 {
        appearance::clear(view);
    }
    if owner != 0 {
        if runtime::is_kind_of(owner, runtime::class_named("UIPointerInteraction")) && region != 0 {
            tell_region(owner, "pointerInteraction:willExitRegion:animator:", region);
        }
        cursor::system(Point::default());
    }
    counted::release(region);
}

fn tell_region(owner: Id, name: &str, region: Id) {
    let delegate = delegate(owner, 0);
    if delegate == 0 || !runtime::responds(delegate, name) {
        return;
    }
    let animator = runtime::alloc_instance(runtime::class_named("_UIPointerAnimator"));
    runtime::send(delegate, name, &[owner, region, animator]);
    counted::release(animator);
}

// ----- The animator -----

extern "C" fn add_animations(_: Id, _: Sel, animations: usize) {
    let class = runtime::class_named("UIView");
    let selector = runtime::sel("animateWithDuration:animations:");
    if let Some(found) = runtime::imp_for(class, selector) {
        // SAFETY: the class method takes a duration and a block.
        let animate: extern "C" fn(runtime::Class, Sel, f64, usize) = unsafe { std::mem::transmute(found) };
        animate(class, selector, SECONDS, animations);
    }
}

extern "C" fn add_completion(_: Id, _: Sel, completion: usize) {
    call_block_later(completion, [1, 0, 0]);
}

pub(super) fn forget(object: Id) {
    let mut current = current();
    if current.owner == object {
        current.owner = 0;
        counted::release(std::mem::take(&mut current.region));
    }
    if current.view == object {
        current.view = 0;
    }
}
