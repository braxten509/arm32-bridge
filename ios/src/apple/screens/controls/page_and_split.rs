//! `UIPageViewController` and `UISplitViewController` container view controllers.
//!
//! Used by `super::register` during UIKit control setup to host page and master/detail child view
//! controllers inside standard `UIViewController` container views.
//!
//! Uses `super::helpers`, `core_data::collections`, `graphics::geometry`, `screens::views`,
//! `shared::{object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: split-width constants, `register`, generated properties,
//! `UIPageViewController` handlers, and `UISplitViewController` handlers.

use super::helpers::{call_block_later, frame_of, get_id, set_frame, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::views::{load_default_view, view_state};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const SPLIT_MASTER_WIDTH: f64 = 320.0;
const SPLIT_SIDE_BY_SIDE_MIN_WIDTH: f64 = 600.0;

/// Registers `UIPageViewController` and `UISplitViewController`.
pub(super) fn register() {
    let page = define_class("UIPageViewController", "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(
        page,
        &[
            (
                "initWithTransitionStyle:navigationOrientation:options:",
                page_init as usize,
            ),
            ("loadView", page_load_view as usize),
            ("viewWillLayoutSubviews", page_will_layout as usize),
            ("delegate", page_delegate as usize),
            ("setDelegate:", page_set_delegate as usize),
            ("dataSource", page_data_source as usize),
            ("setDataSource:", page_set_data_source as usize),
            ("transitionStyle", page_transition_style as usize),
            ("navigationOrientation", page_orientation as usize),
            ("spineLocation", page_spine as usize),
            ("isDoubleSided", page_double_sided as usize),
            ("setDoubleSided:", page_set_double_sided as usize),
            ("viewControllers", page_view_controllers as usize),
            (
                "setViewControllers:direction:animated:completion:",
                page_set_view_controllers as usize,
            ),
            ("gestureRecognizers", page_gestures as usize),
        ],
    );
    let _ = (
        page_set_transition_unused,
        page_set_orientation_unused,
        page_set_spine_unused,
    );

    let split = define_class("UISplitViewController", "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(
        split,
        &[
            ("loadView", split_load_view as usize),
            ("viewWillLayoutSubviews", split_will_layout as usize),
            ("viewControllers", split_view_controllers as usize),
            ("setViewControllers:", split_set_view_controllers as usize),
            ("delegate", split_delegate as usize),
            ("setDelegate:", split_set_delegate as usize),
            ("presentsWithGesture", split_presents as usize),
            ("setPresentsWithGesture:", split_set_presents as usize),
        ],
    );
}

define_property!(page_delegate, page_set_delegate, "delegate", assign, 0);
define_property!(page_data_source, page_set_data_source, "dataSource", assign, 0);
define_property!(
    page_transition_style,
    page_set_transition_unused,
    "transitionStyle",
    isize,
    0
);
define_property!(
    page_orientation,
    page_set_orientation_unused,
    "navigationOrientation",
    isize,
    0
);
define_property!(page_spine, page_set_spine_unused, "spineLocation", isize, 0);
define_property!(page_double_sided, page_set_double_sided, "doubleSided", bool, false);
define_property!(split_delegate, split_set_delegate, "delegate", assign, 0);
define_property!(split_presents, split_set_presents, "presentsWithGesture", bool, true);

extern "C" fn page_init(this: Id, _: Sel, style: isize, orientation: isize, _options: Id) -> Id {
    property_set(this, "transitionStyle", style as u64);
    property_set(this, "navigationOrientation", orientation as u64);
    this
}

fn page_sync(this: Id) {
    let container = get_id(this, "view");
    if container == 0 {
        return;
    }
    let old = get_id(this, "hostedView");
    let first = collections::array_items(get_id(this, "viewControllers"))
        .into_iter()
        .next()
        .unwrap_or(0);
    let next = if first != 0 {
        runtime::send(first, "view", &[])
    } else {
        0
    };
    if old != 0 && old != next && view_state(old).superview == container {
        runtime::send(old, "removeFromSuperview", &[]);
    }
    property_set(this, "hostedView", next as u64);
    if next != 0 {
        let size = frame_of(container).size;
        set_frame(next, Rect::new(0.0, 0.0, size.width, size.height));
        if view_state(next).superview != container {
            runtime::send(container, "addSubview:", &[next]);
        }
    }
}

extern "C" fn page_load_view(this: Id, _: Sel) {
    load_default_view(this);
    page_sync(this);
}

extern "C" fn page_will_layout(this: Id, _: Sel) {
    page_sync(this);
}

extern "C" fn page_view_controllers(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&collections::array_items(get_id(this, "viewControllers")))
}

extern "C" fn page_set_view_controllers(
    this: Id,
    _: Sel,
    list: Id,
    _direction: isize,
    _animated: u8,
    completion: usize,
) {
    let items = collections::array_items(list);
    property_set_object(this, "viewControllers", collections::array_from(&items));
    page_sync(this);
    call_block_later(completion, [1, 0, 0]);
}

extern "C" fn page_gestures(_this: Id, _: Sel) -> Id {
    collections::array_from(&[])
}

fn split_sync(this: Id) {
    let container = get_id(this, "view");
    if container == 0 {
        return;
    }
    let list = collections::array_items(get_id(this, "viewControllers"));
    let size = frame_of(container).size;
    for child in view_state(container).subviews.clone() {
        runtime::send(child, "removeFromSuperview", &[]);
    }
    if list.len() >= 2 && size.width >= SPLIT_SIDE_BY_SIDE_MIN_WIDTH {
        let master = runtime::send(list[0], "view", &[]);
        let detail = runtime::send(list[1], "view", &[]);
        let master_width = SPLIT_MASTER_WIDTH.min(size.width * 0.4);
        set_frame(master, Rect::new(0.0, 0.0, master_width, size.height));
        set_frame(
            detail,
            Rect::new(master_width, 0.0, size.width - master_width, size.height),
        );
        runtime::send(container, "addSubview:", &[master]);
        runtime::send(container, "addSubview:", &[detail]);
    } else if let Some(&primary) = list.last() {
        let view = runtime::send(primary, "view", &[]);
        set_frame(view, Rect::new(0.0, 0.0, size.width, size.height));
        runtime::send(container, "addSubview:", &[view]);
    }
}

extern "C" fn split_load_view(this: Id, _: Sel) {
    load_default_view(this);
    split_sync(this);
}

extern "C" fn split_will_layout(this: Id, _: Sel) {
    split_sync(this);
}

extern "C" fn split_view_controllers(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&collections::array_items(get_id(this, "viewControllers")))
}

extern "C" fn split_set_view_controllers(this: Id, _: Sel, list: Id) {
    let items = collections::array_items(list);
    for &controller in &items {
        property_set(controller, "splitViewController", this as u64);
    }
    property_set_object(this, "viewControllers", collections::array_from(&items));
    split_sync(this);
}
