//! Tests for view-controller appearance/layout ordering, transitions, root swaps, and 32-bit bridge calls.
//!
//! Used by `cargo test` via `super::lifecycle_and_bridge_tests`. Exercises view-controller
//! appearance callbacks in `crate::apple::screens::views`, storyboard and segue selectors through
//! `crate::iphone_32bit::objects::bridge`, and `super::test_support` fixtures.
//!
//! Main parts, in order: layout-before-appear tests, child/container appearance propagation tests,
//! transition and stacked-dismissal tests, root-replacement tests, and 32-bit bridge verification.

use crate::apple::screens::typing::TEST_LOCK;
use std::sync::Mutex;

use super::test_support::{
    bundle_at, call, coder, events_of, new_window, plain_view, scene_nib, setup, test_app, test_controller,
    write_storyboard, Held,
};
use crate::apple::core_data::{run_loop, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::views::{controller_transition, view_state};
use crate::apple_objects::runtime::{self, Id};
use crate::iphone_32bit::objects::bridge::{send_from_guest, Bridge, SendKind};
use crate::iphone_32bit::objects::testing::Fake;

/// Lays out a newly added child controller's view between `-viewWillAppear:` and `-viewDidAppear:`.
#[own_test]
fn controller_is_laid_out_before_it_appears() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    setup();
    let make = |class: &str| runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[]);
    let window = new_window();
    let parent = make("StoryboardTestController");
    runtime::send(window, "setRootViewController:", &[parent]);
    runtime::send(window, "makeKeyAndVisible", &[]);
    let child = make("StoryboardTestLayoutController");
    runtime::send(parent, "addChildViewController:", &[child]);
    let child_view = runtime::send(child, "view", &[]);
    let _ = events_of(&[child]);
    runtime::send(runtime::send(parent, "view", &[]), "addSubview:", &[child_view]);
    let told: Vec<String> = events_of(&[child]).into_iter().map(|entry| entry.1).collect();
    assert_eq!(
        told,
        ["viewWillAppear: NO", "viewDidLayoutSubviews", "viewDidAppear: NO"]
    );
}

/// Preserves Apple's transition order: `viewWillAppear:`, run-loop layout, then `viewDidAppear:`.
#[own_test]
fn transition_lays_out_the_arriving_view_after_will_appear() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    setup();
    let make = |class: &str| runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[]);
    let window = new_window();
    let parent = make("StoryboardTestController");
    runtime::send(window, "setRootViewController:", &[parent]);
    runtime::send(window, "makeKeyAndVisible", &[]);
    let parent_view = runtime::send(parent, "view", &[]);
    let (from, to) = (make("StoryboardTestController"), make("StoryboardTestLayoutController"));
    runtime::send(parent, "addChildViewController:", &[from]);
    runtime::send(parent_view, "addSubview:", &[runtime::send(from, "view", &[])]);
    runtime::send(parent, "addChildViewController:", &[to]);
    let _ = runtime::send(to, "view", &[]);
    // As main-loop work, so other tests' run loop turns (which lay out shown
    // windows at the end of each turn) can't come in between.
    run_loop::as_main(|| {
        let _ = events_of(&[parent, from, to]);
        controller_transition(parent, 0, from, to, 0.0, 0, 0, 0);
        let mut told: Vec<String> = events_of(&[to]).into_iter().map(|entry| entry.1).collect();
        assert_eq!(
            told.first().map(String::as_str),
            Some("viewWillAppear: NO"),
            "nothing laid out before it"
        );
        run_loop::run_main_loop_after(0.0);
        told.extend(events_of(&[to]).into_iter().map(|entry| entry.1));
        assert_eq!(
            told,
            ["viewWillAppear: NO", "viewDidLayoutSubviews", "viewDidAppear: NO"]
        );
    });
}

/// Propagates appearance and disappearance callbacks whenever views enter or leave a shown window.
///
/// Covers root controllers, child controllers, nested holder views, and containers that disable
/// automatic appearance forwarding via `automaticallyForwardAppearanceAndRotationMethodsToChildViewControllers`.
#[own_test]
fn controllers_appear_and_disappear_with_their_views() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    setup();
    let make = |class: &str| runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[]);
    let event = |id: Id, what: &str| (id, what.to_string());
    let window = new_window();
    let (parent, child, grandchild) = (
        make("StoryboardTestController"),
        make("StoryboardTestController"),
        make("StoryboardTestController"),
    );
    runtime::send(window, "setRootViewController:", &[parent]);
    let parent_view = runtime::send(parent, "view", &[]);
    // A child already inside the root's view before the window is shown comes on screen with it.
    runtime::send(parent, "addChildViewController:", &[grandchild]);
    runtime::send(parent_view, "addSubview:", &[runtime::send(grandchild, "view", &[])]);
    assert!(events_of(&[parent, grandchild]).is_empty(), "nothing is on screen yet");
    runtime::send(window, "makeKeyAndVisible", &[]);
    let shown = events_of(&[parent, grandchild]);
    assert_eq!(
        shown
            .iter()
            .filter(|entry| entry.0 == parent)
            .cloned()
            .collect::<Vec<_>>(),
        [event(parent, "viewWillAppear: NO"), event(parent, "viewDidAppear: NO")],
        "the root, once"
    );
    assert_eq!(
        shown
            .iter()
            .filter(|entry| entry.0 == grandchild)
            .cloned()
            .collect::<Vec<_>>(),
        [
            event(grandchild, "viewWillAppear: NO"),
            event(grandchild, "viewDidAppear: NO")
        ]
    );

    // A child's view put in the shown parent's view.
    runtime::send(parent, "addChildViewController:", &[child]);
    let child_view = runtime::send(child, "view", &[]);
    runtime::send(parent_view, "addSubview:", &[child_view]);
    assert_eq!(
        events_of(&[parent, child]),
        [event(child, "viewWillAppear: NO"), event(child, "viewDidAppear: NO")]
    );
    runtime::send(parent_view, "insertSubview:atIndex:", &[child_view, 0]);
    assert!(
        events_of(&[parent, child]).is_empty(),
        "moving inside the window changes nothing"
    );
    runtime::send(child_view, "removeFromSuperview", &[]);
    assert_eq!(
        events_of(&[parent, child]),
        [
            event(child, "viewWillDisappear: NO"),
            event(child, "viewDidDisappear: NO")
        ]
    );
    runtime::send(child_view, "removeFromSuperview", &[]);
    assert!(events_of(&[child]).is_empty(), "gone once");

    // A view holding a controller's view, put on screen, brings it along.
    let holder = plain_view(50.0, 50.0);
    runtime::send(holder, "addSubview:", &[child_view]);
    assert!(events_of(&[child]).is_empty(), "the holder is off screen");
    runtime::send(parent_view, "addSubview:", &[holder]);
    assert_eq!(
        events_of(&[child]),
        [event(child, "viewWillAppear: NO"), event(child, "viewDidAppear: NO")]
    );
    runtime::send(holder, "removeFromSuperview", &[]);
    assert_eq!(
        events_of(&[child]),
        [
            event(child, "viewWillDisappear: NO"),
            event(child, "viewDidDisappear: NO")
        ]
    );

    // A container that doesn't forward: it hears its own, its children nothing.
    let (quiet, inner) = (make("StoryboardTestQuietController"), make("StoryboardTestController"));
    runtime::send(quiet, "addChildViewController:", &[inner]);
    let quiet_view = runtime::send(quiet, "view", &[]);
    runtime::send(quiet_view, "addSubview:", &[runtime::send(inner, "view", &[])]);
    runtime::send(parent, "addChildViewController:", &[quiet]);
    runtime::send(parent_view, "addSubview:", &[quiet_view]);
    assert_eq!(
        events_of(&[quiet, inner]),
        [event(quiet, "viewWillAppear: NO"), event(quiet, "viewDidAppear: NO")]
    );
    // Its child's view put in while it is on screen: still nothing.
    let late = make("StoryboardTestController");
    runtime::send(quiet, "addChildViewController:", &[late]);
    runtime::send(quiet_view, "addSubview:", &[runtime::send(late, "view", &[])]);
    assert!(events_of(&[late]).is_empty(), "the container tells its children itself");
    runtime::send(quiet_view, "removeFromSuperview", &[]);
    assert_eq!(
        events_of(&[quiet, inner, late]),
        [
            event(quiet, "viewWillDisappear: NO"),
            event(quiet, "viewDidDisappear: NO")
        ]
    );
    assert!(events_of(&[parent]).is_empty(), "the root heard nothing more");
}

/// Notifies arriving/leaving controllers during transitions and skips covered middle controllers on dismissal.
#[own_test]
fn transitions_and_stacked_dismissals_tell_the_right_controllers() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    // One main turn throughout: no other test's run loop runs anything between what is asked
    // for here and the look at it.
    run_loop::as_main(|| {
        setup();
        let make = |class: &str| runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[]);
        let event = |id: Id, what: &str| (id, what.to_string());
        let window = new_window();
        let parent = make("StoryboardTestController");
        runtime::send(window, "setRootViewController:", &[parent]);
        runtime::send(window, "makeKeyAndVisible", &[]);
        let parent_view = runtime::send(parent, "view", &[]);
        let (from, to, inside) = (
            make("StoryboardTestController"),
            make("StoryboardTestController"),
            make("StoryboardTestController"),
        );
        runtime::send(parent, "addChildViewController:", &[from]);
        runtime::send(parent_view, "addSubview:", &[runtime::send(from, "view", &[])]);
        runtime::send(parent, "addChildViewController:", &[to]);
        runtime::send(to, "addChildViewController:", &[inside]);
        runtime::send(
            runtime::send(to, "view", &[]),
            "addSubview:",
            &[runtime::send(inside, "view", &[])],
        );
        let _ = events_of(&[parent, from, to, inside]);
        controller_transition(parent, 0, from, to, 0.0, 0, 0, 0);
        // The starts come at once; the ends after the (zero-length) animation,
        // at a later main-loop turn.
        let mut heard = events_of(&[from, to, inside]);
        run_loop::run_main_loop_after(0.0);
        heard.extend(events_of(&[from, to, inside]));
        assert_eq!(
            heard,
            [
                event(from, "viewWillDisappear: NO"),
                event(to, "viewWillAppear: NO"),
                event(inside, "viewWillAppear: NO"),
                event(to, "viewDidAppear: NO"),
                event(inside, "viewDidAppear: NO"),
                event(from, "viewDidDisappear: NO"),
            ],
            "the starts, then the ends"
        );

        // First shows second shows third; dismissing from first.
        let (first, second, third) = (
            make("StoryboardTestController"),
            make("StoryboardTestController"),
            make("StoryboardTestController"),
        );
        let other = new_window();
        runtime::send(other, "setRootViewController:", &[first]);
        runtime::send(other, "makeKeyAndVisible", &[]);
        runtime::send(first, "presentViewController:animated:completion:", &[second, 0, 0]);
        runtime::send(second, "presentViewController:animated:completion:", &[third, 0, 0]);
        let _ = events_of(&[first, second, third]);
        runtime::send(first, "dismissViewControllerAnimated:completion:", &[0, 0]);
        let heard = events_of(&[first, second, third]);
        assert!(
            heard.iter().all(|entry| entry.0 != second),
            "B is never uncovered: {heard:?}"
        );
        assert_eq!(
            heard
                .iter()
                .filter(|entry| entry.0 == first)
                .cloned()
                .collect::<Vec<_>>(),
            [event(first, "viewWillAppear: NO"), event(first, "viewDidAppear: NO")]
        );
        assert_eq!(
            heard
                .iter()
                .filter(|entry| entry.0 == third)
                .cloned()
                .collect::<Vec<_>>(),
            [
                event(third, "viewWillDisappear: NO"),
                event(third, "viewDidDisappear: NO")
            ]
        );
    });
}

/// Fires `-viewDidLoad` before `-viewWillAppear:` when assigning a new root on a visible window.
#[own_test]
fn new_root_of_shown_window_loads_its_view_before_it_appears() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    setup();
    let window = new_window();
    runtime::send(window, "makeKeyAndVisible", &[]);
    let fresh = runtime::send(
        runtime::send(runtime::class_named("StoryboardTestLoadingController"), "alloc", &[]),
        "init",
        &[],
    );
    runtime::send(window, "setRootViewController:", &[fresh]);
    assert_eq!(
        events_of(&[fresh]),
        [
            (fresh, "viewDidLoad".to_string()),
            (fresh, "viewWillAppear: NO".to_string()),
            (fresh, "viewDidAppear: NO".to_string())
        ]
    );
}

/// Closes any modal presentation when replacing a window's root view controller.
#[own_test]
fn replacing_presenting_root_closes_what_it_presented() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    setup();
    let new_controller = || {
        runtime::send(
            runtime::send(runtime::class_named("StoryboardTestController"), "alloc", &[]),
            "init",
            &[],
        )
    };
    let (first, presented, replacement) = (new_controller(), new_controller(), new_controller());
    let window = new_window();
    runtime::send(window, "setRootViewController:", &[first]);
    runtime::send(window, "makeKeyAndVisible", &[]);
    runtime::send(first, "presentViewController:animated:completion:", &[presented, 0, 0]);
    let (first_view, presented_view) = (runtime::send(first, "view", &[]), runtime::send(presented, "view", &[]));
    assert_eq!(
        (view_state(first_view).superview, view_state(presented_view).superview),
        (0, window)
    );
    let _ = events_of(&[first, presented, replacement]);

    runtime::send(window, "setRootViewController:", &[replacement]);
    let replacement_view = runtime::send(replacement, "view", &[]);
    assert_eq!(
        view_state(presented_view).superview,
        0,
        "the presented view leaves with its presenter"
    );
    assert_eq!(view_state(first_view).superview, 0);
    assert_eq!(view_state(replacement_view).superview, window);
    assert_eq!(runtime::send(first, "presentedViewController", &[]), 0);
    assert_eq!(runtime::send(presented, "presentingViewController", &[]), 0);
    assert_eq!(
        events_of(&[first, presented]),
        [
            (presented, "viewWillDisappear: NO".to_string()),
            (presented, "viewDidDisappear: NO".to_string())
        ]
    );

    runtime::send(presented, "dismissViewControllerAnimated:completion:", &[0, 0]);
    assert_eq!(view_state(first_view).superview, 0, "the old root stays gone");
    assert_eq!(view_state(replacement_view).superview, window);
}

/// Exercises storyboard, segue, controller, and coder selectors through the 32-bit guest bridge.
#[own_test]
fn games_on_the_32_bit_bridge_reach_the_storyboard_messages() {
    setup();
    let app = test_app("bridge");
    write_storyboard(
        &app,
        "en.lproj",
        "BridgeBoard",
        "Start",
        &[("Start", "UIViewController-start"), ("Map", "UIViewController-map")],
    );
    let bundle = bundle_at(&app);
    let source = test_controller("bridge-start-view", &[]);
    let destination = test_controller("bridge-map-view", &[]);
    scene_nib(
        "en.lproj/BridgeBoard.storyboardc/UIViewController-start",
        source,
        vec![],
    );
    scene_nib(
        "en.lproj/BridgeBoard.storyboardc/UIViewController-map",
        destination,
        vec![],
    );

    let fake = Fake::new();
    let bridge = Mutex::new(Bridge::new(&guest32_image::ObjcMetadata32::default()).unwrap());
    let guest = |host: Id| bridge.lock().unwrap().guest_object(fake, host).unwrap();
    let host = |guest: u32| bridge.lock().unwrap().host_object(guest).unwrap_or(0);
    let send = |receiver: u32, name: &str, arguments: &[u32]| -> u32 {
        let selector = bridge.lock().unwrap().guest_selector(fake, name);
        let words: Vec<u32> = [receiver, selector].iter().chain(arguments).copied().collect();
        let word = |index: u32| words.get(index as usize).copied().unwrap_or(0);
        send_from_guest(&bridge, fake, SendKind::Normal, &word)
            .unwrap_or_else(|error| panic!("{name}: {error}"))
            .r0
    };
    let class = |name: &str| guest(runtime::class_named(name));
    let text_object = |value: &str| guest(string::make(value));

    let storyboard = send(
        class("UIStoryboard"),
        "storyboardWithName:bundle:",
        &[text_object("BridgeBoard"), guest(bundle)],
    );
    assert_eq!(string::describe_class_of(host(storyboard)), "UIStoryboard");
    let first = send(storyboard, "instantiateInitialViewController", &[]);
    assert_eq!(host(first), source);
    assert_eq!(
        host(send(
            storyboard,
            "instantiateViewControllerWithIdentifier:",
            &[text_object("Map")]
        )),
        destination
    );
    assert_eq!(send(first, "storyboard", &[]), storyboard);
    assert_eq!(string::get(host(send(first, "nibName", &[]))), "bridge-start-view");
    send(first, "nibBundle", &[]);
    send(first, "setModalTransitionStyle:", &[2]);
    assert_eq!(send(first, "modalTransitionStyle", &[]), 2);
    send(
        first,
        "shouldPerformSegueWithIdentifier:sender:",
        &[text_object("Map"), 0],
    );

    let segue = send(
        class("UIStoryboardSegue"),
        "segueWithIdentifier:source:destination:performHandler:",
        &[text_object("Custom"), first, guest(destination), 0],
    );
    assert_eq!(send(segue, "sourceViewController", &[]), first);
    assert_eq!(host(send(segue, "destinationViewController", &[])), destination);
    assert_eq!(string::get(host(send(segue, "identifier", &[]))), "Custom");
    send(first, "prepareForSegue:sender:", &[segue, 0]);
    send(segue, "perform", &[]);
    let made = send(
        send(class("UIStoryboardSegue"), "alloc", &[]),
        "initWithIdentifier:source:destination:",
        &[text_object("Made"), first, 0],
    );
    assert_eq!(send(made, "sourceViewController", &[]), first);

    let plain = send(send(class("UIViewController"), "alloc", &[]), "init", &[]);
    send(plain, "loadView", &[]);
    for name in [
        "viewWillAppear:",
        "viewDidAppear:",
        "viewWillDisappear:",
        "viewDidDisappear:",
    ] {
        send(plain, name, &[0]);
    }
    send(send(class("NSObject"), "new", &[]), "awakeFromNib", &[]);
    let view = send(class("UIView"), "alloc", &[]);
    let coded = coder(vec![("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 30.0, 20.0)))]);
    assert_eq!(send(view, "initWithCoder:", &[guest(coded)]), view);
    assert_eq!(
        call::<Rect>(host(view), "frame").size,
        Size {
            width: 30.0,
            height: 20.0
        }
    );
    let image_view = send(send(class("UIImageView"), "alloc", &[]), "init", &[]);
    send(image_view, "setHighlightedImage:", &[0]);
    assert_eq!(send(image_view, "highlightedImage", &[]), 0);
}
