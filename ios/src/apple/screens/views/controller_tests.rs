//! Unit tests for `UIViewController` child management, legacy child sizing, transitions, and `UIWindow` root views.
//!
//! Covers lazy controller view loading, overridden `-view` getters during attachment, parent/child
//! controller linking, container transitions, default full-screen views, and hidden window root views.
//!
//! Uses `super::{controller, hierarchy, screen, view, window}`, `crate::apple::core_data::plist`,
//! `crate::apple::graphics::geometry`, `crate::apple::shared::{object, properties}`,
//! `crate::apple_objects::runtime`, and `crate::loader::{run, symbols}`.
//!
//! Main parts, in order: test helpers, controller-linking and legacy-frame tests, container
//! transition tests, default view and child-notification tests, and window visibility test.

use super::state::view_state;
use crate::apple::screens::typing::TEST_LOCK;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, Once, OnceLock};

use super::controller::{
    controller_add_child, controller_children_list, controller_remove_from_parent, controller_set_view,
    linked_controller_view, transition_controllers,
};
use super::hierarchy::{attach, attach_with_geometry, controller_child_frame};
use super::screen::{geometry_for, screen_bounds};
use super::view::{view_autoresizing, view_init_with_frame};
use super::window::{key_window, window_make_key, KEY_WINDOW, WINDOWS};
use crate::apple::core_data::plist::Value;
use crate::apple::graphics::geometry::{Rect, Size, IDENTITY};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::loader::run;
use crate::loader::symbols::leak;

fn screen_info(sdk: &str, orientations: &[&str]) -> Value {
    Value::Dict(vec![
        ("DTSDKName".into(), Value::String(sdk.into())),
        (
            "UISupportedInterfaceOrientations".into(),
            Value::Array(orientations.iter().map(|name| Value::String((*name).into())).collect()),
        ),
    ])
}

fn new_test_view(class: &str, frame: Rect) -> Id {
    view_init_with_frame(runtime::send(runtime::class_named(class), "alloc", &[]), 0, frame)
}

fn test_completion(invoke: extern "C" fn(usize, u8)) -> usize {
    #[repr(C)]
    struct Completion {
        isa: usize,
        flags: i32,
        reserved: i32,
        invoke: usize,
        descriptor: usize,
    }
    static DESCRIPTOR: [usize; 2] = [0, std::mem::size_of::<Completion>()];
    leak(Completion {
        isa: 0,
        flags: 1 << 28,
        reserved: 0,
        invoke: invoke as usize,
        descriptor: DESCRIPTOR.as_ptr() as usize,
    })
}

extern "C" fn overriding_controller_view(this: Id, _selector: Sel) -> Id {
    let reads = property_get(this, "viewReads").unwrap_or(0);
    property_set(this, "viewReads", reads + 1);
    property_get(this, "overrideView").unwrap_or(0) as Id
}

fn overriding_controller_class() -> Class {
    static CLASS: OnceLock<Class> = OnceLock::new();
    *CLASS.get_or_init(|| {
        let class = define_class("UIKitTestOverridingController", "UIViewController", 8);
        methods(class, &[("view", overriding_controller_view as usize)]);
        class
    })
}

#[own_test]
fn attachment_checks_geometry_before_reading_an_overridden_controller_view() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let info = screen_info("iphoneos7.0", &["UIInterfaceOrientationLandscapeRight"]);
    let geometry = geometry_for((568.0, 320.0, 2.0), Some(&info));
    let portrait = Rect::new(0.0, 0.0, 320.0, 568.0);
    let landscape = Rect::new(0.0, 0.0, 568.0, 320.0);
    let new_view = |frame| view_init_with_frame(runtime::send(runtime::class_named("UIView"), "alloc", &[]), 0, frame);
    let new_controller = |class| runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let parent = new_controller(runtime::class_named("UIViewController"));
    let child = new_controller(overriding_controller_class());
    let parent_view = new_view(landscape);
    let child_view = new_view(portrait);
    controller_set_view(parent, 0, parent_view);
    property_set(child, "overrideView", child_view as u64);
    controller_add_child(parent, 0, child);
    assert_eq!(property_get(child, "view"), None);
    assert_eq!(property_get(child_view, "viewController"), None);

    let small = Rect::new(0.0, 0.0, 20.0, 20.0);
    let unrelated = new_view(small);
    attach_with_geometry(parent_view, unrelated, None, geometry);
    assert_eq!(property_get(child, "viewReads"), None);
    assert_eq!(view_state(unrelated).frame, small);

    attach_with_geometry(parent_view, child_view, None, geometry);
    assert_eq!(view_state(child_view).frame, landscape);
    assert!(property_get(child, "viewReads").is_some_and(|reads| reads > 0));

    let other = new_view(portrait);
    attach_with_geometry(parent_view, other, None, geometry);
    assert_eq!(view_state(other).frame, portrait);

    let late_controller = new_controller(runtime::class_named("UIViewController"));
    let late_view = new_view(portrait);
    controller_set_view(late_controller, 0, late_view);
    attach_with_geometry(parent_view, late_view, None, geometry);
    assert_eq!(view_state(late_view).frame, portrait, "not linked to the parent yet");
    controller_add_child(parent, 0, late_controller);
    attach_with_geometry(parent_view, late_view, None, geometry);
    assert_eq!(
        view_state(late_view).frame,
        landscape,
        "re-adding an unchanged top child still corrects a late controller link"
    );
}

#[own_test]
fn controller_links_identify_view_without_back_pointer() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    // Real controllers: adding a child sends it willMoveToParentViewController:.
    let new_controller = || {
        runtime::send(
            runtime::send(runtime::class_named("UIViewController"), "alloc", &[]),
            "init",
            &[],
        )
    };
    let (parent, child) = (new_controller(), new_controller());
    let parent_view = 0x3130;
    let child_view = 0x4140;
    property_set(parent, "view", parent_view as u64);
    property_set(child, "view", child_view as u64);
    controller_add_child(parent, 0, child);
    assert!(linked_controller_view(parent, parent_view, child_view));
    assert!(!linked_controller_view(parent, 0, child_view));
    assert!(!linked_controller_view(parent, parent_view, 0));
    assert!(!linked_controller_view(parent, parent_view, parent_view));
    controller_remove_from_parent(child, 0);
    assert!(!linked_controller_view(parent, parent_view, child_view));
}

#[own_test]
fn only_linked_controller_view_gets_old_landscape_frame() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let new_controller = || {
        runtime::send(
            runtime::send(runtime::class_named("UIViewController"), "alloc", &[]),
            "init",
            &[],
        )
    };
    let (parent, child) = (new_controller(), new_controller());
    controller_add_child(parent, 0, child);
    assert_eq!(property_get(child, "parentController"), Some(parent as u64));
    let info = screen_info("iphoneos7.0", &["UIInterfaceOrientationLandscapeRight"]);
    let geometry = geometry_for((568.0, 320.0, 2.0), Some(&info));
    let parent_size = Size {
        width: 568.0,
        height: 320.0,
    };
    let portrait = Rect::new(0.0, 0.0, 320.0, 568.0);
    let landscape = Rect::new(0.0, 0.0, 568.0, 320.0);
    assert_eq!(
        controller_child_frame(geometry, parent_size, portrait, IDENTITY, true),
        Some(landscape)
    );
    assert_eq!(
        controller_child_frame(geometry, parent_size, landscape, IDENTITY, true),
        None
    );
    assert_eq!(
        controller_child_frame(geometry, parent_size, portrait, IDENTITY, false),
        None
    );
    assert_eq!(
        controller_child_frame(geometry, parent_size, Rect::new(1.0, 0.0, 320.0, 568.0), IDENTITY, true),
        None
    );
    let mut rotated = IDENTITY;
    rotated.b = 1.0;
    assert_eq!(
        controller_child_frame(geometry, parent_size, portrait, rotated, true),
        None
    );
    assert_eq!(
        controller_child_frame(
            geometry,
            Size {
                width: 480.0,
                height: 320.0
            },
            portrait,
            IDENTITY,
            true
        ),
        Some(landscape)
    );
    assert_eq!(
        controller_child_frame(
            geometry,
            Size {
                width: 500.0,
                height: 320.0
            },
            portrait,
            IDENTITY,
            true
        ),
        Some(landscape)
    );
    assert_eq!(
        controller_child_frame(
            geometry,
            Size {
                width: 300.0,
                height: 320.0
            },
            portrait,
            IDENTITY,
            true
        ),
        None
    );
    assert_eq!(
        controller_child_frame(
            geometry,
            Size {
                width: 500.0,
                height: 300.0
            },
            portrait,
            IDENTITY,
            true
        ),
        None
    );
    let portrait_info = screen_info("iphoneos7.0", &["UIInterfaceOrientationPortrait"]);
    let portrait_geometry = geometry_for((320.0, 568.0, 2.0), Some(&portrait_info));
    assert_eq!(
        controller_child_frame(
            portrait_geometry,
            Size {
                width: 320.0,
                height: 568.0
            },
            portrait,
            IDENTITY,
            true
        ),
        None
    );
    controller_remove_from_parent(child, 0);
    assert_eq!(property_get(child, "parentController"), Some(0));
    let plain = || runtime::alloc_instance(runtime::class_named("NSObject"));
    let (old_view, new_view) = (plain(), plain());
    property_set(old_view, "viewController", child as u64);
    property_set(child, "view", old_view as u64);
    controller_set_view(child, 0, new_view);
    assert_eq!(property_get(old_view, "viewController"), Some(0));
    assert_eq!(property_get(child, "view"), Some(new_view as u64));
    assert_eq!(property_get(new_view, "viewController"), Some(child as u64));
}

/// Checks container controller transition ordering and appearance callbacks.
#[own_test]
fn controller_transitions_put_the_new_view_on_top_and_drop_the_old_at_once() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static EVENTS: Mutex<Vec<(Id, String)>> = Mutex::new(Vec::new());
    extern "C" fn note(this: Id, selector: Sel) {
        EVENTS.lock().unwrap().push((this, lock().sel_name(selector)));
    }
    extern "C" fn note_bool(this: Id, selector: Sel, _animated: bool) {
        note(this, selector);
    }
    extern "C" fn completed(_block: usize, finished: u8) {
        EVENTS.lock().unwrap().push((0, format!("completion {finished}")));
    }
    let class = define_class("UIKitTestTransitionController", "UIViewController", 8);
    methods(
        class,
        &[
            ("viewWillAppear:", note_bool as usize),
            ("viewDidAppear:", note_bool as usize),
            ("viewWillDisappear:", note_bool as usize),
            ("viewDidDisappear:", note_bool as usize),
            ("viewDidLayoutSubviews", note as usize),
        ],
    );
    let new_controller = || {
        let controller = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
        runtime::send(
            controller,
            "setView:",
            &[new_test_view("UIView", Rect::new(0.0, 0.0, 568.0, 320.0))],
        );
        controller
    };
    let (from, to) = (new_controller(), new_controller());
    let (from_view, to_view) = (
        property_get(from, "view").unwrap() as Id,
        property_get(to, "view").unwrap() as Id,
    );
    let root = new_test_view("UIView", Rect::new(0.0, 0.0, 568.0, 320.0));
    let hud = new_test_view("UIView", Rect::new(0.0, 0.0, 50.0, 50.0));
    attach(root, from_view, None);
    attach(root, hud, None);
    property_set(from, "appeared", 1);
    EVENTS.lock().unwrap().clear();
    const CROSS_DISSOLVE: usize = 0x500000;
    let mut ending: Vec<Box<dyn FnOnce() + Send>> = Vec::new();
    transition_controllers(
        from,
        to,
        0.5,
        CROSS_DISSOLVE,
        0,
        test_completion(completed),
        |seconds, work| {
            assert_eq!(seconds, 0.5);
            ending.push(work)
        },
    );
    assert_eq!(
        view_state(root).subviews,
        [hud, to_view],
        "the new view on top, the old one gone at once"
    );
    let take = || std::mem::take(&mut *EVENTS.lock().unwrap());
    assert_eq!(
        take(),
        [
            (from, "viewWillDisappear:".to_string()),
            (to, "viewWillAppear:".to_string())
        ],
        "no layout before viewWillAppear:"
    );
    ending.pop().unwrap()();
    assert_eq!(
        take(),
        [
            (to, "viewDidAppear:".to_string()),
            (from, "viewDidDisappear:".to_string()),
            (0, "completion 1".to_string())
        ]
    );
}

/// Checks that a default controller view fills `screen_bounds()` with flexible width and height.
#[own_test]
fn default_controller_view_fills_the_screen_and_resizes() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let controller = runtime::send(
        runtime::send(runtime::class_named("UIViewController"), "alloc", &[]),
        "init",
        &[],
    );
    let view = runtime::send(controller, "view", &[]);
    assert_eq!(view_state(view).frame, screen_bounds());
    assert_eq!(view_autoresizing(view, 0), 18, "flexible width and height");
}

/// Checks that `addChildViewController:` notifies the child before moving it between parents.
#[own_test]
fn adding_child_controller_tells_it_first() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static HEARD: Mutex<Vec<(Id, Id)>> = Mutex::new(Vec::new());
    extern "C" fn will_move(this: Id, _selector: Sel, parent: Id) {
        HEARD.lock().unwrap().push((this, parent));
    }
    let class = define_class("UIKitTestMovingChildController", "UIViewController", 8);
    methods(class, &[("willMoveToParentViewController:", will_move as usize)]);
    let create = |class: Class| runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let (first, second, child) = (
        create(runtime::class_named("UIViewController")),
        create(runtime::class_named("UIViewController")),
        create(class),
    );
    runtime::send(first, "addChildViewController:", &[child]);
    runtime::send(second, "addChildViewController:", &[child]);
    assert_eq!(*HEARD.lock().unwrap(), [(child, first), (child, 0), (child, second)]);
    assert_eq!(controller_children_list(first), Vec::<Id>::new());
}

/// Checks that a hidden window defers attaching its root controller view until `makeKeyAndVisible`.
#[own_test]
fn hidden_window_root_view_waits_for_make_key_and_visible() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static MADE_KEY: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn make_key(this: Id, selector: Sel) {
        MADE_KEY.fetch_add(1, Ordering::SeqCst);
        window_make_key(this, selector);
    }
    let class = define_class("UIKitTestKeyWindow", "UIWindow", 16);
    methods(class, &[("makeKeyWindow", make_key as usize)]);
    let window = view_init_with_frame(runtime::send(class, "alloc", &[]), 0, Rect::new(0.0, 0.0, 320.0, 568.0));
    let controller = runtime::send(
        runtime::send(runtime::class_named("UIViewController"), "alloc", &[]),
        "init",
        &[],
    );
    runtime::send(window, "setRootViewController:", &[controller]);
    assert_eq!(
        runtime::send(controller, "isViewLoaded", &[]) & 0xFF,
        0,
        "not loaded while the window is hidden"
    );
    let other = new_test_view("UIWindow", Rect::new(0.0, 0.0, 320.0, 568.0));
    let previous_key = key_window();
    runtime::send(window, "makeKeyAndVisible", &[]);
    let view = property_get(controller, "view").unwrap_or(0) as Id;
    assert!(
        view != 0 && view_state(view).superview == window,
        "added as the window shows"
    );
    assert_eq!(MADE_KEY.load(Ordering::SeqCst), 1, "makeKeyWindow sent");
    assert_ne!(runtime::send(window, "isKeyWindow", &[]) & 0xFF, 0);
    assert_eq!(
        runtime::send(other, "isKeyWindow", &[]) & 0xFF,
        0,
        "another window isn't key"
    );
    let hidden = |window| runtime::send(window, "isHidden", &[]) & 0xFF;
    assert_eq!((hidden(window), hidden(other)), (0, 1), "a new window is hidden");
    // Qt asks for that, and shows its window this way.
    runtime::send(other, "setHidden:", &[0]);
    assert_eq!(hidden(other), 0);
    assert!(WINDOWS.lock().unwrap().contains(&other), "shown without being made key");
    assert_eq!(key_window(), window);
    runtime::send(window, "setHidden:", &[1]);
    WINDOWS.lock().unwrap().retain(|&item| item != window && item != other);
    *KEY_WINDOW.lock().unwrap() = previous_key;
}
