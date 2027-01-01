//! The program's side of focus: `UIFocusSystem`, its contexts and coordinator, and focus effects.
//!
//! A view is also the container of its focus items, in its own coordinate space.
//!
//! Used by `super::register`. Uses `super::{items, moving}`, `screens::views`, `graphics::geometry`,
//! `core_data::collections`, `shared`, `apple_objects::runtime` and `apple_system::mach`.
//!
//! Main parts, in order: the classes, `register`, the system, environments, the coordinator, and
//! focus effects.

use super::{items, moving};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::surfaces::corners::rounded_path;
use crate::apple::screens::views::next_responder;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Strong, Weak, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};

const DEEPEST: usize = 256;

const CONTEXTS: &[Described] = &[
    Described {
        name: "UIFocusUpdateContext",
        properties: &[
            ("previouslyFocusedItem", Weak),
            ("nextFocusedItem", Weak),
            ("previouslyFocusedView", Weak),
            ("nextFocusedView", Weak),
            ("focusHeading", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "UICollectionViewFocusUpdateContext",
        parent: "UIFocusUpdateContext",
        properties: &[("previouslyFocusedIndexPath", Strong), ("nextFocusedIndexPath", Strong)],
        ..BARE
    },
    Described {
        name: "UITableViewFocusUpdateContext",
        parent: "UIFocusUpdateContext",
        properties: &[("previouslyFocusedIndexPath", Strong), ("nextFocusedIndexPath", Strong)],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CONTEXTS);
    let system = define_class("UIFocusSystem", "NSObject", 8);
    class_methods(
        system,
        &[
            ("focusSystemForEnvironment:", system_for as usize),
            ("environment:containsEnvironment:", contains as usize),
        ],
    );
    methods(
        system,
        &[
            ("focusedItem", focused_item as usize),
            ("requestFocusUpdateToEnvironment:", request_update as usize),
            ("updateFocusIfNeeded", update_if_needed as usize),
        ],
    );
    register_environments();
    register_coordinator();
    register_effects();
}

// ----- The system -----

/// The one focus system, once a key has been used.
extern "C" fn system_for(class: Class, _: Sel, _environment: Id) -> Id {
    static SYSTEM: std::sync::OnceLock<Id> = std::sync::OnceLock::new();
    if !moving::used() {
        return 0;
    }
    *SYSTEM.get_or_init(|| runtime::send(runtime::send(class, "alloc", &[]), "init", &[]))
}

fn parent(environment: Id) -> Id {
    if runtime::responds(environment, "parentFocusEnvironment") {
        runtime::send(environment, "parentFocusEnvironment", &[])
    } else {
        0
    }
}

/// Whether `inner` is `environment` or has it among its focus parents.
extern "C" fn contains(_: Class, _: Sel, environment: Id, inner: Id) -> bool {
    let mut current = inner;
    for _ in 0..DEEPEST {
        if current == 0 {
            break;
        }
        if current == environment {
            return true;
        }
        current = parent(current);
    }
    false
}

extern "C" fn focused_item(_this: Id, _: Sel) -> Id {
    moving::focused()
}

/// The environment whose preferred item should be focused at the next update.
static REQUESTED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// As on iOS a request only counts from an environment the focus is inside, or when there is none.
extern "C" fn request_update(_this: Id, selector: Sel, environment: Id) {
    let focused = moving::focused();
    if focused == 0 || contains(0, selector, environment, focused) {
        runtime::send(environment, "retain", &[]);
        let old = REQUESTED.swap(environment, std::sync::atomic::Ordering::SeqCst);
        runtime::send(old, "release", &[]);
    }
}

extern "C" fn update_if_needed(_this: Id, _: Sel) {
    let environment = REQUESTED.swap(0, std::sync::atomic::Ordering::SeqCst);
    if environment != 0 && moving::used() {
        moving::update(items::preferred_in(environment, 0), 0);
    }
    runtime::send(environment, "release", &[]);
}

// ----- Environments -----

fn register_environments() {
    for class in ["UIView", "UIViewController"] {
        methods(
            runtime::class_named(class),
            &[
                ("parentFocusEnvironment", parent_of as usize),
                ("setNeedsFocusUpdate", needs_update as usize),
                ("updateFocusIfNeeded", update_if_needed as usize),
                ("shouldUpdateFocusInContext:", agrees as usize),
                ("didUpdateFocusInContext:withAnimationCoordinator:", noted as usize),
            ],
        );
    }
    methods(
        runtime::class_named("UIView"),
        &[
            ("isFocused", is_focused as usize),
            ("preferredFocusEnvironments", no_preferences as usize),
            ("focusEffect", effect_of as usize),
            ("setFocusEffect:", set_effect as usize),
            ("focusItemContainer", own_container as usize),
            ("focusItemsInRect:", items_inside as usize),
        ],
    );
    methods(
        runtime::class_named("UIScreen"),
        &[
            ("focusedItem", focused_item as usize),
            ("focusedView", focused_item as usize),
        ],
    );
}

extern "C" fn parent_of(this: Id, _: Sel) -> Id {
    next_responder(this)
}

extern "C" fn needs_update(this: Id, selector: Sel) {
    request_update(0, selector, this);
}

extern "C" fn agrees(_this: Id, _: Sel, _context: Id) -> bool {
    true
}

extern "C" fn noted(_this: Id, _: Sel, _context: Id, _coordinator: Id) {}

extern "C" fn is_focused(this: Id, _: Sel) -> bool {
    moving::focused() == this
}

extern "C" fn no_preferences(_this: Id, _: Sel) -> Id {
    collections::array_from_raw(&[])
}

/// A view has the system's halo until the program gives it another effect, or none.
extern "C" fn effect_of(this: Id, _: Sel) -> Id {
    match property_get(this, "focusEffect") {
        Some(effect) => effect as Id,
        None => runtime::send(runtime::class_named("UIFocusHaloEffect"), "effect", &[]),
    }
}

extern "C" fn set_effect(this: Id, _: Sel, effect: Id) {
    property_set_object(this, "focusEffect", effect);
    if moving::focused() == this {
        moving::draw_ring(this);
    }
}

/// A view holds its own focus items.
extern "C" fn own_container(this: Id, _: Sel) -> Id {
    this
}

/// The views straight inside this one that show and reach into `rect`, which is in this view's coordinates.
extern "C" fn items_inside(this: Id, _: Sel, rect: Rect) -> Id {
    let reaches = |frame: Rect| {
        frame.origin.x < rect.origin.x + rect.size.width
            && rect.origin.x < frame.origin.x + frame.size.width
            && frame.origin.y < rect.origin.y + rect.size.height
            && rect.origin.y < frame.origin.y + frame.size.height
    };
    let found: Vec<Id> = collections::array_items(runtime::send(this, "subviews", &[]))
        .into_iter()
        .filter(|&view| !ask::<bool>(view, "isHidden") && reaches(ask::<Rect>(view, "frame")))
        .collect();
    counted::autorelease(collections::array_from(&found))
}

// ----- The coordinator -----

fn register_coordinator() {
    let class = define_class("UIFocusAnimationCoordinator", "NSObject", 8);
    methods(
        class,
        &[
            ("addCoordinatedAnimations:completion:", add_plain as usize),
            (
                "addCoordinatedFocusingAnimations:completion:",
                add_with_context as usize,
            ),
            (
                "addCoordinatedUnfocusingAnimations:completion:",
                add_with_context as usize,
            ),
            // The coordinator is also the context its animations are given.
            ("duration", duration as usize),
        ],
    );
}

fn keep(block: usize) -> Option<usize> {
    (block != 0).then(|| mach::block_copy(block as *mut BlockHeader) as usize)
}

fn add(animation: usize, takes_context: bool, completion: usize) {
    let mut asked = moving::ASKED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    asked
        .animations
        .extend(keep(animation).map(|block| (block, takes_context)));
    asked.completions.extend(keep(completion));
}

extern "C" fn add_plain(_this: Id, _: Sel, animation: usize, completion: usize) {
    add(animation, false, completion);
}

extern "C" fn add_with_context(_this: Id, _: Sel, animation: usize, completion: usize) {
    add(animation, true, completion);
}

extern "C" fn duration(_this: Id, _: Sel) -> f64 {
    moving::SECONDS
}

// ----- Focus effects -----

fn register_effects() {
    define_class("UIFocusEffect", "NSObject", 8);
    let halo = define_class("UIFocusHaloEffect", "UIFocusEffect", 8);
    class_methods(
        halo,
        &[
            ("effect", plain_halo as usize),
            ("effectWithPath:", halo_of_path as usize),
            ("effectWithRect:", halo_of_rect as usize),
            ("effectWithRoundedRect:cornerRadius:curve:", halo_of_rounded as usize),
        ],
    );
    methods(
        halo,
        &[
            ("position", position as usize),
            ("setPosition:", set_position as usize),
            ("referenceView", reference as usize),
            ("setReferenceView:", set_reference as usize),
            ("containerView", container as usize),
            ("setContainerView:", set_container as usize),
        ],
    );
}

fn new_halo(class: Class, path: Id) -> Id {
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    property_set_object(made, "haloPath", path);
    runtime::send(made, "autorelease", &[])
}

extern "C" fn plain_halo(class: Class, _: Sel) -> Id {
    new_halo(class, 0)
}

extern "C" fn halo_of_path(class: Class, _: Sel, path: Id) -> Id {
    new_halo(class, path)
}

extern "C" fn halo_of_rect(class: Class, _: Sel, rect: Rect) -> Id {
    new_halo(class, rounded_path(rect, [0.0; 4]))
}

extern "C" fn halo_of_rounded(class: Class, _: Sel, rect: Rect, radius: f64, _curve: Id) -> Id {
    new_halo(class, rounded_path(rect, [radius; 4]))
}

extern "C" fn position(this: Id, _: Sel) -> isize {
    property_get(this, "position").unwrap_or(0) as isize
}

extern "C" fn set_position(this: Id, _: Sel, value: isize) {
    property_set(this, "position", value as u64);
}

extern "C" fn reference(this: Id, _: Sel) -> Id {
    property_get(this, "referenceView").unwrap_or(0) as Id
}

extern "C" fn set_reference(this: Id, _: Sel, view: Id) {
    property_set(this, "referenceView", view as u64);
}

extern "C" fn container(this: Id, _: Sel) -> Id {
    property_get(this, "containerView").unwrap_or(0) as Id
}

extern "C" fn set_container(this: Id, _: Sel, view: Id) {
    property_set(this, "containerView", view as u64);
}
