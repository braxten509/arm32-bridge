//! `UICollectionReusableView` and `UICollectionViewCell`: what a collection view shows its items with.
//!
//! Used by `super::register`, `super::choosing` and `super::compositional`. Uses `super::{attributes, calls, state,
//! showing}`, `controls::{helpers, tables, auto_layout}`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, a view to use again, the size it would like, and a cell's parts.

use super::attributes;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::controls::helpers::{
    frame_of, get_flag, get_id, new_view_named, set_frame, super_init_frame, view_class,
};
use crate::apple::screens::controls::{configurations, tables};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

const CONTENT: &str = "contentView";
const BACKGROUND: &str = "backgroundView";
const CHOSEN_BACKGROUND: &str = "selectedBackgroundView";
/// Low enough that a view's own wishes win, high enough to lean to the size given.
const LEANING: f32 = 50.0;
const REQUIRED: f32 = 1000.0;

pub(super) fn register() {
    let reusable = view_class("UICollectionReusableView", "UIView");
    methods(
        reusable,
        &[
            ("initWithFrame:", init_with_frame as usize),
            ("reuseIdentifier", tables::reuse_identifier_getter()),
            ("prepareForReuse", stubs::return_nothing as usize),
            ("applyLayoutAttributes:", stubs::return_nothing as usize),
            ("preferredLayoutAttributesFittingAttributes:", preferred as usize),
            ("willTransitionFromLayout:toLayout:", stubs::return_nothing as usize),
            ("didTransitionFromLayout:toLayout:", stubs::return_nothing as usize),
        ],
    );
    let cell = view_class("UICollectionViewCell", "UICollectionReusableView");
    methods(
        cell,
        &[
            ("contentView", content as usize),
            ("backgroundView", background as usize),
            ("setBackgroundView:", set_background as usize),
            ("selectedBackgroundView", chosen_background as usize),
            ("setSelectedBackgroundView:", set_chosen_background as usize),
            ("isSelected", is_selected as usize),
            ("setSelected:", set_selected as usize),
            ("isHighlighted", is_highlighted as usize),
            ("setHighlighted:", set_highlighted as usize),
            ("layoutSubviews", lay_out as usize),
            ("dragStateDidChange:", stubs::return_nothing as usize),
        ],
    );
}

// ----- A view to use again -----

extern "C" fn init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIView", frame)
}

// ----- The size it would like -----

/// What a cell's content view needs, or the view itself, where the layout leaves the size to it.
extern "C" fn preferred(this: Id, _: Sel, given: Id) -> Id {
    let free = match attributes::free(given) {
        // Only a game's own layout asks without saying which side is free.
        (false, false) => (true, true),
        free => free,
    };
    let size: Size = ask(given, "size");
    configurations::update_if_needed(this);
    let content = if runtime::responds(this, "contentView") {
        runtime::send(this, "contentView", &[])
    } else {
        this
    };
    let Some(wanted) = fitting(this, content, size, free) else {
        return given;
    };
    let result = Size {
        width: if free.0 { wanted.width } else { size.width },
        height: if free.1 { wanted.height } else { size.height },
    };
    if result == size {
        return given;
    }
    let copy = attributes::copied(given, None, false);
    crate::apple::graphics::layers::send_struct(copy, "setSize:", result);
    copy
}

/// The smallest size at which everything in the view fits; nothing if nothing in it says how large it is.
fn fitting(this: Id, content: Id, size: Size, free: (bool, bool)) -> Option<Size> {
    let message = "systemLayoutSizeFittingSize:withHorizontalFittingPriority:verticalFittingPriority:";
    let priority = |is_free: bool| if is_free { LEANING } else { REQUIRED };
    type Fit = extern "C" fn(Id, Sel, Size, f32, f32) -> Size;
    let asked = if overrides_fitting(this) { this } else { content };
    let (fit, selector) = super::calls::method::<Fit>(asked, message)?;
    let wanted = fit(asked, selector, size, priority(free.0), priority(free.1));
    (wanted.width > 0.0 && wanted.height > 0.0).then_some(wanted)
}

/// Whether the cell's class answers for its own size instead of leaving it to what it holds.
fn overrides_fitting(this: Id) -> bool {
    let selector = runtime::sel("systemLayoutSizeFittingSize:withHorizontalFittingPriority:verticalFittingPriority:");
    let parent = runtime::class_named("UIView");
    let usual = runtime::lock().lookup(parent, selector);
    runtime::imp_for(this, selector) != usual
}

// ----- A cell's parts -----

fn whole(this: Id) -> Rect {
    Rect {
        size: frame_of(this).size,
        ..Rect::default()
    }
}

extern "C" fn content(this: Id, _: Sel) -> Id {
    if get_id(this, CONTENT) == 0 {
        let made = new_view_named("UIView", whole(this));
        property_set_object(this, CONTENT, made);
        runtime::send(this, "addSubview:", &[made]);
        counted::release(made);
    }
    get_id(this, CONTENT)
}

extern "C" fn background(this: Id, _: Sel) -> Id {
    get_id(this, BACKGROUND)
}

extern "C" fn chosen_background(this: Id, _: Sel) -> Id {
    get_id(this, CHOSEN_BACKGROUND)
}

fn put_behind(this: Id, key: &'static str, view: Id) {
    let old = get_id(this, key);
    if old == view {
        return;
    }
    if old != 0 {
        runtime::send(old, "removeFromSuperview", &[]);
    }
    property_set_object(this, key, view);
    show_backgrounds(this);
}

extern "C" fn set_background(this: Id, _: Sel, view: Id) {
    put_behind(this, BACKGROUND, view);
}

extern "C" fn set_chosen_background(this: Id, _: Sel, view: Id) {
    put_behind(this, CHOSEN_BACKGROUND, view);
}

/// The usual background lies at the bottom, the one for a chosen or pressed cell above it.
fn show_backgrounds(this: Id) {
    let marked = get_flag(this, "selected", false) || get_flag(this, "highlighted", false);
    let mut place = 0;
    for (key, shows) in [(BACKGROUND, true), (CHOSEN_BACKGROUND, marked)] {
        let view = get_id(this, key);
        if view == 0 {
            continue;
        }
        if shows {
            set_frame(view, whole(this));
            runtime::send(this, "insertSubview:atIndex:", &[view, place]);
            place += 1;
        } else {
            runtime::send(view, "removeFromSuperview", &[]);
        }
    }
}

extern "C" fn is_selected(this: Id, _: Sel) -> bool {
    get_flag(this, "selected", false)
}

extern "C" fn is_highlighted(this: Id, _: Sel) -> bool {
    get_flag(this, "highlighted", false)
}

/// Remembers a mark, shows it on the cell and on what it holds that can show it, such as labels and pictures.
fn put_mark(this: Id, key: &'static str, value: bool) {
    property_set(this, key, value.into());
    show_backgrounds(this);
    let marked = get_flag(this, "selected", false) || get_flag(this, "highlighted", false);
    if get_id(this, CONTENT) != 0 {
        mark_inside(get_id(this, CONTENT), marked);
    }
    configurations::need_update(this);
}

fn mark_inside(view: Id, marked: bool) {
    let subviews = runtime::send(view, "subviews", &[]);
    for inner in crate::apple::core_data::collections::array_items(subviews) {
        let is_control = runtime::is_kind_of(inner, runtime::class_named("UIControl"));
        if !is_control && runtime::responds(inner, "setHighlighted:") {
            runtime::send(inner, "setHighlighted:", &[usize::from(marked)]);
        }
        mark_inside(inner, marked);
    }
}

extern "C" fn set_selected(this: Id, _: Sel, value: bool) {
    if get_flag(this, "selected", false) != value {
        put_mark(this, "selected", value);
    }
}

extern "C" fn set_highlighted(this: Id, _: Sel, value: bool) {
    if get_flag(this, "highlighted", false) != value {
        put_mark(this, "highlighted", value);
    }
}

extern "C" fn lay_out(this: Id, _: Sel) {
    configurations::settle(this);
    let whole = whole(this);
    for key in [CONTENT, BACKGROUND, CHOSEN_BACKGROUND] {
        let view = get_id(this, key);
        if view != 0 && frame_of(view) != whole {
            set_frame(view, whole);
        }
    }
}
