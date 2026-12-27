//! Methods later iOS versions added to views, screens and the app object.
//!
//! Settings that change nothing here are only remembered (`stored_settings`).
//!
//! Used by `super::register`. Uses `super::{auto_layout, helpers}`,
//! `crate::apple::graphics::{drawing, geometry, pictures}`,
//! `crate::apple::shared::{object, properties, stored_settings, stubs}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register` with its lists, views, and the app.

use super::auto_layout::bounds_of;
use super::helpers::{call_rect, new_view_named, view_class};
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::pictures::view_image;
use crate::apple::screens::views::screen_points;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `UISemanticContentAttributeForceRightToLeft`.
const FORCE_RIGHT_TO_LEFT: isize = 4;
/// How bright a screen says it is until the game changes it.
const HALF_BRIGHT: f64 = 0.5;

/// Adds the methods to classes registered before.
pub(super) fn register() {
    register_views();
    register_app();
    for (class, settings) in SETTINGS {
        let class = runtime::class_named(class);
        if class != 0 {
            stored_settings(class, settings);
        }
    }
}

const SETTINGS: &[(&str, &[(&str, Setting)])] = &[
    ("UIView", &[("semanticContentAttribute", Setting::Integer(0))]),
    // How a see-through layer's parts are blended is not changed by these.
    (
        "CALayer",
        &[
            ("allowsGroupOpacity", Setting::Flag(true)),
            ("allowsEdgeAntialiasing", Setting::Flag(false)),
        ],
    ),
    (
        "UIScreen",
        &[
            ("brightness", Setting::Number(HALF_BRIGHT)),
            ("wantsSoftwareDimming", Setting::Flag(false)),
        ],
    ),
    // `UIScrollViewContentInsetAdjustmentAutomatic`; there are no bars to keep clear of.
    (
        "UIScrollView",
        &[("contentInsetAdjustmentBehavior", Setting::Integer(0))],
    ),
    (
        "UIViewController",
        &[("modalPresentationCapturesStatusBarAppearance", Setting::Flag(false))],
    ),
];

fn register_views() {
    view_class("_UIReplicantView", "UIView");
    let view = runtime::class_named("UIView");
    class_methods(
        view,
        &[(
            "userInterfaceLayoutDirectionForSemanticContentAttribute:",
            direction_for as usize,
        )],
    );
    methods(
        view,
        &[
            ("effectiveUserInterfaceLayoutDirection", direction as usize),
            ("drawViewHierarchyInRect:afterScreenUpdates:", draw_hierarchy as usize),
            ("snapshotViewAfterScreenUpdates:", snapshot as usize),
        ],
    );
    let nothing = stubs::return_nothing as usize;
    methods(
        runtime::class_named("UIViewController"),
        &[
            ("setNeedsUpdateOfHomeIndicatorAutoHidden", nothing),
            ("setNeedsUpdateOfScreenEdgesDeferringSystemGestures", nothing),
            ("setNeedsUpdateOfSupportedInterfaceOrientations", nothing),
            ("setNeedsUpdateOfPrefersPointerLocked", nothing),
        ],
    );
    methods(
        runtime::class_named("UIScreen"),
        &[
            ("maximumFramesPerSecond", frames_per_second as usize),
            ("isCaptured", stubs::return_false as usize),
        ],
    );
}

fn register_app() {
    methods(
        runtime::class_named("UIApplication"),
        &[
            ("backgroundTimeRemaining", background_time_remaining as usize),
            (
                "beginBackgroundTaskWithName:expirationHandler:",
                begin_named_task as usize,
            ),
        ],
    );
    let bar = define_class("UIStatusBarManager", "NSObject", 8);
    methods(
        bar,
        &[
            ("statusBarFrame", no_rect as usize),
            ("isStatusBarHidden", stubs::return_true as usize),
            ("statusBarStyle", stubs::return_nil as usize),
        ],
    );
    let scene = runtime::class_named("UIWindowScene");
    if scene != 0 {
        methods(scene, &[("statusBarManager", status_bar as usize)]);
    }
}

// ----- Views -----

/// `UIUserInterfaceLayoutDirection`: 0 is left to right, 1 right to left.
extern "C" fn direction_for(_: Class, _: Sel, attribute: isize) -> isize {
    (attribute == FORCE_RIGHT_TO_LEFT) as isize
}

extern "C" fn direction(this: Id, _: Sel) -> isize {
    direction_for(0, 0, runtime::send(this, "semanticContentAttribute", &[]) as isize)
}

extern "C" fn draw_hierarchy(this: Id, _: Sel, rect: Rect, after_updates: u8) -> bool {
    if drawing::current_context() == 0 {
        return false;
    }
    let shown = view_image(this, after_updates != 0, screen_points().2);
    if shown == 0 {
        return false;
    }
    let picture = runtime::send(runtime::class_named("UIImage"), "imageWithCGImage:", &[shown]);
    counted::release(shown);
    call_rect(picture, "drawInRect:", rect);
    true
}

/// A view that keeps showing what this one shows now.
extern "C" fn snapshot(this: Id, _: Sel, after_updates: u8) -> Id {
    let shown = view_image(this, after_updates != 0, screen_points().2);
    let copy = new_view_named("_UIReplicantView", bounds_of(this));
    if shown != 0 {
        runtime::send(runtime::send(copy, "layer", &[]), "setContents:", &[shown]);
        counted::release(shown);
    }
    runtime::send(copy, "autorelease", &[])
}

extern "C" fn frames_per_second(_this: Id, _: Sel) -> isize {
    (1.0 / crate::apple::core_data::run_loop::refresh_seconds()).round() as isize
}

// ----- The app -----

extern "C" fn background_time_remaining(_this: Id, _: Sel) -> f64 {
    crate::apple::services::background_tasks::time_remaining()
}

extern "C" fn begin_named_task(this: Id, _: Sel, _name: Id, handler: usize) -> usize {
    runtime::send(this, "beginBackgroundTaskWithExpirationHandler:", &[handler])
}

extern "C" fn no_rect(_this: Id, _: Sel) -> Rect {
    Rect::default()
}

extern "C" fn status_bar(_this: Id, _: Sel) -> Id {
    static BAR: std::sync::OnceLock<Id> = std::sync::OnceLock::new();
    *BAR.get_or_init(|| runtime::alloc_instance(runtime::class_named("UIStatusBarManager")))
}
