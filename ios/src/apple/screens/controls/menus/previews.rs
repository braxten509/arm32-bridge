//! `UITargetedPreview` with its parameters and target, and lifting a view or a preview off the screen for a menu.
//!
//! Used by `super::{register, context}`. Uses `super::showing` for sizes, `screens::views`, `controls::helpers`,
//! `shared::{described, properties}` and `apple_objects::runtime`.
//!
//! Main parts, in order: the classes, `register`, their methods, `Lifted`, `lift`, and `put_back`.

use super::context::{identifiers, CLOSE_SECONDS, OPEN_SECONDS};
use super::showing::{self, place_in_window};
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform, IDENTITY};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{
    colored, frame_of, get_float, get_id, new_view_named, set_float, set_float_of, set_frame, tell,
};
use crate::apple::screens::views::animate_here;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Where a configuration keeps the view controller its preview shows.
pub(super) const CONTROLLER: &str = "shownPreview";
const MARGIN: f64 = 16.0;
const CORNER: f64 = 13.0;
/// How much of the window's height a preview takes when its controller names no size.
const USUAL_PART: f64 = 0.45;
const SHADOW: [f64; 4] = [0.0, 0.0, 0.0, 1.0];
/// `UIBlurEffectStyleSystemThinMaterial`
const THIN_MATERIAL: usize = 7;

const CLASSES: &[Described] = &[
    Described {
        name: "UIPreviewParameters",
        properties: &[
            ("visiblePath", Copied),
            ("shadowPath", Copied),
            ("backgroundColor", Strong),
        ],
        ..BARE
    },
    Described {
        name: "UIDragPreviewParameters",
        parent: "UIPreviewParameters",
        ..BARE
    },
    Described {
        name: "UIPreviewTarget",
        properties: &[("container", Strong)],
        ..BARE
    },
    Described {
        name: "UIDragPreviewTarget",
        parent: "UIPreviewTarget",
        ..BARE
    },
    Described {
        name: "UITargetedPreview",
        properties: &[("view", Strong), ("parameters", Copied), ("target", Strong)],
        ..BARE
    },
    Described {
        name: "UITargetedDragPreview",
        parent: "UITargetedPreview",
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    methods(
        runtime::class_named("UIPreviewParameters"),
        &[
            ("initWithTextLineRects:", with_line_rects as usize),
            ("backgroundColor", background_color as usize),
        ],
    );
    methods(
        runtime::class_named("UIPreviewTarget"),
        &[
            ("initWithContainer:center:", target_with as usize),
            ("initWithContainer:center:transform:", target_with_transform as usize),
            ("center", target_center as usize),
            ("transform", target_transform as usize),
        ],
    );
    methods(
        runtime::class_named("UITargetedPreview"),
        &[
            ("initWithView:", preview_of as usize),
            ("initWithView:parameters:", preview_with as usize),
            ("initWithView:parameters:target:", preview_to as usize),
            ("retargetedPreviewWithTarget:", retargeted as usize),
            ("size", preview_size as usize),
        ],
    );
}

// ----- The classes' methods -----

/// The shape of a text's lines, a little rounder and larger than they are.
extern "C" fn with_line_rects(this: Id, _: Sel, rects: Id) -> Id {
    let class = runtime::class_named("UIBezierPath");
    let path = runtime::send(class, "bezierPath", &[]);
    for value in crate::apple::core_data::collections::array_items(rects) {
        let rect: Rect = ask(value, "CGRectValue");
        let around = Rect::new(
            rect.origin.x - 14.0,
            rect.origin.y - 10.0,
            rect.size.width + 28.0,
            rect.size.height + 20.0,
        );
        let selector = runtime::sel("bezierPathWithRoundedRect:cornerRadius:");
        if let Some(imp) = runtime::imp_for(class, selector) {
            let make: extern "C" fn(Id, Sel, Rect, f64) -> Id = unsafe { std::mem::transmute(imp) };
            runtime::send(path, "appendPath:", &[make(class, selector, around, 6.0)]);
        }
    }
    property_set_object(this, "visiblePath", path);
    this
}

/// The window's own color unless the program sets another, even none.
extern "C" fn background_color(this: Id, _: Sel) -> Id {
    match property_get(this, "backgroundColor") {
        Some(color) => color as Id,
        None => runtime::send(runtime::class_named("UIColor"), "systemBackgroundColor", &[]),
    }
}

extern "C" fn target_with(this: Id, selector: Sel, container: Id, center: Point) -> Id {
    target_with_transform(this, selector, container, center, IDENTITY)
}

extern "C" fn target_with_transform(this: Id, _: Sel, container: Id, center: Point, transform: Transform) -> Id {
    property_set_object(this, "container", container);
    set_float(this, "center.x", center.x);
    set_float(this, "center.y", center.y);
    let parts = [
        transform.a,
        transform.b,
        transform.c,
        transform.d,
        transform.tx,
        transform.ty,
    ];
    for (name, part) in TRANSFORM_PARTS.into_iter().zip(parts) {
        set_float(this, name, part);
    }
    this
}

const TRANSFORM_PARTS: [&str; 6] = ["turn.a", "turn.b", "turn.c", "turn.d", "turn.x", "turn.y"];

extern "C" fn target_center(this: Id, _: Sel) -> Point {
    Point {
        x: get_float(this, "center.x", 0.0),
        y: get_float(this, "center.y", 0.0),
    }
}

extern "C" fn target_transform(this: Id, _: Sel) -> Transform {
    let [a, b, c, d, tx, ty] = TRANSFORM_PARTS.map(|name| get_float(this, name, 0.0));
    Transform { a, b, c, d, tx, ty }
}

fn new(class: &str) -> Id {
    runtime::send(runtime::class_named(class), "alloc", &[])
}

extern "C" fn preview_of(this: Id, selector: Sel, view: Id) -> Id {
    let parameters = runtime::send(new("UIPreviewParameters"), "init", &[]);
    let made = preview_with(this, selector, view, parameters);
    counted::release(parameters);
    made
}

/// The view stays where it is now.
extern "C" fn preview_with(this: Id, selector: Sel, view: Id, parameters: Id) -> Id {
    let center: Point = ask(view, "center");
    let superview = runtime::send(view, "superview", &[]);
    let target = target_with(new("UIPreviewTarget"), 0, superview, center);
    let made = preview_to(this, selector, view, parameters, target);
    counted::release(target);
    made
}

extern "C" fn preview_to(this: Id, _: Sel, view: Id, parameters: Id, target: Id) -> Id {
    property_set_object(this, "view", view);
    let copy = runtime::send(parameters, "copy", &[]);
    property_set_object(this, "parameters", copy);
    counted::release(copy);
    property_set_object(this, "target", target);
    this
}

extern "C" fn retargeted(this: Id, selector: Sel, target: Id) -> Id {
    let class = runtime::send(this, "class", &[]);
    let made = runtime::send(class, "alloc", &[]);
    let made = preview_to(made, selector, get_id(this, "view"), get_id(this, "parameters"), target);
    runtime::send(made, "autorelease", &[])
}

extern "C" fn preview_size(this: Id, _: Sel) -> Size {
    match runtime::send(get_id(this, "parameters"), "visiblePath", &[]) {
        0 => ask::<Rect>(get_id(this, "view"), "bounds").size,
        path => ask::<Rect>(path, "bounds").size,
    }
}

// ----- Lifting -----

/// What floats above the darkened screen while a menu is open.
pub(super) struct Lifted {
    pub(super) backdrop: Id,
    pub(super) view: Id,
    /// Where it comes to rest in the window, and where it came from.
    pub(super) frame: Rect,
    from: Rect,
    /// The view that seems to be gone from its place meanwhile, and how opaque it was.
    hidden: (Id, f64),
}

/// Asks the delegate for the preview of the menu's item, under the newer name of the question or the older one.
fn targeted(this: Id, configuration: Id, names: [&str; 2]) -> Id {
    let delegate = runtime::send(this, "delegate", &[]);
    let item = identifiers(configuration)[0];
    let newer = tell(delegate, names[0], &[this, configuration, item]);
    newer
        .or_else(|| tell(delegate, names[1], &[this, configuration]))
        .unwrap_or(0)
}

/// Where a preview's view lies in the window.
fn place_of(preview: Id, usual: Rect) -> Rect {
    let target = runtime::send(preview, "target", &[]);
    let container = runtime::send(target, "container", &[]);
    let own = ask::<Rect>(runtime::send(preview, "view", &[]), "bounds").size;
    let Some((_, container)) = place_in_window(container) else {
        return usual;
    };
    let center: Point = ask(target, "center");
    Rect::new(
        container.origin.x + center.x - own.width / 2.0,
        container.origin.y + center.y - own.height / 2.0,
        own.width,
        own.height,
    )
}

/// Lifts the preview off the screen, and darkens and blurs the rest.
pub(super) fn lift(this: Id, configuration: Id, menu: Id, window: Id, controller: Option<Id>, whole: Rect) -> Lifted {
    let names = [
        "contextMenuInteraction:configuration:highlightPreviewForItemWithIdentifier:",
        "contextMenuInteraction:previewForHighlightingMenuWithConfiguration:",
    ];
    let preview = targeted(this, configuration, names);
    let (source, from) = match preview {
        0 => (runtime::send(this, "view", &[]), whole),
        preview => (runtime::send(preview, "view", &[]), place_of(preview, whole)),
    };
    let size = frame_of(window).size;
    let backdrop = darkened(size);
    let (shown, wanted, hidden) = match controller {
        Some(controller) => (
            screen_of(configuration, controller, size),
            preferred(controller, size),
            (0, 0.0),
        ),
        None => (
            picture_of(source, preview, from.size),
            from.size,
            (source, ask::<f64>(source, "alpha")),
        ),
    };
    let frame = resting(wanted, from, menu, size);
    set_frame(shown, frame);
    if hidden.0 != 0 {
        counted::retain(hidden.0);
        set_float_of(hidden.0, "setAlpha:", 0.0);
    }
    let lifted = Lifted {
        backdrop,
        view: shown,
        frame,
        from,
        hidden,
    };
    send_struct(shown, "setTransform:", from_place(&lifted));
    set_float_of(backdrop, "setAlpha:", 0.0);
    if controller.is_some() {
        set_float_of(shown, "setAlpha:", 0.0);
    }
    animate_here(
        OPEN_SECONDS,
        Some(0.8),
        || {
            send_struct(shown, "setTransform:", IDENTITY);
            set_float_of(backdrop, "setAlpha:", 1.0);
            set_float_of(shown, "setAlpha:", 1.0);
        },
        None,
    );
    lifted
}

/// The change that puts a lifted view back over the place it came from.
fn from_place(lifted: &Lifted) -> Transform {
    let middle = |frame: Rect| {
        (
            frame.origin.x + frame.size.width / 2.0,
            frame.origin.y + frame.size.height / 2.0,
        )
    };
    let (rest, start) = (middle(lifted.frame), middle(lifted.from));
    let scale = (lifted.from.size.width / lifted.frame.size.width.max(1.0)).clamp(0.05, 20.0);
    Transform {
        a: scale,
        d: scale,
        tx: start.0 - rest.0,
        ty: start.1 - rest.1,
        ..IDENTITY
    }
}

fn darkened(size: Size) -> Id {
    let blur = runtime::send(
        runtime::class_named("UIBlurEffect"),
        "effectWithStyle:",
        &[THIN_MATERIAL],
    );
    let backdrop = runtime::send(new("UIVisualEffectView"), "initWithEffect:", &[blur]);
    set_frame(backdrop, Rect::new(0.0, 0.0, size.width, size.height));
    runtime::send(backdrop, "setUserInteractionEnabled:", &[0]);
    backdrop
}

/// A picture of the lifted view in the shape its parameters give it, with a shadow.
pub(in crate::apple::screens::controls) fn picture_of(source: Id, preview: Id, size: Size) -> Id {
    let holder = new_view_named("UIView", Rect::new(0.0, 0.0, size.width, size.height));
    let picture = runtime::send(source, "snapshotViewAfterScreenUpdates:", &[0]);
    runtime::send(holder, "addSubview:", &[picture]);
    if preview != 0 {
        let parameters = runtime::send(preview, "parameters", &[]);
        let color = runtime::send(parameters, "backgroundColor", &[]);
        if color != 0 {
            runtime::send(holder, "setBackgroundColor:", &[color]);
        }
        let path = runtime::send(parameters, "visiblePath", &[]);
        if path != 0 {
            let shape = runtime::send(runtime::class_named("CAShapeLayer"), "layer", &[]);
            runtime::send(shape, "setPath:", &[runtime::send(path, "CGPath", &[])]);
            runtime::send(runtime::send(picture, "layer", &[]), "setMask:", &[shape]);
        }
    }
    shadowed(holder);
    holder
}

fn shadowed(view: Id) {
    let layer = runtime::send(view, "layer", &[]);
    runtime::send(
        layer,
        "setShadowColor:",
        &[runtime::send(colored(SHADOW), "CGColor", &[])],
    );
    let selector = runtime::sel("setShadowOpacity:");
    if let Some(imp) = runtime::imp_for(layer, selector) {
        let set: extern "C" fn(Id, Sel, f32) = unsafe { std::mem::transmute(imp) };
        set(layer, selector, 0.25);
    }
    set_float_of(layer, "setShadowRadius:", 16.0);
    send_struct(
        layer,
        "setShadowOffset:",
        Size {
            width: 0.0,
            height: 6.0,
        },
    );
}

fn preferred(controller: Id, window: Size) -> Size {
    let wanted: Size = ask(controller, "preferredContentSize");
    let width = window.width - 2.0 * MARGIN;
    Size {
        width: if wanted.width > 0.0 {
            wanted.width.min(width)
        } else {
            width
        },
        height: if wanted.height > 0.0 {
            wanted.height
        } else {
            window.height * USUAL_PART
        },
    }
}

/// The view of a preview's own controller, in a box with round corners.
fn screen_of(configuration: Id, controller: Id, window: Size) -> Id {
    property_set_object(configuration, CONTROLLER, controller);
    let size = preferred(controller, window);
    let whole = Rect::new(0.0, 0.0, size.width, size.height);
    let holder = new_view_named("UIView", whole);
    set_float_of(runtime::send(holder, "layer", &[]), "setCornerRadius:", CORNER);
    runtime::send(holder, "setClipsToBounds:", &[1]);
    let view = runtime::send(controller, "view", &[]);
    set_frame(view, whole);
    runtime::send(view, "setAutoresizingMask:", &[(1 << 1) | (1 << 4)]);
    runtime::send(view, "setUserInteractionEnabled:", &[0]);
    runtime::send(controller, "viewWillAppear:", &[1]);
    runtime::send(holder, "addSubview:", &[view]);
    runtime::send(controller, "viewDidAppear:", &[1]);
    holder
}

/// Where the lifted view rests: near its own place, but so that the menu fits below it.
fn resting(wanted: Size, from: Rect, menu: Id, window: Size) -> Rect {
    let menu_height = if menu == 0 {
        0.0
    } else {
        showing::height_of(menu) + MARGIN
    };
    let room = (window.height - 3.0 * MARGIN - menu_height).max(window.height * 0.3);
    let fit = (room / wanted.height.max(1.0))
        .min((window.width - 2.0 * MARGIN) / wanted.width.max(1.0))
        .min(1.0);
    let (width, height) = (wanted.width * fit, wanted.height * fit);
    let left = from.origin.x + (from.size.width - width) / 2.0;
    let left = left
        .min(window.width - MARGIN - width)
        .max(MARGIN.min((window.width - width) / 2.0));
    let lowest = window.height - 2.0 * MARGIN - menu_height - height;
    let top = (from.origin.y + (from.size.height - height) / 2.0)
        .min(lowest)
        .max(2.0 * MARGIN);
    Rect::new(left, top, width, height)
}

/// Lets the lifted view sink back to its place.
pub(super) fn put_back(this: Id, configuration: Id, mut lifted: Lifted) {
    let names = [
        "contextMenuInteraction:configuration:dismissalPreviewForItemWithIdentifier:",
        "contextMenuInteraction:previewForDismissingMenuWithConfiguration:",
    ];
    let preview = targeted(this, configuration, names);
    if preview != 0 {
        lifted.from = place_of(preview, lifted.from);
    }
    let controller = get_id(configuration, CONTROLLER);
    let back = from_place(&lifted);
    let Lifted {
        backdrop, view, hidden, ..
    } = lifted;
    if controller != 0 {
        runtime::send(controller, "viewWillDisappear:", &[1]);
        counted::retain(controller);
    }
    animate_here(
        CLOSE_SECONDS,
        None,
        || {
            send_struct(view, "setTransform:", back);
            set_float_of(backdrop, "setAlpha:", 0.0);
            if controller != 0 {
                set_float_of(view, "setAlpha:", 0.0);
            }
        },
        Some(Box::new(move |_| {
            if hidden.0 != 0 {
                set_float_of(hidden.0, "setAlpha:", hidden.1);
                counted::release(hidden.0);
            }
            if controller != 0 {
                runtime::send(controller, "viewDidDisappear:", &[1]);
                counted::release(controller);
            }
            counted::release(view);
            counted::release(backdrop);
        })),
    );
    property_set_object(configuration, CONTROLLER, 0);
}
