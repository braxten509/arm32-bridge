//! `UICollectionViewController`: a screen that is one collection view.
//!
//! Used by `super::register`. Uses `super::{view, reordering}`, `controls::helpers`, `controls::tables`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, making it, its view, and moving items by a long press.

use super::calls::method;
use super::view::layout_of;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::helpers::{get_flag, get_id, screen_rect, OBJECT_INSTANCE_SIZE};
use crate::apple::screens::controls::tables;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const LAYOUT: &str = "firstLayout";
const MOVES: &str = "installsStandardGestureForInteractiveMovement";
const RECOGNIZER: &str = "movingRecognizer";

pub(super) fn register() {
    let class = define_class("UICollectionViewController", "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(class, &tables::clears_selection_methods());
    methods(
        class,
        &[
            ("initWithCollectionViewLayout:", with_layout as usize),
            ("loadView", load as usize),
            ("collectionView", collection as usize),
            ("setCollectionView:", set_collection as usize),
            ("collectionViewLayout", layout as usize),
            (MOVES, moves as usize),
            ("setInstallsStandardGestureForInteractiveMovement:", set_moves as usize),
            ("useLayoutToLayoutNavigationTransitions", shares_view as usize),
            ("setUseLayoutToLayoutNavigationTransitions:", set_shares_view as usize),
        ],
    );
}

// ----- Making it -----

extern "C" fn with_layout(this: Id, _: Sel, layout: Id) -> Id {
    let this = runtime::send(this, "initWithNibName:bundle:", &[0, 0]);
    property_set_object(this, LAYOUT, layout);
    this
}

// ----- Its view -----

extern "C" fn load(this: Id, _: Sel) {
    if crate::apple::screens::storyboard::has_interface_file(this) {
        crate::apple::screens::storyboard::controller_load_view(this, 0);
        let view = get_id(this, "view");
        if view != 0 && runtime::is_kind_of(view, runtime::class_named("UICollectionView")) {
            set_collection(this, 0, view);
            return;
        }
    }
    let view = runtime::send(runtime::class_named("UICollectionView"), "alloc", &[]);
    let mut layout = get_id(this, LAYOUT);
    if layout == 0 {
        let class = runtime::class_named("UICollectionViewFlowLayout");
        layout = counted::autorelease(runtime::send(runtime::send(class, "alloc", &[]), "init", &[]));
    }
    type Init = extern "C-unwind" fn(Id, Sel, Rect, Id) -> Id;
    let (init, selector) = method::<Init>(view, "initWithFrame:collectionViewLayout:").expect("a collection view");
    let view = init(view, selector, screen_rect(), layout);
    // As wide and high as the screen it is in: `UIViewAutoresizingFlexibleWidth` and `…Height`.
    runtime::send(view, "setAutoresizingMask:", &[2 | 16]);
    runtime::send(this, "setCollectionView:", &[view]);
    counted::release(view);
}

extern "C" fn collection(this: Id, _: Sel) -> Id {
    let view = runtime::send(this, "view", &[]);
    let class = runtime::class_named("UICollectionView");
    if view != 0 && runtime::is_kind_of(view, class) {
        view
    } else {
        get_id(this, "otherCollection")
    }
}

/// The first one becomes the whole screen. A controller that is its source and delegate need not say so.
extern "C" fn set_collection(this: Id, _: Sel, view: Id) {
    let is_loaded = runtime::send(this, "isViewLoaded", &[]) & 0xFF != 0;
    if is_loaded && runtime::send(this, "view", &[]) != view && collection(this, 0) == 0 {
        property_set_object(this, "otherCollection", view);
    } else {
        runtime::send(this, "setView:", &[view]);
    }
    if view == 0 {
        return;
    }
    for (getter, setter) in [("dataSource", "setDataSource:"), ("delegate", "setDelegate:")] {
        if runtime::send(view, getter, &[]) == 0 {
            runtime::send(view, setter, &[this]);
        }
    }
    install(this);
}

extern "C" fn layout(this: Id, _: Sel) -> Id {
    match collection(this, 0) {
        0 => get_id(this, LAYOUT),
        view => layout_of(view),
    }
}

extern "C" fn shares_view(this: Id, _: Sel) -> bool {
    get_flag(this, "useLayoutToLayoutNavigationTransitions", false)
}

extern "C" fn set_shares_view(this: Id, _: Sel, value: bool) {
    property_set(this, "useLayoutToLayoutNavigationTransitions", value.into());
}

// ----- Moving items by a long press -----

extern "C" fn moves(this: Id, _: Sel) -> bool {
    get_flag(this, MOVES, true)
}

extern "C" fn set_moves(this: Id, _: Sel, value: bool) {
    property_set(this, MOVES, value.into());
    let recognizer = get_id(this, RECOGNIZER);
    if recognizer != 0 {
        runtime::send(recognizer, "setEnabled:", &[usize::from(value)]);
    }
}

/// A long press moves items if the data source can move them.
fn install(this: Id) {
    let can_move = runtime::responds(this, "collectionView:moveItemAtIndexPath:toIndexPath:");
    let view = collection(this, 0);
    if !can_move || view == 0 || get_id(this, RECOGNIZER) != 0 {
        return;
    }
    let recognizer = super::reordering::press_recognizer(view);
    runtime::send(recognizer, "setEnabled:", &[usize::from(moves(this, 0))]);
    property_set_object(this, RECOGNIZER, recognizer);
}
