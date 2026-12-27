//! Missing UIKit classes added across recent iOS releases.
//!
//! Used by `super::register`. Defines missing toolbar, feedback, color-effect, menu, scene,
//! transition, layout-region, sidebar, titlebar, and zoom-transition context classes.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::{counted, described, object, properties}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Described` class tables, `register`, and custom factory/initializer
//! implementations.

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Point;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{EmptyList, Make, Nothing, Shared, Text};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Weak, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;

const SIMPLE_CLASSES: &[Described] = &[
    Described {
        name: "UIColorEffect",
        parent: "UIVisualEffect",
        properties: &[("color", Strong)],
        of_class: &[("effectWithColor:", Make(&["color"]))],
        ..BARE
    },
    Described {
        name: "UIDeferredMenuElementProvider",
        properties: &[("elementProvider", Copied)],
        of_class: &[("providerWithElementProvider:", Make(&["elementProvider"]))],
        ..BARE
    },
    Described {
        name: "UIDocumentPickerExtensionViewController",
        parent: "UIViewController",
        properties: &[
            ("documentStorageURL", Strong),
            ("providerIdentifier", Copied),
            ("originalURL", Strong),
            ("validTypes", Copied),
            ("documentPickerMode", Whole(0)),
        ],
        of_object: &[
            ("prepareForPresentationInMode:", Nothing),
            ("dismissGrantingAccessToURL:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIMenuSystemFindElementGroupConfiguration",
        properties: &[("style", Whole(0))],
        ..BARE
    },
    Described {
        name: "UIPrintServiceExtension",
        of_object: &[("printerDestinationsForPrintInfo:", EmptyList)],
        ..BARE
    },
    Described {
        name: "UISceneAccessory",
        properties: &[("configuration", Strong), ("userInfo", Copied)],
        of_class: &[
            (
                "cameraCaptureSceneAccessoryWithConfiguration:",
                Make(&["configuration"]),
            ),
            (
                "cameraCaptureSceneAccessoryWithConfiguration:userInfo:",
                Make(&["configuration", "userInfo"]),
            ),
            (
                "externalNonInteractiveSceneAccessoryWithConfiguration:",
                Make(&["configuration"]),
            ),
            (
                "externalNonInteractiveSceneAccessoryWithConfiguration:userInfo:",
                Make(&["configuration", "userInfo"]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "UISceneAccessoryRegistration",
        properties: &[("accessory", Strong)],
        of_object: &[("invalidate", Nothing)],
        ..BARE
    },
    Described {
        name: "UISceneSizeRestrictions",
        properties: &[("allowsFullScreen", Flag(true))],
        ..BARE
    },
    Described {
        name: "UISceneSystemProtectionManager",
        properties: &[("userAuthenticationEnabled", Flag(false))],
        ..BARE
    },
    Described {
        name: "UISceneWindowingBehaviors",
        properties: &[("closable", Flag(false)), ("miniaturizable", Flag(false))],
        ..BARE
    },
    Described {
        name: "UISceneWindowingControlStyle",
        properties: &[("styleKind", Whole(0))],
        of_class: &[("minimalStyle", Shared), ("unifiedStyle", Shared)],
        ..BARE
    },
    Described {
        name: "UIScreenshotService",
        properties: &[("delegate", Weak), ("windowScene", Weak)],
        ..BARE
    },
    Described {
        name: "UIShapeResolutionContext",
        properties: &[("contentShape", Strong)],
        ..BARE
    },
    Described {
        name: "UIStoryboardPopoverSegue",
        parent: "UIStoryboardSegue",
        properties: &[("popoverController", Strong)],
        ..BARE
    },
    Described {
        name: "UITabSidebarScrollTarget",
        properties: &[("targetKind", Whole(0)), ("tab", Strong)],
        of_class: &[
            ("targetForHeader", Shared),
            ("targetForFooter", Shared),
            ("targetForTab:", Make(&["tab"])),
        ],
        ..BARE
    },
    Described {
        name: "UITitlebar",
        properties: &[
            ("autoHidesToolbarInFullScreen", Flag(false)),
            ("representedURL", Strong),
            ("titleVisibility", Whole(0)),
            ("toolbarStyle", Whole(0)),
            ("toolbar", Strong),
        ],
        ..BARE
    },
    Described {
        name: "UIZoomTransitionAlignmentRectContext",
        properties: &[("sourceView", Strong), ("zoomedViewController", Strong)],
        ..BARE
    },
    Described {
        name: "UIZoomTransitionInteractionContext",
        properties: &[("willBegin", Flag(false)), ("location", Whole(0))],
        ..BARE
    },
    Described {
        name: "UIZoomTransitionSourceViewProviderContext",
        properties: &[("sourceViewController", Strong), ("zoomedViewController", Strong)],
        ..BARE
    },
    Described {
        name: "UIFocusDebugger",
        of_class: &[
            ("help", Text("Focus debugging is available in Xcode.")),
            ("status", Text("No active focus system.")),
            ("checkFocusabilityForItem:", Text("Item focusability checked.")),
            ("focusGroupsForEnvironment:", Text("No focus groups.")),
            (
                "preferredFocusEnvironmentsForEnvironment:",
                Text("No preferred focus environments."),
            ),
            (
                "simulateFocusUpdateRequestFromEnvironment:",
                Text("Simulated focus update."),
            ),
        ],
        ..BARE
    },
];

/// Registers all missing UIKit classes.
pub(super) fn register() {
    describe(SIMPLE_CLASSES);
    register_canvas_feedback_generator();
    register_view_controller_transition();
    register_view_layout_region();
}

fn register_canvas_feedback_generator() {
    let parent = if runtime::class_named("UIFeedbackGenerator") != 0 {
        "UIFeedbackGenerator"
    } else {
        "NSObject"
    };
    let class = define_class("UICanvasFeedbackGenerator", parent, INSTANCE_SIZE);
    methods(
        class,
        &[
            ("alignmentOccurredAtLocation:", canvas_feedback_point as usize),
            ("pathCompletedAtLocation:", canvas_feedback_point as usize),
        ],
    );
}

extern "C" fn canvas_feedback_point(_this: Id, _: Sel, _location: Point) {}

fn register_view_controller_transition() {
    let class = define_class("UIViewControllerTransition", "NSObject", INSTANCE_SIZE);
    class_methods(
        class,
        &[
            ("coverVerticalTransition", transition_cover_vertical as usize),
            ("crossDissolveTransition", transition_cross_dissolve as usize),
            ("flipHorizontalTransition", transition_flip_horizontal as usize),
            ("partialCurlTransition", transition_partial_curl as usize),
            ("zoomWithOptions:sourceViewProvider:", transition_zoom_view as usize),
            (
                "zoomWithOptions:sourceBarButtonItemProvider:",
                transition_zoom_bar_button as usize,
            ),
        ],
    );
}

fn make_transition(kind: isize, options: Id, provider: usize) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("UIViewControllerTransition"));
    property_set(instance, "uiTransitionKind", kind as u64);
    if options != 0 {
        property_set_object(instance, "uiTransitionOptions", options);
    }
    if provider != 0 {
        property_set(instance, "uiTransitionProvider", provider as u64);
    }
    counted::autorelease(instance)
}

extern "C" fn transition_cover_vertical(_class: Class, _: Sel) -> Id {
    make_transition(0, 0, 0)
}

extern "C" fn transition_cross_dissolve(_class: Class, _: Sel) -> Id {
    make_transition(1, 0, 0)
}

extern "C" fn transition_flip_horizontal(_class: Class, _: Sel) -> Id {
    make_transition(2, 0, 0)
}

extern "C" fn transition_partial_curl(_class: Class, _: Sel) -> Id {
    make_transition(3, 0, 0)
}

extern "C" fn transition_zoom_view(_class: Class, _: Sel, options: Id, provider: usize) -> Id {
    make_transition(4, options, provider)
}

extern "C" fn transition_zoom_bar_button(_class: Class, _: Sel, options: Id, provider: usize) -> Id {
    make_transition(5, options, provider)
}

fn register_view_layout_region() {
    let class = define_class("UIViewLayoutRegion", "NSObject", INSTANCE_SIZE);
    class_methods(
        class,
        &[
            ("safeAreaLayoutRegionWithCornerAdaptation:", region_safe_area as usize),
            ("marginsLayoutRegionWithCornerAdaptation:", region_margins as usize),
            (
                "readableContentLayoutRegionWithCornerAdaptation:",
                region_readable as usize,
            ),
            ("layoutRegionForBarOnEdge:", region_bar_edge as usize),
            ("layoutRegionForBarOnEdge:extent:", region_bar_edge_extent as usize),
            (
                "layoutRegionForBarOnDirectionalEdge:",
                region_bar_directional_edge as usize,
            ),
            (
                "layoutRegionForBarOnDirectionalEdge:extent:",
                region_bar_directional_extent as usize,
            ),
        ],
    );
    methods(
        class,
        &[
            ("description", region_description as usize),
            ("copyWithZone:", region_copy as usize),
        ],
    );
}

fn make_region(kind: isize, edge: usize, adaptation: isize) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("UIViewLayoutRegion"));
    property_set(instance, "uiLayoutRegionKind", kind as u64);
    property_set(instance, "uiLayoutRegionEdge", edge as u64);
    property_set(instance, "uiLayoutRegionAdaptation", adaptation as u64);
    counted::autorelease(instance)
}

extern "C" fn region_safe_area(_class: Class, _: Sel, adaptation: isize) -> Id {
    make_region(0, 0, adaptation)
}

extern "C" fn region_margins(_class: Class, _: Sel, adaptation: isize) -> Id {
    make_region(1, 0, adaptation)
}

extern "C" fn region_readable(_class: Class, _: Sel, adaptation: isize) -> Id {
    make_region(2, 0, adaptation)
}

extern "C" fn region_bar_edge(_class: Class, _: Sel, edge: usize) -> Id {
    make_region(3, edge, 0)
}

extern "C" fn region_bar_edge_extent(_class: Class, _: Sel, edge: usize, extent: isize) -> Id {
    make_region(3, edge, extent)
}

extern "C" fn region_bar_directional_edge(_class: Class, _: Sel, edge: usize) -> Id {
    make_region(4, edge, 0)
}

extern "C" fn region_bar_directional_extent(_class: Class, _: Sel, edge: usize, extent: isize) -> Id {
    make_region(4, edge, extent)
}

extern "C" fn region_description(this: Id, _: Sel) -> Id {
    let kind = property_get(this, "uiLayoutRegionKind").unwrap_or(0);
    let _ = collections::array_from;
    string::hand_out(&format!("<UIViewLayoutRegion kind={kind}>"))
}

extern "C" fn region_copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}
