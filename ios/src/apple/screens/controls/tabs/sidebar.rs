//! `UITabBarControllerSidebar`, `UITabSidebarItem` and its request: the sidebar a wide screen shows.
//!
//! Used by `super` and `super::controller`. Uses `super::{model, sidebar_rows}`, `controls::helpers`,
//! `shared::{counted, described, object, properties}` and `apple_objects::runtime`.
//!
//! The sidebar object keeps the app's settings and the panel it draws; `sidebar_rows` draws what is in it.
//!
//! Main parts, in order: `register`, the sidebar's settings, its items, and layout.

use super::{controller, sidebar_rows};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::helpers::{
    frame_of, get_flag, get_id, new_object, new_view_named, set_frame, tell,
};
use crate::apple::screens::traits::{shade_color, Shade};
use crate::apple::screens::views::view_state;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) const WIDTH: f64 = 320.0;
/// `UITabBarControllerSidebarLayoutOverlap`.
const OVERLAP: u64 = 1;
const TOUCH_UP_INSIDE: usize = 1 << 6;
const PANEL_RGBA: Shade = ([0.95, 0.95, 0.97, 0.98], [0.11, 0.11, 0.12, 0.98]);

const ITEMS: &[Described] = &[
    Described {
        name: "UITabSidebarItemRequest",
        ..BARE
    },
    Described {
        name: "UITabSidebarItem",
        properties: &[
            ("contentConfiguration", Copied),
            ("backgroundConfiguration", Copied),
            ("accessories", Strong),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(ITEMS);
    methods(
        runtime::class_named("UITabSidebarItemRequest"),
        &[("tab", request_tab as usize), ("action", request_action as usize)],
    );
    methods(
        runtime::class_named("UITabSidebarItem"),
        &[
            ("initWithRequest:", item_init as usize),
            ("tab", request_tab as usize),
            ("action", request_action as usize),
            ("contentConfiguration", item_content as usize),
            ("defaultContentConfiguration", default_content as usize),
            ("backgroundConfiguration", item_background as usize),
            ("defaultBackgroundConfiguration", default_background as usize),
            ("configurationState", item_state as usize),
        ],
    );
    let class = define_class("UITabBarControllerSidebar", "NSObject", 8);
    methods(
        class,
        &[
            ("isHidden", hidden as usize),
            ("setHidden:", set_hidden as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("preferredLayout", layout_kind as usize),
            ("setPreferredLayout:", set_layout_kind as usize),
            ("headerContentConfiguration", header_content as usize),
            ("setHeaderContentConfiguration:", set_header_content as usize),
            ("footerContentConfiguration", footer_content as usize),
            ("setFooterContentConfiguration:", set_footer_content as usize),
            ("headerView", header_view as usize),
            ("setHeaderView:", set_header_view as usize),
            ("footerView", footer_view as usize),
            ("setFooterView:", set_footer_view as usize),
            ("bottomBarView", bottom_view as usize),
            ("setBottomBarView:", set_bottom_view as usize),
            ("navigationOverflowItems", overflow as usize),
            ("setNavigationOverflowItems:", set_overflow as usize),
            ("reconfigureItemForTab:", reconfigure as usize),
            ("gamebridgeRowTapped:", sidebar_rows::row_tapped as usize),
            ("gamebridgeHideSidebar:", hide_tapped as usize),
            ("gamebridgeShowSidebar:", show_tapped as usize),
            ("gamebridgeEditSidebar:", sidebar_rows::edit_tapped as usize),
            ("gamebridgeToggleTab:", sidebar_rows::toggle_tapped as usize),
            ("gamebridgeMoveTabUp:", sidebar_rows::up_tapped as usize),
            ("gamebridgeMoveTabDown:", sidebar_rows::down_tapped as usize),
        ],
    );
}

// ----- The sidebar -----

/// The controller's sidebar, made when first asked for.
pub(super) fn of(controller: Id) -> Id {
    let known = get_id(controller, "sidebar");
    if known != 0 {
        return known;
    }
    let made = new_object("UITabBarControllerSidebar");
    property_set(made, "owner", controller as u64);
    property_set_object(controller, "sidebar", made);
    counted::release(made);
    made
}

pub(super) fn is_hidden(controller: Id) -> bool {
    let known = get_id(controller, "sidebar");
    known != 0 && get_flag(known, "hidden", false)
}

/// Draws the sidebar again after one of its settings changed.
fn changed(this: Id) {
    let owner = get_id(this, "owner");
    if owner != 0 {
        controller::refresh(owner);
    }
}

extern "C" fn hidden(this: Id, _: Sel) -> bool {
    get_flag(this, "hidden", false)
}

/// Tells the delegate first, with an animator it may add its own movements to.
extern "C" fn set_hidden(this: Id, _: Sel, value: bool) {
    if get_flag(this, "hidden", false) == value {
        return;
    }
    let owner = get_id(this, "owner");
    let animator = runtime::send(runtime::class_named("UIViewPropertyAnimator"), "alloc", &[]);
    let animator = runtime::send(animator, "init", &[]);
    property_set(this, "hidden", value.into());
    tell(
        get_id(owner, "delegate"),
        "tabBarController:sidebarVisibilityWillChange:animator:",
        &[owner, this, animator],
    );
    changed(this);
    runtime::send(animator, "startAnimation", &[]);
    counted::autorelease(animator);
}

extern "C" fn hide_tapped(this: Id, selector: Sel, _sender: Id) {
    set_hidden(this, selector, true);
}

extern "C" fn show_tapped(this: Id, selector: Sel, _sender: Id) {
    set_hidden(this, selector, false);
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "delegate", delegate as u64);
    changed(this);
}

extern "C" fn layout_kind(this: Id, _: Sel) -> isize {
    property_get(this, "preferredLayout").unwrap_or(0) as isize
}

extern "C" fn set_layout_kind(this: Id, _: Sel, kind: isize) {
    property_set(this, "preferredLayout", kind as u64);
    changed(this);
}

/// Generates the getter and setter of an object the sidebar shows.
macro_rules! shown {
    ($get:ident, $set:ident, $key:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> Id {
            get_id(this, $key)
        }
        extern "C" fn $set(this: Id, _: Sel, value: Id) {
            property_set_object(this, $key, value);
            changed(this);
        }
    };
}

shown!(header_content, set_header_content, "headerContentConfiguration");
shown!(footer_content, set_footer_content, "footerContentConfiguration");
shown!(header_view, set_header_view, "headerView");
shown!(footer_view, set_footer_view, "footerView");
shown!(bottom_view, set_bottom_view, "bottomBarView");
shown!(overflow, set_overflow, "navigationOverflowItems");

/// Every drawing asks for the items anew, so drawing again is reconfiguring.
extern "C" fn reconfigure(this: Id, _: Sel, _tab: Id) {
    changed(this);
}

// ----- Items -----

extern "C" fn request_tab(this: Id, _: Sel) -> Id {
    get_id(this, "tab")
}

extern "C" fn request_action(this: Id, _: Sel) -> Id {
    get_id(this, "action")
}

extern "C" fn item_init(this: Id, _: Sel, request: Id) -> Id {
    property_set_object(this, "tab", get_id(request, "tab"));
    property_set_object(this, "action", get_id(request, "action"));
    this
}

/// A list cell's look with the title and picture of the item's tab or action.
extern "C" fn default_content(this: Id, _: Sel) -> Id {
    let class = runtime::class_named("UIListContentConfiguration");
    let content = runtime::send(class, "sidebarCellConfiguration", &[]);
    let source = match get_id(this, "tab") {
        0 => get_id(this, "action"),
        tab => tab,
    };
    if source != 0 {
        runtime::send(content, "setText:", &[runtime::send(source, "title", &[])]);
        runtime::send(content, "setImage:", &[runtime::send(source, "image", &[])]);
        if runtime::responds(source, "subtitle") {
            runtime::send(content, "setSecondaryText:", &[runtime::send(source, "subtitle", &[])]);
        }
    }
    content
}

pub(super) extern "C" fn item_content(this: Id, selector: Sel) -> Id {
    match get_id(this, "contentConfiguration") {
        0 => default_content(this, selector),
        own => own,
    }
}

extern "C" fn default_background(_this: Id, _: Sel) -> Id {
    let class = runtime::class_named("UIBackgroundConfiguration");
    runtime::send(class, "listSidebarCellConfiguration", &[])
}

extern "C" fn item_background(this: Id, selector: Sel) -> Id {
    match get_id(this, "backgroundConfiguration") {
        0 => default_background(this, selector),
        own => own,
    }
}

extern "C" fn item_state(this: Id, _: Sel) -> Id {
    let traits = runtime::send(runtime::class_named("UITraitCollection"), "currentTraitCollection", &[]);
    let state = runtime::send(runtime::class_named("UICellConfigurationState"), "alloc", &[]);
    let state = runtime::send(state, "initWithTraitCollection:", &[traits]);
    let selected = get_flag(this, "selected", false);
    runtime::send(state, "setSelected:", &[usize::from(selected)]);
    counted::autorelease(state)
}

// ----- Layout -----

/// The button that brings a hidden sidebar back.
fn show_button(sidebar: Id, container: Id, wanted: bool) {
    let mut button = get_id(sidebar, "showButton");
    if !wanted {
        if button != 0 {
            runtime::send(button, "removeFromSuperview", &[]);
        }
        return;
    }
    if button == 0 {
        button = new_view_named("UIButton", Rect::new(12.0, 6.0, 36.0, 36.0));
        let name = crate::apple::core_data::string::hand_out("line.3.horizontal");
        let picture = runtime::send(runtime::class_named("UIImage"), "systemImageNamed:", &[name]);
        runtime::send(button, "setImage:forState:", &[picture, 0]);
        let action = [sidebar, runtime::sel("gamebridgeShowSidebar:"), TOUCH_UP_INSIDE];
        runtime::send(button, "addTarget:action:forControlEvents:", &action);
        property_set_object(sidebar, "showButton", button);
        counted::release(button);
    }
    runtime::send(container, "addSubview:", &[button]);
}

/// Shows or takes away the panel; says how far it pushes the content over.
pub(super) fn lay_out(owner: Id, container: Id, shown: bool) -> f64 {
    let wanted = controller::wants_sidebar(owner);
    let mut sidebar = get_id(owner, "sidebar");
    if sidebar == 0 {
        if !wanted {
            return 0.0;
        }
        sidebar = of(owner);
    }
    show_button(sidebar, container, wanted && !shown);
    let mut panel = get_id(sidebar, "panel");
    if !shown {
        if panel != 0 {
            runtime::send(panel, "removeFromSuperview", &[]);
        }
        return 0.0;
    }
    if panel == 0 {
        panel = new_view_named("UIView", Rect::default());
        runtime::send(panel, "setBackgroundColor:", &[shade_color(PANEL_RGBA)]);
        property_set_object(sidebar, "panel", panel);
        counted::release(panel);
    }
    let height = frame_of(container).size.height;
    set_frame(panel, Rect::new(0.0, 0.0, WIDTH, height));
    if view_state(panel).superview != container {
        runtime::send(container, "addSubview:", &[panel]);
    } else {
        runtime::send(container, "bringSubviewToFront:", &[panel]);
    }
    sidebar_rows::draw(sidebar, owner, panel);
    match property_get(sidebar, "preferredLayout") {
        Some(OVERLAP) => 0.0,
        _ => WIDTH,
    }
}

/// An item for a tab or an action: the delegate's, or one of the usual kind.
pub(super) fn item_for(sidebar: Id, owner: Id, key: &'static str, value: Id) -> Id {
    let request = new_object("UITabSidebarItemRequest");
    property_set_object(request, key, value);
    let listener = get_id(sidebar, "delegate");
    let asked = "tabBarController:sidebar:itemForRequest:";
    let mut item = tell(listener, asked, &[owner, sidebar, request]).unwrap_or(0);
    if item == 0 {
        let made = runtime::send(runtime::class_named("UITabSidebarItem"), "alloc", &[]);
        item = counted::autorelease(runtime::send(made, "initWithRequest:", &[request]));
    }
    counted::release(request);
    tell(
        listener,
        "tabBarController:sidebar:updateItem:",
        &[owner, sidebar, item],
    );
    item
}

/// The items the panel shows now, in row order.
pub(super) fn keep_rows(sidebar: Id, rows: &[Id]) {
    let array = collections::array_from(rows);
    property_set_object(sidebar, "rows", array);
    counted::release(array);
}
