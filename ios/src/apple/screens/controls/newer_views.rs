//! Methods later iOS versions added to views, screens, pictures and the app object.
//!
//! Settings that change nothing here are only remembered (`stored_settings`).
//!
//! Used by `super::register`. Uses `super::{helpers, layout_anchors}`,
//! `crate::apple::core_data::string`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::{object, properties, stored_settings, stubs}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register` with its lists, views, pictures from a bundle, and the app.

use super::helpers::{get_id, new_view_named};
use super::layout_anchors::bounds_of;
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `UISemanticContentAttributeForceRightToLeft`.
const FORCE_RIGHT_TO_LEFT: isize = 4;
/// How bright a screen says it is until the game changes it.
const HALF_BRIGHT: f64 = 0.5;
const TINT: &str = "tintColor";
/// The tint color of an iPhone app that chooses none (iOS 7 and later).
const SYSTEM_BLUE: [f64; 3] = [0.0, 122.0 / 255.0, 1.0];

/// Adds the methods to classes registered before.
pub(super) fn register() {
    register_views();
    register_pictures();
    register_app();
    for (class, settings) in SETTINGS {
        let class = runtime::class_named(class);
        if class != 0 {
            stored_settings(class, settings);
        }
    }
}

const SETTINGS: &[(&str, &[(&str, Setting)])] = &[
    (
        "UIView",
        &[
            ("semanticContentAttribute", Setting::Integer(0)),
            ("tintAdjustmentMode", Setting::Integer(0)),
        ],
    ),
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
    (
        "UINavigationBar",
        &[
            ("standardAppearance", Setting::Object),
            ("compactAppearance", Setting::Object),
            ("scrollEdgeAppearance", Setting::Object),
            ("prefersLargeTitles", Setting::Flag(false)),
        ],
    ),
    ("UITextView", &[("linkTextAttributes", Setting::Copied)]),
];

fn register_views() {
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
            ("tintColor", tint as usize),
            ("setTintColor:", set_tint as usize),
            ("tintColorDidChange", stubs::return_nothing as usize),
            ("drawViewHierarchyInRect:afterScreenUpdates:", draw_hierarchy as usize),
            ("snapshotViewAfterScreenUpdates:", snapshot as usize),
            (
                "systemLayoutSizeFittingSize:withHorizontalFittingPriority:verticalFittingPriority:",
                fitting_size as usize,
            ),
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

fn register_pictures() {
    let image = runtime::class_named("UIImage");
    class_methods(
        image,
        &[
            (
                "imageNamed:inBundle:compatibleWithTraitCollection:",
                image_in_bundle as usize,
            ),
            ("imageNamed:inBundle:withConfiguration:", image_in_bundle as usize),
        ],
    );
    // A picture is drawn in its own colors in every mode.
    methods(image, &[("imageWithRenderingMode:", same_picture as usize)]);
}

fn register_app() {
    methods(
        runtime::class_named("UIApplication"),
        &[
            ("backgroundTimeRemaining", no_time_limit as usize),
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

/// A view's own tint color, or the one of the view it is in; blue where nobody chose one.
extern "C" fn tint(this: Id, _: Sel) -> Id {
    tint_of(this)
}

fn tint_of(view: Id) -> Id {
    let own = get_id(view, TINT);
    if own != 0 {
        return own;
    }
    match runtime::send(view, "superview", &[]) {
        0 => {
            let [red, green, blue] = SYSTEM_BLUE;
            crate::apple::screens::views::color(red, green, blue, 1.0)
        }
        parent => tint_of(parent),
    }
}

extern "C" fn set_tint(this: Id, _: Sel, color: Id) {
    property_set_object(this, TINT, color);
    runtime::send(this, "tintColorDidChange", &[]);
}

extern "C" fn draw_hierarchy(this: Id, _: Sel, _rect: Rect, _after: u8) -> bool {
    let context = crate::apple::graphics::drawing::current_context();
    if context == 0 {
        return false;
    }
    runtime::send(runtime::send(this, "layer", &[]), "renderInContext:", &[context]);
    true
}

/// A plain view of the same size: the picture of what is on the screen is not taken.
extern "C" fn snapshot(this: Id, _: Sel, _after: u8) -> Id {
    new_view_named("UIView", bounds_of(this))
}

extern "C" fn fitting_size(this: Id, selector: Sel, target: Size, _horizontal: f32, _vertical: f32) -> Size {
    super::view_extras::view_fitting_size(this, selector, target)
}

extern "C" fn frames_per_second(_this: Id, _: Sel) -> isize {
    (1.0 / crate::apple::core_data::run_loop::refresh_seconds()).round() as isize
}

// ----- Pictures from a bundle -----

/// A named picture in a bundle's folder; the app's own pictures, or no bundle, as `imageNamed:`.
extern "C" fn image_in_bundle(class: Class, _: Sel, name: Id, bundle: Id, _traits: Id) -> Id {
    if name == 0 {
        return 0;
    }
    let own = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    if bundle != 0 && bundle != own {
        let folder = string::get(runtime::send(bundle, "resourcePath", &[]));
        let name = string::get(name);
        let (stem, suffix) = match name.rsplit_once('.') {
            Some((stem, suffix)) if !stem.is_empty() => (stem, suffix),
            _ => (name.as_str(), "png"),
        };
        for scale in ["@3x", "@2x", ""] {
            let path = format!("{folder}/{stem}{scale}.{suffix}");
            if std::path::Path::new(&path).is_file() {
                return runtime::send(class, "imageWithContentsOfFile:", &[string::make(&path)]);
            }
        }
        return 0;
    }
    runtime::send(class, "imageNamed:", &[name])
}

extern "C" fn same_picture(this: Id, _: Sel, _mode: isize) -> Id {
    this
}

// ----- The app -----

extern "C" fn no_time_limit(_this: Id, _: Sel) -> f64 {
    f64::MAX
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
