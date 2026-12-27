//! Missing UIKit view, control, scroll, trait, shape, and pasteboard behavioral methods.
//!
//! Used by `super::register`. Adds implementations for `UISegmentedControl` action segments,
//! `UISpringTimingParameters` bounce initializers, `UIScrollView` controls, `UITabBarController`
//! tabs, `UITraitCollection` traits, `UIShape` rects, and `UIView` / `UIPasteboard` helpers.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::graphics::geometry`,
//! `crate::apple::screens::controls::Insets`, `crate::apple::shared`, `crate::apple_objects`,
//! and `crate::apple_system::mach`.
//!
//! Main parts, in order: `register`, controls & scrolling, traits & shapes, and view helpers.

use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, Range};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::controls::Insets;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{call_block, BlockHeader};

/// Registers behavioral methods on UIKit view, control, scroll, trait, and shape classes.
pub(super) fn register() {
    register_controls_and_scrolling();
    register_traits_and_shapes();
    register_views_and_controllers();
}

fn register_controls_and_scrolling() {
    let segmented = runtime::class_named("UISegmentedControl");
    if segmented != 0 {
        methods(
            segmented,
            &[
                ("initWithFrame:actions:", segmented_init_actions as usize),
                (
                    "insertSegmentWithAction:atIndex:animated:",
                    segmented_insert_action as usize,
                ),
                ("setAction:forSegmentAtIndex:", segmented_set_action as usize),
                ("actionForSegmentAtIndex:", segmented_action_at as usize),
                (
                    "segmentIndexForActionIdentifier:",
                    segmented_index_for_identifier as usize,
                ),
            ],
        );
    }

    let spring = runtime::class_named("UISpringTimingParameters");
    if spring != 0 {
        methods(
            spring,
            &[
                ("initWithDuration:bounce:", spring_init_bounce as usize),
                (
                    "initWithDuration:bounce:initialVelocity:",
                    spring_init_bounce_velocity as usize,
                ),
            ],
        );
    }

    let scroll = runtime::class_named("UIScrollView");
    if scroll != 0 {
        methods(
            scroll,
            &[
                ("bouncesHorizontally", scroll_bounces_horizontal as usize),
                ("setBouncesHorizontally:", scroll_set_bounces_horizontal as usize),
                ("bouncesVertically", scroll_bounces_vertical as usize),
                ("setBouncesVertically:", scroll_set_bounces_vertical as usize),
                (
                    "transfersHorizontalScrollingToParent",
                    scroll_transfers_horizontal as usize,
                ),
                (
                    "setTransfersHorizontalScrollingToParent:",
                    scroll_set_transfers_horizontal as usize,
                ),
                ("transfersVerticalScrollingToParent", scroll_transfers_vertical as usize),
                (
                    "setTransfersVerticalScrollingToParent:",
                    scroll_set_transfers_vertical as usize,
                ),
                ("contentAlignmentPoint", scroll_alignment_point as usize),
                ("setContentAlignmentPoint:", scroll_set_alignment_point as usize),
                (
                    "withScrollIndicatorsShownForContentOffsetChanges:",
                    scroll_with_indicators as usize,
                ),
            ],
        );
    }

    let tab_bar = runtime::class_named("UITabBarController");
    if tab_bar != 0 {
        methods(
            tab_bar,
            &[
                ("initWithTabs:", tab_bar_init_tabs as usize),
                ("performBatchUpdates:", run_void_block as usize),
                ("prominentTabIdentifier", tab_bar_prominent as usize),
                ("setProminentTabIdentifier:", tab_bar_set_prominent as usize),
                (
                    "setProminentTabIdentifier:animated:",
                    tab_bar_set_prominent_animated as usize,
                ),
            ],
        );
    }
}

fn register_traits_and_shapes() {
    let traits = runtime::class_named("UITraitCollection");
    if traits != 0 {
        class_methods(
            traits,
            &[
                (
                    "traitCollectionWithActiveAppearance:",
                    trait_with_active_appearance as usize,
                ),
                ("traitCollectionWithHDRHeadroomUsageLimit:", trait_with_int as usize),
                ("traitCollectionWithImageDynamicRange:", trait_with_int as usize),
                ("traitCollectionWithListEnvironment:", trait_with_int as usize),
                (
                    "traitCollectionWithResolvesNaturalAlignmentWithBaseWritingDirection:",
                    trait_with_int as usize,
                ),
                ("traitCollectionWithSceneCaptureState:", trait_with_int as usize),
                (
                    "traitCollectionWithSystemPrefersReducedResourceUsage:",
                    trait_with_int as usize,
                ),
                ("traitCollectionWithTabAccessoryEnvironment:", trait_with_int as usize),
                (
                    "traitCollectionWithToolbarItemPresentationSize:",
                    trait_with_int as usize,
                ),
                ("systemTraitsAffectingVerticalBarEdge", empty_array as usize),
            ],
        );
        methods(
            traits,
            &[
                ("activeAppearance", trait_active_appearance as usize),
                ("hdrHeadroomUsageLimit", trait_zero_int as usize),
                ("imageConfiguration", trait_image_configuration as usize),
                ("imageDynamicRange", trait_zero_int as usize),
                ("listEnvironment", trait_zero_int as usize),
                ("navigationTitleAlignment", trait_zero_int as usize),
                ("resolvesNaturalAlignmentWithBaseWritingDirection", return_true as usize),
                ("sceneCaptureState", trait_zero_int as usize),
                ("splitViewControllerLayoutEnvironment", trait_zero_int as usize),
                ("systemPrefersReducedResourceUsage", return_false as usize),
                ("toolbarItemPresentationSize", trait_zero_int as usize),
                ("verticalBarEdge", trait_zero_int as usize),
            ],
        );
    }

    let shape = runtime::class_named("UIShape");
    if shape != 0 {
        class_methods(
            shape,
            &[
                ("fixedRectShapeWithRect:", shape_fixed_rect as usize),
                ("fixedRectShapeWithRect:cornerRadius:", shape_fixed_rect_radius as usize),
                (
                    "fixedRectShapeWithRect:cornerRadius:cornerCurve:maskedCorners:",
                    shape_fixed_rect_full as usize,
                ),
                (
                    "rectShapeWithCornerRadius:cornerCurve:",
                    shape_rect_radius_curve as usize,
                ),
            ],
        );
    }
}

fn register_views_and_controllers() {
    let view = runtime::class_named("UIView");
    if view != 0 {
        class_methods(
            view,
            &[
                (
                    "animateWithSpringDuration:bounce:initialSpringVelocity:delay:options:animations:completion:",
                    view_animate_spring as usize,
                ),
                (
                    "userInterfaceLayoutDirectionForSemanticContentAttribute:relativeToLayoutDirection:",
                    view_layout_direction_relative as usize,
                ),
            ],
        );
        methods(
            view,
            &[
                (
                    "appliedContentSizeCategoryLimitsDescription",
                    view_size_limits_text as usize,
                ),
                ("edgeInsetsForLayoutRegion:", view_region_insets as usize),
                ("directionalEdgeInsetsForLayoutRegion:", view_region_insets as usize),
                ("layoutGuideForLayoutRegion:", view_region_guide as usize),
                ("reservedRegionsOfKind:", view_reserved_regions as usize),
                ("reservedRegionsOfKind:options:", view_reserved_regions_options as usize),
            ],
        );
    }

    let custom_action = runtime::class_named("UIAccessibilityCustomAction");
    if custom_action != 0 {
        methods(
            custom_action,
            &[
                (
                    "initWithAttributedName:target:selector:",
                    action_init_attributed_target as usize,
                ),
                (
                    "initWithAttributedName:actionHandler:",
                    action_init_attributed_handler as usize,
                ),
                (
                    "initWithAttributedName:image:target:selector:",
                    action_init_attributed_image_target as usize,
                ),
                (
                    "initWithAttributedName:image:actionHandler:",
                    action_init_attributed_image_handler as usize,
                ),
            ],
        );
    }

    let checker = runtime::class_named("UITextChecker");
    if checker != 0 {
        methods(
            checker,
            &[
                ("ignoreGrammarRange:inSentence:", noop as usize),
                (
                    "requestGrammarCheckingOfString:range:waitForAllResults:completionHandler:",
                    checker_request_grammar as usize,
                ),
            ],
        );
    }

    let pasteboard = runtime::class_named("UIPasteboard");
    if pasteboard != 0 {
        methods(
            pasteboard,
            &[
                (
                    "setItemProviders:localOnly:expirationDate:concealed:",
                    pasteboard_set_providers_concealed as usize,
                ),
                (
                    "setObjects:localOnly:expirationDate:concealed:",
                    pasteboard_set_objects_concealed as usize,
                ),
            ],
        );
    }
}

extern "C" fn noop(_this: Id, _: Sel) {}
extern "C" fn return_false(_this: Id, _: Sel) -> bool {
    false
}
extern "C" fn return_true(_this: Id, _: Sel) -> bool {
    true
}
extern "C" fn empty_array(_this: Id, _: Sel) -> Id {
    collections::array_from(&[])
}
extern "C" fn run_void_block(_this: Id, _: Sel, block: usize) {
    if block != 0 {
        unsafe { call_block(block) };
    }
}

extern "C" fn segmented_init_actions(this: Id, _: Sel, frame: Rect, actions: Id) -> Id {
    let selector = runtime::sel("initWithFrame:");
    let initialized = match runtime::imp_for(this, selector) {
        Some(implementation) => {
            let method: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(implementation) };
            method(this, selector, frame)
        }
        None => this,
    };
    for (index, action) in collections::array_items(actions).into_iter().enumerate() {
        segmented_insert_action(initialized, 0, action, index, false);
    }
    initialized
}

fn segment_actions_list(this: Id) -> Id {
    let stored = property_get(this, "uiSegmentActions").unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    let mutable = runtime::send(collections::array_from(&[]), "mutableCopy", &[]);
    property_set_object(this, "uiSegmentActions", mutable);
    counted::release(mutable);
    property_get(this, "uiSegmentActions").unwrap_or(0) as Id
}

extern "C" fn segmented_insert_action(this: Id, _: Sel, action: Id, index: usize, animated: bool) {
    let title = if action != 0 && runtime::responds(action, "title") {
        runtime::send(action, "title", &[])
    } else {
        string::hand_out("")
    };
    runtime::send(
        this,
        "insertSegmentWithTitle:atIndex:animated:",
        &[title, index, usize::from(animated)],
    );
    let list = segment_actions_list(this);
    let count = runtime::send(list, "count", &[]);
    if index <= count {
        runtime::send(list, "insertObject:atIndex:", &[action, index]);
    } else {
        runtime::send(list, "addObject:", &[action]);
    }
}

extern "C" fn segmented_set_action(this: Id, _: Sel, action: Id, index: usize) {
    let title = if action != 0 && runtime::responds(action, "title") {
        runtime::send(action, "title", &[])
    } else {
        string::hand_out("")
    };
    runtime::send(this, "setTitle:forSegmentAtIndex:", &[title, index]);
    let list = segment_actions_list(this);
    let count = runtime::send(list, "count", &[]);
    if index < count {
        runtime::send(list, "replaceObjectAtIndex:withObject:", &[index, action]);
    } else {
        runtime::send(list, "addObject:", &[action]);
    }
}

extern "C" fn segmented_action_at(this: Id, _: Sel, index: usize) -> Id {
    let items = collections::array_items(segment_actions_list(this));
    items.get(index).copied().unwrap_or(0)
}

extern "C" fn segmented_index_for_identifier(this: Id, _: Sel, identifier: Id) -> isize {
    let wanted = string::get(identifier);
    for (index, action) in collections::array_items(segment_actions_list(this))
        .into_iter()
        .enumerate()
    {
        if action != 0 && runtime::responds(action, "identifier") {
            let current = string::get(runtime::send(action, "identifier", &[]));
            if current == wanted {
                return index as isize;
            }
        }
    }
    -1
}

extern "C" fn spring_init_bounce(this: Id, _: Sel, duration: f64, bounce: f64) -> Id {
    let ratio = if bounce >= 0.0 {
        (1.0 - bounce).max(0.0)
    } else {
        1.0 / (1.0 + bounce).max(0.01)
    };
    property_set(this, "dampingRatio", ratio.to_bits());
    property_set(this, "uiSpringDuration", duration.to_bits());
    property_set(this, "uiSpringBounce", bounce.to_bits());
    this
}

extern "C" fn spring_init_bounce_velocity(this: Id, _: Sel, duration: f64, bounce: f64, velocity: Point) -> Id {
    spring_init_bounce(this, 0, duration, bounce);
    property_set(this, "velocityX", velocity.x.to_bits());
    property_set(this, "velocityY", velocity.y.to_bits());
    this
}

extern "C" fn scroll_bounces_horizontal(this: Id, _: Sel) -> bool {
    property_get(this, "uiScrollBouncesH").unwrap_or(1) != 0
}

extern "C" fn scroll_set_bounces_horizontal(this: Id, _: Sel, value: bool) {
    property_set(this, "uiScrollBouncesH", u64::from(value));
}

extern "C" fn scroll_bounces_vertical(this: Id, _: Sel) -> bool {
    property_get(this, "uiScrollBouncesV").unwrap_or(1) != 0
}

extern "C" fn scroll_set_bounces_vertical(this: Id, _: Sel, value: bool) {
    property_set(this, "uiScrollBouncesV", u64::from(value));
}

extern "C" fn scroll_transfers_horizontal(this: Id, _: Sel) -> bool {
    property_get(this, "uiScrollTransferH").unwrap_or(1) != 0
}

extern "C" fn scroll_set_transfers_horizontal(this: Id, _: Sel, value: bool) {
    property_set(this, "uiScrollTransferH", u64::from(value));
}

extern "C" fn scroll_transfers_vertical(this: Id, _: Sel) -> bool {
    property_get(this, "uiScrollTransferV").unwrap_or(1) != 0
}

extern "C" fn scroll_set_transfers_vertical(this: Id, _: Sel, value: bool) {
    property_set(this, "uiScrollTransferV", u64::from(value));
}

extern "C" fn scroll_alignment_point(this: Id, _: Sel) -> Point {
    let x = property_get(this, "uiScrollAlignX").map_or(0.0, f64::from_bits);
    let y = property_get(this, "uiScrollAlignY").map_or(0.0, f64::from_bits);
    Point { x, y }
}

extern "C" fn scroll_set_alignment_point(this: Id, _: Sel, point: Point) {
    property_set(this, "uiScrollAlignX", point.x.to_bits());
    property_set(this, "uiScrollAlignY", point.y.to_bits());
}

extern "C" fn scroll_with_indicators(_this: Id, _: Sel, block: usize) {
    if block != 0 {
        unsafe { call_block(block) };
    }
}

extern "C" fn tab_bar_init_tabs(this: Id, _: Sel, tabs: Id) -> Id {
    let initialized = runtime::send(this, "init", &[]);
    if tabs != 0 && runtime::responds(initialized, "setTabs:") {
        runtime::send(initialized, "setTabs:", &[tabs]);
    }
    initialized
}

extern "C" fn tab_bar_prominent(this: Id, _: Sel) -> Id {
    property_get(this, "uiTabBarProminent").unwrap_or(0) as Id
}

extern "C" fn tab_bar_set_prominent(this: Id, _: Sel, identifier: Id) {
    property_set_object(this, "uiTabBarProminent", identifier);
}

extern "C" fn tab_bar_set_prominent_animated(this: Id, _: Sel, identifier: Id, _animated: bool) {
    property_set_object(this, "uiTabBarProminent", identifier);
}

extern "C" fn trait_with_active_appearance(class: Class, _: Sel, value: isize) -> Id {
    let instance = runtime::send(runtime::alloc_instance(class), "init", &[]);
    property_set(instance, "uiTraitActiveAppearance", value as u64);
    counted::autorelease(instance)
}

extern "C" fn trait_with_int(class: Class, _: Sel, _value: isize) -> Id {
    counted::autorelease(runtime::send(runtime::alloc_instance(class), "init", &[]))
}

extern "C" fn trait_active_appearance(this: Id, _: Sel) -> isize {
    property_get(this, "uiTraitActiveAppearance").map_or(-1, |raw| raw as isize)
}

extern "C" fn trait_zero_int(_this: Id, _: Sel) -> isize {
    0
}

extern "C" fn trait_image_configuration(_this: Id, _: Sel) -> Id {
    let class = runtime::class_named("UIImageConfiguration");
    if class != 0 {
        counted::autorelease(runtime::send(runtime::alloc_instance(class), "init", &[]))
    } else {
        0
    }
}

extern "C" fn shape_fixed_rect(class: Class, _: Sel, _rect: Rect) -> Id {
    counted::autorelease(runtime::send(runtime::alloc_instance(class), "init", &[]))
}

extern "C" fn shape_fixed_rect_radius(class: Class, _: Sel, _rect: Rect, _radius: f64) -> Id {
    counted::autorelease(runtime::send(runtime::alloc_instance(class), "init", &[]))
}

extern "C" fn shape_fixed_rect_full(
    class: Class,
    _: Sel,
    _rect: Rect,
    _radius: f64,
    _curve: isize,
    _corners: usize,
) -> Id {
    counted::autorelease(runtime::send(runtime::alloc_instance(class), "init", &[]))
}

extern "C" fn shape_rect_radius_curve(class: Class, _: Sel, _radius: f64, _curve: isize) -> Id {
    counted::autorelease(runtime::send(runtime::alloc_instance(class), "init", &[]))
}

extern "C" fn view_animate_spring(
    _class: Class,
    _: Sel,
    _duration: f64,
    _bounce: f64,
    _velocity: f64,
    _delay: f64,
    _options: usize,
    animations: usize,
    completion: usize,
) {
    if animations != 0 {
        unsafe { call_block(animations) };
    }
    if completion != 0 {
        let invoke: extern "C" fn(usize, u8) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, 1);
    }
}

extern "C" fn view_layout_direction_relative(_class: Class, _: Sel, attribute: isize, relative: isize) -> isize {
    match attribute {
        3 => 0,
        4 => 1,
        _ => relative,
    }
}

extern "C" fn view_size_limits_text(_this: Id, _: Sel) -> Id {
    string::hand_out("")
}

extern "C" fn view_region_insets(this: Id, _: Sel, _region: Id) -> Insets {
    let selector = runtime::sel("safeAreaInsets");
    match runtime::imp_for(this, selector) {
        Some(implementation) => {
            let method: extern "C" fn(Id, Sel) -> Insets = unsafe { std::mem::transmute(implementation) };
            method(this, selector)
        }
        None => Insets::default(),
    }
}

extern "C" fn view_region_guide(this: Id, _: Sel, _region: Id) -> Id {
    runtime::send(this, "safeAreaLayoutGuide", &[])
}

extern "C" fn view_reserved_regions(_this: Id, _: Sel, _kind: Id) -> Id {
    collections::array_from(&[])
}

extern "C" fn view_reserved_regions_options(_this: Id, _: Sel, _kind: Id, _options: usize) -> Id {
    collections::array_from(&[])
}

extern "C" fn action_init_attributed_target(this: Id, _: Sel, attributed_name: Id, target: Id, selector: Sel) -> Id {
    let plain = runtime::send(attributed_name, "string", &[]);
    runtime::send(this, "initWithName:target:selector:", &[plain, target, selector])
}

extern "C" fn action_init_attributed_handler(this: Id, _: Sel, attributed_name: Id, handler: usize) -> Id {
    let plain = runtime::send(attributed_name, "string", &[]);
    runtime::send(this, "initWithName:actionHandler:", &[plain, handler])
}

extern "C" fn action_init_attributed_image_target(
    this: Id,
    _: Sel,
    attributed_name: Id,
    image: Id,
    target: Id,
    selector: Sel,
) -> Id {
    let plain = runtime::send(attributed_name, "string", &[]);
    runtime::send(
        this,
        "initWithName:image:target:selector:",
        &[plain, image, target, selector],
    )
}

extern "C" fn action_init_attributed_image_handler(
    this: Id,
    _: Sel,
    attributed_name: Id,
    image: Id,
    handler: usize,
) -> Id {
    let plain = runtime::send(attributed_name, "string", &[]);
    runtime::send(this, "initWithName:image:actionHandler:", &[plain, image, handler])
}

extern "C" fn checker_request_grammar(
    _this: Id,
    _: Sel,
    _text: Id,
    _range: Range,
    _wait: bool,
    completion: usize,
) -> isize {
    if completion != 0 {
        let invoke: extern "C" fn(usize, isize, Id, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, 0, collections::array_from(&[]), 0);
    }
    0
}

extern "C" fn pasteboard_set_providers_concealed(
    this: Id,
    _: Sel,
    providers: Id,
    local_only: bool,
    expiration: Id,
    _concealed: bool,
) {
    runtime::send(
        this,
        "setItemProviders:localOnly:expirationDate:",
        &[providers, usize::from(local_only), expiration],
    );
}

extern "C" fn pasteboard_set_objects_concealed(
    this: Id,
    _: Sel,
    objects: Id,
    local_only: bool,
    expiration: Id,
    _concealed: bool,
) {
    runtime::send(
        this,
        "setObjects:localOnly:expirationDate:",
        &[objects, usize::from(local_only), expiration],
    );
}
