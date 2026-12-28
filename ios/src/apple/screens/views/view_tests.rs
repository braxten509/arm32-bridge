//! Unit tests for `UIView` geometry, subview moves, autoresizing, hit-testing, and responder chain.
//!
//! Covers coordinate conversion, move hooks ordering, sibling insertion, transformed view frames,
//! autoresizing masks, `sizeToFit`, `pointInside:withEvent:`, and `UIResponder` touch forwarding.
//!
//! Uses `super::{hierarchy, view}`, `crate::apple::graphics::geometry`,
//! `crate::apple::screens::touch`, `crate::apple::shared::{object, properties}`,
//! `crate::apple_objects::runtime`, and `crate::loader::run`.
//!
//! Main parts, in order: helper constructor, coordinate-conversion and hierarchy tests,
//! frame/autoresizing/sizing tests, and responder/hit-testing tests.

use super::state::{send_rect, view_state, window_of};
use crate::apple::screens::views::count_as_shown;
use std::sync::{Mutex, Once};

use super::hierarchy::{
    attach, view_convert_point_from, view_convert_point_to, view_convert_rect_from, view_convert_rect_to,
};
use super::view::{send_transform, view_center, view_init_with_frame, view_set_transform};
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform, IDENTITY};
use crate::apple::screens::touch;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::loader::run;

fn new_test_view(class: &str, frame: Rect) -> Id {
    view_init_with_frame(runtime::send(runtime::class_named(class), "alloc", &[]), 0, frame)
}

/// Checks `convertPoint:` and `convertRect:` across bounds origins, transforms, and windows.
#[own_test]
fn points_and_rects_convert_between_views() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let make = |class: &str, frame: Rect| {
        let view = runtime::send(runtime::class_named(class), "alloc", &[]);
        send_rect(view, "initWithFrame:", frame);
        view
    };
    let point = |x: f64, y: f64| Point { x, y };
    let near = |first: Point, second: Point| (first.x - second.x).abs() < 1e-9 && (first.y - second.y).abs() < 1e-9;
    let first = make("UIWindow", Rect::new(0.0, 0.0, 320.0, 480.0));
    let second = make("UIWindow", Rect::new(100.0, 0.0, 320.0, 480.0));
    let outer = make("UIView", Rect::new(10.0, 20.0, 100.0, 100.0));
    let inner = make("UIView", Rect::new(5.0, 5.0, 50.0, 50.0));
    let scaled = make("UIView", Rect::new(0.0, 0.0, 100.0, 100.0));
    let other = make("UIView", Rect::new(0.0, 0.0, 10.0, 10.0));
    runtime::send(first, "addSubview:", &[outer]);
    runtime::send(outer, "addSubview:", &[inner]);
    runtime::send(first, "addSubview:", &[scaled]);
    runtime::send(second, "addSubview:", &[other]);
    send_rect(inner, "setBounds:", Rect::new(10.0, 0.0, 50.0, 50.0));
    view_set_transform(
        scaled,
        0,
        Transform {
            a: 2.0,
            b: 0.0,
            c: 0.0,
            d: 2.0,
            tx: 0.0,
            ty: 0.0,
        },
    );

    assert_eq!(
        view_convert_point_to(outer, 0, point(0.0, 0.0), 0),
        point(10.0, 20.0),
        "nil: the window"
    );
    assert_eq!(
        view_convert_point_to(inner, 0, point(10.0, 0.0), 0),
        point(15.0, 25.0),
        "bounds origin"
    );
    assert_eq!(view_convert_point_from(outer, 0, point(10.0, 20.0), 0), point(0.0, 0.0));
    assert_eq!(
        view_convert_point_from(outer, 0, point(10.0, 0.0), inner),
        point(5.0, 5.0)
    );
    assert_eq!(
        view_convert_point_to(inner, 0, point(10.0, 0.0), outer),
        point(5.0, 5.0)
    );
    assert!(
        near(
            view_convert_point_to(scaled, 0, point(0.0, 0.0), 0),
            point(-50.0, -50.0)
        ),
        "scaled around its center"
    );
    assert!(near(
        view_convert_point_from(scaled, 0, point(50.0, 50.0), 0),
        point(50.0, 50.0)
    ));
    assert!(
        near(
            view_convert_point_to(other, 0, point(0.0, 0.0), outer),
            point(90.0, -20.0)
        ),
        "another window: through the screen"
    );
    let rect = view_convert_rect_to(scaled, 0, Rect::new(0.0, 0.0, 100.0, 100.0), 0);
    assert!(
        near(rect.origin, point(-50.0, -50.0)) && (rect.size.width - 200.0).abs() < 1e-9,
        "{rect:?}"
    );
    let rect = view_convert_rect_from(inner, 0, Rect::new(0.0, 0.0, 10.0, 10.0), outer);
    assert_eq!(rect, Rect::new(5.0, -5.0, 10.0, 10.0));
    // nil is the receiver's window's own coordinates, not the screen: the
    // second window is 100 points to the right.
    assert!(
        near(view_convert_point_to(other, 0, point(0.0, 0.0), 0), point(0.0, 0.0)),
        "nil: its window, not the screen"
    );
    assert!(near(
        view_convert_point_from(other, 0, point(5.0, 5.0), 0),
        point(5.0, 5.0)
    ));
    assert!(
        near(view_convert_point_to(second, 0, point(1.0, 2.0), 0), point(1.0, 2.0)),
        "a window to nil: itself"
    );
    // Turned 45 degrees: the box around all four turned corners.
    let turned = make("UIView", Rect::new(0.0, 0.0, 100.0, 50.0));
    runtime::send(first, "addSubview:", &[turned]);
    let (sine, cosine) = std::f64::consts::FRAC_PI_4.sin_cos();
    view_set_transform(
        turned,
        0,
        Transform {
            a: cosine,
            b: sine,
            c: -sine,
            d: cosine,
            tx: 0.0,
            ty: 0.0,
        },
    );
    let rect = view_convert_rect_to(turned, 0, Rect::new(0.0, 0.0, 100.0, 50.0), 0);
    let side = 150.0 / 2f64.sqrt();
    assert!(
        near(rect.origin, point(50.0 - side / 2.0, 25.0 - side / 2.0))
            && (rect.size.width - side).abs() < 1e-9
            && (rect.size.height - side).abs() < 1e-9,
        "{rect:?}"
    );
}

/// Checks UIKit's move-hook delivery order across superview and window transitions.
#[own_test]
fn views_hear_their_moves_in_uikits_order() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static EVENTS: Mutex<Vec<(Id, String)>> = Mutex::new(Vec::new());
    fn note(this: Id, what: &str, other: Id) {
        EVENTS.lock().unwrap().push((this, format!("{what} {other:#x}")));
    }
    fn call_super(this: Id, name: &str, argument: Option<Id>) {
        let (uiview, selector) = (runtime::class_named("UIView"), runtime::sel(name));
        let found = lock().lookup(uiview, selector);
        // UIView lacking it is noted (a panic can't leave this C function).
        let Some(implementation) = found else {
            return note(this, &format!("no super {name}"), 0);
        };
        match argument {
            Some(other) => unsafe {
                std::mem::transmute::<usize, extern "C" fn(Id, Sel, Id)>(implementation)(this, selector, other)
            },
            None => unsafe { std::mem::transmute::<usize, extern "C" fn(Id, Sel)>(implementation)(this, selector) },
        }
    }
    extern "C" fn will_superview(this: Id, _selector: Sel, other: Id) {
        call_super(this, "willMoveToSuperview:", Some(other));
        note(this, "willMoveToSuperview:", other);
    }
    extern "C" fn did_superview(this: Id, _selector: Sel) {
        call_super(this, "didMoveToSuperview", None);
        note(this, "didMoveToSuperview", view_state(this).superview);
    }
    extern "C" fn will_window(this: Id, _selector: Sel, other: Id) {
        call_super(this, "willMoveToWindow:", Some(other));
        note(this, "willMoveToWindow:", other);
    }
    extern "C" fn did_window(this: Id, _selector: Sel) {
        call_super(this, "didMoveToWindow", None);
        note(this, "didMoveToWindow", window_of(this));
    }
    extern "C" fn did_add(this: Id, _selector: Sel, other: Id) {
        call_super(this, "didAddSubview:", Some(other));
        note(this, "didAddSubview:", other);
    }
    extern "C" fn will_remove(this: Id, _selector: Sel, other: Id) {
        call_super(this, "willRemoveSubview:", Some(other));
        note(this, "willRemoveSubview:", other);
    }
    let class = define_class("UIKitTestMovingView", "UIView", 16);
    methods(
        class,
        &[
            ("willMoveToSuperview:", will_superview as usize),
            ("didMoveToSuperview", did_superview as usize),
            ("willMoveToWindow:", will_window as usize),
            ("didMoveToWindow", did_window as usize),
            ("didAddSubview:", did_add as usize),
            ("willRemoveSubview:", will_remove as usize),
        ],
    );
    let new_view =
        |class: Class| view_init_with_frame(runtime::send(class, "alloc", &[]), 0, Rect::new(0.0, 0.0, 10.0, 10.0));
    let take = || std::mem::take(&mut *EVENTS.lock().unwrap());
    let window = new_view(runtime::class_named("UIWindow"));
    count_as_shown(window);
    let parent = new_view(class);
    runtime::send(window, "addSubview:", &[parent]);
    let (view, inner) = (new_view(class), new_view(class));
    runtime::send(view, "addSubview:", &[inner]);
    take();
    let entry = |object: Id, what: &str, other: Id| (object, format!("{what} {other:#x}"));
    runtime::send(parent, "addSubview:", &[view]);
    // As UIKit's _addSubview:positioned:relativeTo: (0x59f27): the window
    // hooks for the whole subtree come before willMoveToSuperview:.
    assert_eq!(
        take(),
        [
            entry(view, "willMoveToWindow:", window),
            entry(inner, "willMoveToWindow:", window),
            entry(view, "willMoveToSuperview:", parent),
            entry(view, "didMoveToWindow", window),
            entry(inner, "didMoveToWindow", window),
            entry(view, "didMoveToSuperview", parent),
            entry(parent, "didAddSubview:", view),
        ]
    );
    runtime::send(view, "removeFromSuperview", &[]);
    assert_eq!(
        take(),
        [
            entry(parent, "willRemoveSubview:", view),
            entry(view, "willMoveToSuperview:", 0),
            entry(view, "willMoveToWindow:", 0),
            entry(inner, "willMoveToWindow:", 0),
            entry(view, "didMoveToWindow", 0),
            entry(inner, "didMoveToWindow", 0),
            entry(view, "didMoveToSuperview", 0),
        ]
    );
}

#[own_test]
fn subview_moved_above_or_below_sibling_lands_next_to_it() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let new_plain = || runtime::send(runtime::alloc_instance(runtime::class_named("UIView")), "init", &[]);
    let (parent, first, second, third) = (new_plain(), new_plain(), new_plain(), new_plain());
    for view in [first, second, third] {
        runtime::send(parent, "addSubview:", &[view]);
    }
    runtime::send(parent, "insertSubview:aboveSubview:", &[first, second]);
    assert_eq!(
        view_state(parent).subviews,
        [second, first, third],
        "a lower subview moved above a sibling goes just above it"
    );
    runtime::send(parent, "insertSubview:belowSubview:", &[second, third]);
    assert_eq!(
        view_state(parent).subviews,
        [first, second, third],
        "a lower subview moved below a sibling goes just below it"
    );
    runtime::send(parent, "insertSubview:belowSubview:", &[third, first]);
    assert_eq!(
        view_state(parent).subviews,
        [third, first, second],
        "a higher subview moved below a sibling goes just below it"
    );
}

/// Checks that a transformed view's frame reflects its transformed bounds and keeps its transform.
#[own_test]
fn transformed_view_frame_is_its_transformed_box() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let rect = |view: Id, name: &str| {
        let selector = runtime::sel(name);
        let function: extern "C" fn(Id, Sel) -> Rect =
            unsafe { std::mem::transmute(runtime::imp_for(view, selector).unwrap()) };
        function(view, selector)
    };
    let card = view_init_with_frame(
        runtime::send(runtime::class_named("UIView"), "alloc", &[]),
        0,
        Rect::new(0.0, 0.0, 160.0, 200.0),
    );
    send_transform(
        card,
        "setTransform:",
        Transform {
            a: 0.5,
            d: 0.5,
            ..IDENTITY
        },
    );
    assert_eq!(rect(card, "frame"), Rect::new(40.0, 50.0, 80.0, 100.0));
    send_rect(card, "setFrame:", Rect::new(10.0, 0.0, 80.0, 100.0));
    assert_eq!(rect(card, "frame"), Rect::new(10.0, 0.0, 80.0, 100.0));
    assert_eq!(
        rect(card, "bounds"),
        Rect::new(0.0, 0.0, 160.0, 200.0),
        "bounds keep the card's own size"
    );
    assert_eq!(view_center(card, 0), Point { x: 50.0, y: 50.0 });
    assert_eq!(
        rect(runtime::send(card, "layer", &[]), "frame"),
        Rect::new(10.0, 0.0, 80.0, 100.0),
        "the layer's frame too"
    );
}

/// Checks UIKit autoresizing masks propagating across subviews on frame and bounds changes.
#[own_test]
fn subviews_follow_their_autoresizing_masks() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let new_view = |frame: Rect, mask: u64| {
        let view = view_init_with_frame(runtime::send(runtime::class_named("UIView"), "alloc", &[]), 0, frame);
        property_set(view, "autoresizing", mask);
        view
    };
    let root = new_view(Rect::new(0.0, 0.0, 480.0, 320.0), 0);
    let background = new_view(Rect::new(0.0, 0.0, 480.0, 320.0), 2 | 16); // flexible width and height
    let inside = new_view(Rect::new(10.0, 10.0, 460.0, 20.0), 2); // flexible width, in the background
    let centred = new_view(Rect::new(100.0, 200.0, 72.0, 20.0), 1 | 4 | 32); // flexible margins but the top
    let fixed = new_view(Rect::new(10.0, 10.0, 20.0, 20.0), 0);
    let right = new_view(Rect::new(400.0, 10.0, 50.0, 20.0), 1); // flexible left margin
    runtime::send(background, "addSubview:", &[inside]);
    for child in [background, centred, fixed, right] {
        runtime::send(root, "addSubview:", &[child]);
    }
    send_rect(root, "setFrame:", Rect::new(0.0, 0.0, 568.0, 320.0));
    let frame = |view: Id| view_state(view).frame;
    assert_eq!(frame(background), Rect::new(0.0, 0.0, 568.0, 320.0));
    assert_eq!(
        frame(inside),
        Rect::new(10.0, 10.0, 548.0, 20.0),
        "grandchildren follow"
    );
    // 88 more points: left margin 100 of the 408 flexible takes its share, cut to a whole pixel.
    let moved = frame(centred);
    let cut_off = 100.0 + 88.0 * 100.0 / 408.0 - moved.origin.x;
    assert!((0.0..1.0).contains(&cut_off) && moved.size.width == 72.0, "{moved:?}");
    assert_eq!(moved.origin.y, 200.0, "same height: nothing moves down");
    assert_eq!(frame(fixed), Rect::new(10.0, 10.0, 20.0, 20.0));
    assert_eq!(frame(right), Rect::new(488.0, 10.0, 50.0, 20.0));
    // Through setBounds: too; and not when the view doesn't autoresize subviews.
    send_rect(root, "setBounds:", Rect::new(0.0, 0.0, 480.0, 320.0));
    assert_eq!(frame(background).size.width, 480.0);
    property_set(root, "autoresizes", 0);
    send_rect(root, "setFrame:", Rect::new(0.0, 0.0, 568.0, 320.0));
    assert_eq!(frame(background).size.width, 480.0);
}

/// Checks responder-chain linkage across controller views, controllers, and superviews.
#[own_test]
fn responder_chain_links_views_controllers_and_superviews() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let new_view = |class: Class, frame: Rect| view_init_with_frame(runtime::send(class, "alloc", &[]), 0, frame);
    let controller = runtime::send(
        runtime::send(runtime::class_named("UIViewController"), "alloc", &[]),
        "init",
        &[],
    );
    let view = runtime::send(controller, "view", &[]);
    let child = new_view(runtime::class_named("UIView"), Rect::new(10.0, 10.0, 50.0, 50.0));
    let window = new_view(runtime::class_named("UIWindow"), Rect::new(0.0, 0.0, 568.0, 320.0));
    count_as_shown(window);
    runtime::send(window, "addSubview:", &[view]);
    runtime::send(view, "addSubview:", &[child]);
    assert_eq!(
        runtime::send(view, "nextResponder", &[]),
        controller,
        "a controller's view answers its controller"
    );
    assert_eq!(
        runtime::send(child, "nextResponder", &[]),
        view,
        "a plain subview answers its superview"
    );
    assert_eq!(
        runtime::send(controller, "nextResponder", &[]),
        window,
        "the controller answers its view's superview"
    );
}

/// Checks that touches on plain views and scroll views forward up the responder chain.
#[own_test]
fn touches_on_plain_view_pass_to_its_superview() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());
    extern "C" fn note(_this: Id, selector: Sel, _touches: Id, _event: Id) {
        HEARD.lock().unwrap().push(lock().sel_name(selector));
    }
    let parent_class = define_class("UIKitTestTouchParent", "UIView", 8);
    methods(
        parent_class,
        &[
            ("touchesBegan:withEvent:", note as usize),
            ("touchesMoved:withEvent:", note as usize),
            ("touchesEnded:withEvent:", note as usize),
            ("touchesCancelled:withEvent:", note as usize),
        ],
    );
    let new_view = |class: Class, frame: Rect| view_init_with_frame(runtime::send(class, "alloc", &[]), 0, frame);
    let parent = new_view(parent_class, Rect::new(0.0, 0.0, 568.0, 320.0));
    let scroll = new_view(
        runtime::class_named("UIScrollView"),
        Rect::new(10.0, 10.0, 100.0, 100.0),
    );
    let child = new_view(runtime::class_named("UIView"), Rect::new(0.0, 0.0, 50.0, 50.0));
    runtime::send(parent, "addSubview:", &[scroll]);
    runtime::send(scroll, "addSubview:", &[child]);
    for name in [
        "touchesBegan:withEvent:",
        "touchesMoved:withEvent:",
        "touchesEnded:withEvent:",
        "touchesCancelled:withEvent:",
    ] {
        runtime::send(scroll, name, &[0, 0]);
    }
    assert_eq!(
        std::mem::take(&mut *HEARD.lock().unwrap()),
        [
            "touchesBegan:withEvent:",
            "touchesMoved:withEvent:",
            "touchesEnded:withEvent:",
            "touchesCancelled:withEvent:"
        ],
        "the scroll view passed each touch on"
    );
    for name in [
        "touchesBegan:withEvent:",
        "touchesMoved:withEvent:",
        "touchesEnded:withEvent:",
        "touchesCancelled:withEvent:",
    ] {
        runtime::send(child, name, &[0, 0]);
    }
    assert_eq!(
        std::mem::take(&mut *HEARD.lock().unwrap()),
        [
            "touchesBegan:withEvent:",
            "touchesMoved:withEvent:",
            "touchesEnded:withEvent:",
            "touchesCancelled:withEvent:"
        ],
        "a plain child passes through its scroll view (and parent) once each"
    );
}

/// Checks that hit-testing queries each view's own `-pointInside:withEvent:` override.
#[own_test]
fn hit_testing_asks_each_views_own_point_inside() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    extern "C" fn never_inside(_this: Id, _selector: Sel, _point: Point, _event: Id) -> bool {
        false
    }
    let class = define_class("UIKitTestPassThroughView", "UIView", 16);
    methods(class, &[("pointInside:withEvent:", never_inside as usize)]);
    let window = new_test_view("UIWindow", Rect::new(0.0, 0.0, 568.0, 320.0));
    count_as_shown(window);
    let below = new_test_view("UIView", Rect::new(0.0, 0.0, 568.0, 320.0));
    let cover = view_init_with_frame(runtime::send(class, "alloc", &[]), 0, Rect::new(0.0, 0.0, 568.0, 320.0));
    attach(window, below, None);
    attach(window, cover, None);
    assert_eq!(
        touch::hit_test(window, Point { x: 100.0, y: 100.0 }),
        below,
        "the cover said no"
    );
    for name in ["pointInside:withEvent:", "hitTest:withEvent:"] {
        assert!(
            runtime::imp_for(below, runtime::sel(name)).is_some(),
            "UIView answers {name} (games call it, or super)"
        );
    }
}

/// Checks that `sizeToFit` updates frame size using `-sizeThatFits:`.
#[own_test]
fn size_to_fit_asks_size_that_fits() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    extern "C" fn fits(_this: Id, _selector: Sel, _size: Size) -> Size {
        Size {
            width: 30.0,
            height: 12.0,
        }
    }
    let class = define_class("UIKitTestFittingView", "UIView", 16);
    methods(class, &[("sizeThatFits:", fits as usize)]);
    let view = view_init_with_frame(runtime::send(class, "alloc", &[]), 0, Rect::new(5.0, 6.0, 100.0, 100.0));
    runtime::send(view, "sizeToFit", &[]);
    assert_eq!(view_state(view).frame, Rect::new(5.0, 6.0, 30.0, 12.0));
}
