//! Layout guides and margins: areas of a view that rules can count on.
//!
//! Used by `super::{register, places, solve, holding}` and `super::super::stack_view` (margins).
//! Uses `super::holding`, `super::super::helpers`, `crate::apple::core_data::collections`,
//! `crate::apple::{graphics::geometry, screens::views, shared}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `GuideKind`, `register`, a view's own guides, the frames of guides, margins,
//! and the guides games add.
//!
//! The safe area is the whole view: the phone app hides bars and cutouts.

use std::sync::atomic::{AtomicBool, Ordering};

use super::super::helpers::{class_is, get_float, get_id, set_float, Insets};
use super::holding::{self, layout_changed};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{invert, Rect};
use crate::apple::screens::{touch, typing, views};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};
use views::view_state;

const INSTANCE_SIZE: usize = 8;
/// `layoutMargins` of a new view, on every side.
const DEFAULT_MARGIN: f64 = 8.0;
/// Where a view of our own keeps the margins it has unless the program sets some: top, left, bottom, right.
const USUAL: [&str; 4] = [
    "usualMarginTop",
    "usualMarginLeft",
    "usualMarginBottom",
    "usualMarginRight",
];
const KIND: &str = "guideKind";
/// The guides every view has, made when they are asked for.
const OWN_GUIDES: [&str; 6] = [
    "safeAreaLayoutGuide",
    "keyboardLayoutGuide",
    "layoutMarginsGuide",
    "readableContentGuide",
    "contentLayoutGuide",
    "frameLayoutGuide",
];
/// Where the rules put a guide: the numbers found, then the frame on whole pixels.
const NUMBERS: [&str; 4] = ["guideLeft", "guideTop", "guideWide", "guideHigh"];
static KEYBOARD_GUIDES_USED: AtomicBool = AtomicBool::new(false);
const FRAME: [&str; 4] = ["guideFrame.x", "guideFrame.y", "guideFrame.w", "guideFrame.h"];

/// What a guide follows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum GuideKind {
    /// The rules of the game.
    Own,
    Whole,
    Margins,
    /// The edges of a controller's view that bars would cover: there are none, so no height.
    Top,
    Bottom,
    ScrollContent,
    ScrollFrame,
    Keyboard,
}

const KINDS: [GuideKind; 8] = [
    GuideKind::Own,
    GuideKind::Whole,
    GuideKind::Margins,
    GuideKind::Top,
    GuideKind::Bottom,
    GuideKind::ScrollContent,
    GuideKind::ScrollFrame,
    GuideKind::Keyboard,
];

/// Defines `UILayoutGuide` and gives views and controllers their guides and margins.
pub(super) fn register() {
    let guide = define_class("UILayoutGuide", "NSObject", INSTANCE_SIZE);
    stored_settings(guide, &[("identifier", Setting::Copied), ("owningView", Setting::Weak)]);
    methods(
        guide,
        &[
            ("layoutFrame", guide_frame as usize),
            // What `topLayoutGuide` and `bottomLayoutGuide` are asked for: the height of the bars.
            ("length", no_length as usize),
        ],
    );
    define_class("UITrackingLayoutGuide", "UILayoutGuide", INSTANCE_SIZE);
    define_class("UIKeyboardLayoutGuide", "UITrackingLayoutGuide", INSTANCE_SIZE);
    let view = runtime::class_named("UIView");
    methods(
        view,
        &[
            ("safeAreaLayoutGuide", safe_area_guide as usize),
            ("keyboardLayoutGuide", keyboard_guide as usize),
            ("layoutMarginsGuide", margins_guide as usize),
            ("readableContentGuide", readable_guide as usize),
            ("addLayoutGuide:", add_guide as usize),
            ("removeLayoutGuide:", remove_guide as usize),
            ("layoutGuides", guides as usize),
            ("safeAreaInsets", no_insets as usize),
            ("safeAreaInsetsDidChange", stubs::return_nothing as usize),
            ("layoutMargins", margins as usize),
            ("setLayoutMargins:", set_margins as usize),
            ("directionalLayoutMargins", margins as usize),
            ("setDirectionalLayoutMargins:", set_margins as usize),
            ("layoutMarginsDidChange", stubs::return_nothing as usize),
        ],
    );
    stored_settings(
        view,
        &[
            ("insetsLayoutMarginsFromSafeArea", Setting::Flag(true)),
            ("preservesSuperviewLayoutMargins", Setting::Flag(false)),
        ],
    );
    methods(
        runtime::class_named("UIScrollView"),
        &[
            ("contentLayoutGuide", scroll_content_guide as usize),
            ("frameLayoutGuide", scroll_frame_guide as usize),
        ],
    );
    methods(
        runtime::class_named("UIViewController"),
        &[
            ("topLayoutGuide", top_guide as usize),
            ("bottomLayoutGuide", bottom_guide as usize),
        ],
    );
}

pub(super) fn kind(guide: Id) -> GuideKind {
    let number = property_get(guide, KIND).unwrap_or(0) as usize;
    KINDS.get(number).copied().unwrap_or(GuideKind::Own)
}

// ----- A view's own guides -----

/// The guide of `owner` that is made once for each `key` and stands in `view`.
fn guide_of(owner: Id, view: Id, key: &'static str, kind: GuideKind) -> Id {
    if owner != view && matches!(kind, GuideKind::Top | GuideKind::Bottom) {
        let archived = get_id(view, key);
        if archived != 0 {
            return archived;
        }
    }
    if let Some(guide) = property_get(owner, key) {
        // A controller may have got another view since.
        if get_id(guide as Id, "owningView") != view {
            runtime::send(guide as Id, "setOwningView:", &[view]);
        }
        return guide as Id;
    }
    let class = match kind {
        GuideKind::Keyboard => "UIKeyboardLayoutGuide",
        GuideKind::Top | GuideKind::Bottom => "_UILayoutGuide",
        _ => "UILayoutGuide",
    };
    let guide = runtime::alloc_instance(runtime::class_named(class));
    adopt_guide(owner, view, key, guide, kind);
    guide
}

fn adopt_guide(owner: Id, view: Id, key: &'static str, guide: Id, kind: GuideKind) {
    runtime::send(guide, "setOwningView:", &[view]);
    let number = KINDS.iter().position(|&known| known == kind).unwrap_or(0);
    property_set(guide, KIND, number as u64);
    property_set_object(owner, key, guide);
}

extern "C" fn safe_area_guide(this: Id, _: Sel) -> Id {
    guide_of(this, this, "safeAreaLayoutGuide", GuideKind::Whole)
}

extern "C" fn keyboard_guide(this: Id, _: Sel) -> Id {
    KEYBOARD_GUIDES_USED.store(true, Ordering::Relaxed);
    guide_of(this, this, "keyboardLayoutGuide", GuideKind::Keyboard)
}

/// Constraints can reference the keyboard guide from any visible window.
pub(in crate::apple::screens) fn keyboard_layout_changed(window: Id) {
    if KEYBOARD_GUIDES_USED.load(Ordering::Relaxed) {
        for root in std::iter::once(window)
            .chain(views::drawn_windows())
            .filter(|&root| root != 0)
        {
            layout_changed(root);
        }
    }
}

pub(super) fn keyboard_overlap(view: Id, bounds: Rect) -> Rect {
    if views::window_of(view) != 0 {
        if let Some(back) = typing::shown_frame().and_then(|frame| {
            invert(touch::view_to_screen(view)).map(|transform| views::convert_rect(transform, frame))
        }) {
            let x = bounds.origin.x.max(back.origin.x);
            let y = bounds.origin.y.max(back.origin.y);
            let right = (bounds.origin.x + bounds.size.width).min(back.origin.x + back.size.width);
            let bottom = (bounds.origin.y + bounds.size.height).min(back.origin.y + back.size.height);
            if right > x && bottom > y {
                return Rect::new(x, y, right - x, bottom - y);
            }
        }
    }
    Rect::new(
        bounds.origin.x,
        bounds.origin.y + bounds.size.height,
        bounds.size.width,
        0.0,
    )
}

extern "C" fn margins_guide(this: Id, _: Sel) -> Id {
    guide_of(this, this, "layoutMarginsGuide", GuideKind::Margins)
}

extern "C" fn readable_guide(this: Id, _: Sel) -> Id {
    guide_of(this, this, "readableContentGuide", GuideKind::Margins)
}

extern "C" fn scroll_content_guide(this: Id, _: Sel) -> Id {
    guide_of(this, this, "contentLayoutGuide", GuideKind::ScrollContent)
}

extern "C" fn scroll_frame_guide(this: Id, _: Sel) -> Id {
    guide_of(this, this, "frameLayoutGuide", GuideKind::ScrollFrame)
}

extern "C" fn top_guide(this: Id, _: Sel) -> Id {
    let view = runtime::send(this, "view", &[]);
    guide_of(this, view, "topLayoutGuide", GuideKind::Top)
}

extern "C" fn bottom_guide(this: Id, _: Sel) -> Id {
    let view = runtime::send(this, "view", &[]);
    guide_of(this, view, "bottomLayoutGuide", GuideKind::Bottom)
}

/// Leaves the guides of `view` without one, as it ends.
pub(super) fn forget_owner(view: Id) {
    let own = OWN_GUIDES.iter().map(|&key| get_id(view, key));
    let added = property_get(view, "layoutGuides").map_or(Vec::new(), |list| collections::array_items(list as Id));
    for guide in own.chain(added).filter(|&guide| guide != 0) {
        runtime::send(guide, "setOwningView:", &[0]);
    }
}

// ----- Frames -----

pub(in crate::apple::screens) fn bounds_of(view: Id) -> Rect {
    let selector = runtime::sel("bounds");
    match runtime::imp_for(view, selector) {
        Some(implementation) => {
            let bounds: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(implementation) };
            bounds(view, selector)
        }
        None => Rect::default(),
    }
}

/// The numbers the rules gave a guide last time: left, top, width, height.
pub(super) fn own_numbers(guide: Id) -> [f64; 4] {
    NUMBERS.map(|key| get_float(guide, key, 0.0))
}

pub(super) fn set_own_place(guide: Id, numbers: [f64; 4], frame: Rect) {
    let frame = [frame.origin.x, frame.origin.y, frame.size.width, frame.size.height];
    for (key, value) in NUMBERS.into_iter().zip(numbers).chain(FRAME.into_iter().zip(frame)) {
        set_float(guide, key, value);
    }
}

extern "C" fn guide_frame(this: Id, _: Sel) -> Rect {
    let view = get_id(this, "owningView");
    if view == 0 {
        return Rect::default();
    }
    super::passes::refresh(view);
    let bounds = bounds_of(view);
    match kind(this) {
        GuideKind::Own => {
            let [x, y, width, height] = FRAME.map(|key| get_float(this, key, 0.0));
            Rect::new(x, y, width, height)
        }
        GuideKind::Whole | GuideKind::ScrollFrame => bounds,
        GuideKind::Keyboard => keyboard_overlap(view, bounds),
        GuideKind::Margins => {
            let edges = margins_of(view);
            Rect::new(
                bounds.origin.x + edges.left,
                bounds.origin.y + edges.top,
                (bounds.size.width - edges.left - edges.right).max(0.0),
                (bounds.size.height - edges.top - edges.bottom).max(0.0),
            )
        }
        GuideKind::Top => Rect::new(bounds.origin.x, bounds.origin.y, bounds.size.width, 0.0),
        GuideKind::Bottom => Rect::new(
            bounds.origin.x,
            bounds.origin.y + bounds.size.height,
            bounds.size.width,
            0.0,
        ),
        GuideKind::ScrollContent => {
            let (width, height) = (
                get_float(view, "contentSize.w", 0.0),
                get_float(view, "contentSize.h", 0.0),
            );
            Rect::new(0.0, 0.0, width, height)
        }
    }
}

extern "C" fn no_length(_this: Id, _: Sel) -> f64 {
    0.0
}

extern "C" fn no_insets(_this: Id, _: Sel) -> Insets {
    Insets::default()
}

// ----- Margins -----

/// The room `view` keeps free at its edges. A stack view starts without any.
pub(in crate::apple::screens) fn margins_of(view: Id) -> Insets {
    let usual = match property_get(view, USUAL[0]) {
        Some(_) => USUAL.map(|name| get_float(view, name, 0.0)),
        None if class_is(view, "UIStackView") => [0.0; 4],
        None => [DEFAULT_MARGIN; 4],
    };
    Insets {
        top: get_float(view, "marginTop", usual[0]),
        left: get_float(view, "marginLeft", usual[1]),
        bottom: get_float(view, "marginBottom", usual[2]),
        right: get_float(view, "marginRight", usual[3]),
    }
}

/// Whether a view of our own has margins that depend on its place.
pub(in crate::apple::screens) fn has_usual_margins(view: Id) -> bool {
    property_get(view, USUAL[0]).is_some()
}

/// Whether the program chose the margins of a view.
pub(in crate::apple::screens) fn has_own_margins(view: Id) -> bool {
    property_get(view, "marginLeft").is_some()
}

/// Gives a view the margins it has as long as the program sets none.
pub(in crate::apple::screens) fn set_usual_margins(view: Id, margins: Insets) {
    let old = margins_of(view);
    let values = [margins.top, margins.left, margins.bottom, margins.right];
    for (name, value) in USUAL.iter().zip(values) {
        set_float(view, name, value);
    }
    if margins_of(view) != old {
        margins_changed(view);
    }
}

extern "C" fn margins(this: Id, _: Sel) -> Insets {
    margins_of(this)
}

extern "C" fn set_margins(this: Id, _: Sel, value: Insets) {
    if margins_of(this) == value {
        return;
    }
    set_float(this, "marginTop", value.top);
    set_float(this, "marginLeft", value.left);
    set_float(this, "marginBottom", value.bottom);
    set_float(this, "marginRight", value.right);
    margins_changed(this);
}

fn margins_changed(view: Id) {
    if holding::in_use() {
        layout_changed(view);
    }
    runtime::send(view, "layoutMarginsDidChange", &[]);
    runtime::send(view, "setNeedsLayout", &[]);
}

// ----- Guides games add -----

extern "C" fn guides(this: Id, _: Sel) -> Id {
    match property_get(this, "layoutGuides") {
        Some(list) if list != 0 => list as Id,
        _ => collections::array_from(&[]),
    }
}

fn change_guides(view: Id, change: impl FnOnce(&mut Vec<Id>)) {
    let mut list = collections::array_items(guides(view, 0));
    change(&mut list);
    property_set_object(view, "layoutGuides", collections::array_from(&list));
}

/// Adds a guide. One out of a screen file that stands for the safe area becomes the view's own.
pub(super) extern "C" fn add_guide(this: Id, _: Sel, guide: Id) {
    if guide == 0 {
        return;
    }
    let name = super::super::helpers::text_of(get_id(guide, "identifier"));
    match name.as_str() {
        "UIViewSafeAreaLayoutGuide" => adopt_guide(this, this, "safeAreaLayoutGuide", guide, GuideKind::Whole),
        "UIViewLayoutMarginsGuide" => adopt_guide(this, this, "layoutMarginsGuide", guide, GuideKind::Margins),
        "_UIViewControllerTop" => adopt_guide(this, this, "topLayoutGuide", guide, GuideKind::Top),
        "_UIViewControllerBottom" => adopt_guide(this, this, "bottomLayoutGuide", guide, GuideKind::Bottom),
        _ => {
            let before = get_id(guide, "owningView");
            if before != 0 && before != this {
                remove_guide(before, 0, guide);
            }
            runtime::send(guide, "setOwningView:", &[this]);
            change_guides(this, |list| {
                if !list.contains(&guide) {
                    list.push(guide);
                }
            });
        }
    }
}

extern "C" fn remove_guide(this: Id, _: Sel, guide: Id) {
    if guide == 0 || get_id(guide, "owningView") != this {
        return;
    }
    let about_guide = |rule: Id| {
        let (first, second) = super::rules::items(rule);
        first == guide || second == guide
    };
    for around in holding::line_of(this) {
        for rule in view_state(around).automatic.rules.clone() {
            if about_guide(rule) {
                holding::deactivate(rule);
            }
        }
    }
    change_guides(this, |list| list.retain(|&known| known != guide));
    runtime::send(guide, "setOwningView:", &[0]);
}
