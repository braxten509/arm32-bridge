//! Unit tests for `UIViewController` scene decoding, `UIStoryboard`, segues, and main launch.
//!
//! Used by `cargo test` via `super::scene_and_segue_tests`. Exercises `super::scenes`,
//! `super::segues`, and `super::launch` using `super::test_support`.
//!
//! Main parts, in order: controller decoding test, storyboard scene instantiation test, modal and
//! template segue presentation test, handler-based segue test, and main storyboard launch test.

use crate::apple::screens::typing::TEST_LOCK;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::launch::{load_main_interface_from, main_storyboard_name, show_main_window};
use super::test_support::{
    bundle_at, call, decoded, events_of, flag, new_window, nib_loads, plain_view, refer_to_storyboard, scene_nib,
    setup, test_app, test_controller, text, text_of, view_nib, write_storyboard,
};
use crate::apple::core_data::plist::Value;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::media::media;
use crate::apple::screens::views::{property_get, property_set, screen_points, view_state, windows};
use crate::apple_objects::runtime::{self, Id};

/// Longer than a modal segue's slide.
const SLIDE_OVER_SECONDS: f64 = 0.5;

/// Decodes a scene controller's view nib name and segue templates, plus `-awakeFromNib`.
#[own_test]
fn view_controller_reads_its_scene_from_coder() {
    setup();
    let template = decoded(
        "UIStoryboardModalSegueTemplate",
        vec![
            ("UIIdentifier", text("ShowMapView")),
            ("UIDestinationViewControllerIdentifier", text("UIViewController-map")),
        ],
    );
    assert_eq!(text_of(template, "identifier"), "ShowMapView");
    assert_eq!(
        text_of(template, "destinationViewControllerIdentifier"),
        "UIViewController-map"
    );
    let controller = test_controller("2-view-3", &[template]);
    assert_eq!(text_of(controller, "nibName"), "2-view-3");
    assert!(
        !flag(controller, "isViewLoaded"),
        "the view waits until it is asked for"
    );
    assert_eq!(
        runtime::send(controller, "storyboard", &[]),
        0,
        "not from a storyboard yet"
    );
    for object in [
        controller,
        template,
        runtime::send(runtime::class_named("NSObject"), "new", &[]),
    ] {
        assert!(runtime::responds(object, "awakeFromNib"));
        runtime::send(object, "awakeFromNib", &[]);
    }
}

/// A scene that only stands for another storyboard gives that storyboard's first screen.
#[own_test]
fn references_lead_to_the_other_storyboard() {
    setup();
    let app = test_app("references");
    write_storyboard(&app, "", "Leading", "Link", &[("Link", "UIViewController-link")]);
    refer_to_storyboard(&app, "Leading", "Link", "Followed");
    write_storyboard(&app, "", "Followed", "Real", &[("Real", "UIViewController-real")]);
    let controller = test_controller("real-view", &[]);
    scene_nib("Followed.storyboardc/UIViewController-real", controller, vec![]);
    let storyboard = runtime::send(
        runtime::class_named("UIStoryboard"),
        "storyboardWithName:bundle:",
        &[string::make("Leading"), bundle_at(&app)],
    );
    let shown = runtime::send(storyboard, "instantiateInitialViewController", &[]);
    assert_eq!(shown, controller);
}

/// Finds storyboards in localized or root folders and lazily loads scene controllers and views.
#[own_test]
fn storyboard_makes_its_scenes_and_their_views() {
    setup();
    let app = test_app("scenes");
    write_storyboard(
        &app,
        "en.lproj",
        "SceneBoard",
        "UIViewController-2",
        &[
            ("UIViewController-2", "UIViewController-2"),
            ("Lost", "UIViewController-lost"),
        ],
    );
    write_storyboard(&app, "", "RootBoard", "First", &[("First", "UIViewController-first")]);
    let bundle = bundle_at(&app);
    let controller = test_controller("2-view-3", &[]);
    scene_nib("en.lproj/SceneBoard.storyboardc/UIViewController-2", controller, vec![]);
    let view = plain_view(568.0, 320.0);
    view_nib("en.lproj/SceneBoard.storyboardc/2-view-3", view);

    let storyboard_class = runtime::class_named("UIStoryboard");
    assert_ne!(storyboard_class, 0, "UIStoryboard exists");
    let storyboard = runtime::send(
        storyboard_class,
        "storyboardWithName:bundle:",
        &[string::make("SceneBoard"), bundle],
    );
    assert_ne!(storyboard, 0, "found in en.lproj");
    assert_ne!(
        runtime::send(
            storyboard_class,
            "storyboardWithName:bundle:",
            &[string::make("RootBoard"), bundle]
        ),
        0,
        "found at the top"
    );
    assert_eq!(
        runtime::send(
            storyboard_class,
            "storyboardWithName:bundle:",
            &[string::make("Missing"), bundle]
        ),
        0
    );

    let first = runtime::send(storyboard, "instantiateInitialViewController", &[]);
    assert_eq!(first, controller, "the entry point's controller");
    assert_eq!(runtime::send(first, "storyboard", &[]), storyboard);
    let loads = nib_loads("en.lproj/SceneBoard.storyboardc/UIViewController-2");
    assert_eq!(loads.len(), 1);
    assert_eq!(loads[0].bundle, bundle);
    assert!(
        loads[0].owner != 0 && loads[0].owner != controller,
        "a scene object owns the controller's nib"
    );
    assert_eq!(
        collections::dictionary_get(loads[0].external, string::make("UIStoryboardPlaceholder")),
        storyboard
    );
    assert!(!flag(first, "isViewLoaded"));

    assert_eq!(runtime::send(first, "view", &[]), view);
    let loads = nib_loads("en.lproj/SceneBoard.storyboardc/2-view-3");
    assert_eq!(loads.len(), 1);
    assert_eq!(loads[0].owner, controller, "the controller owns its view's nib");
    assert_eq!(
        collections::dictionary_get(loads[0].external, string::make("UpstreamPlaceholder-1")),
        controller,
        "the controller's table of objects"
    );

    // A scene the storyboard doesn't list, or whose nib can't be read, is nil.
    assert_eq!(
        runtime::send(
            storyboard,
            "instantiateViewControllerWithIdentifier:",
            &[string::make("Nope")]
        ),
        0
    );
    assert_eq!(
        runtime::send(
            storyboard,
            "instantiateViewControllerWithIdentifier:",
            &[string::make("Lost")]
        ),
        0
    );
}

/// Runs modal segues, checks appearance callbacks and dismissal, and honors template refusal.
#[own_test]
fn segue_prepares_and_presents_its_destination_in_the_window() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    // One main turn throughout: no other test's run loop runs anything between what is asked
    // for here and the look at it.
    run_loop::as_main(|| {
        setup();
        let app = test_app("segues");
        write_storyboard(
            &app,
            "en.lproj",
            "SegueBoard",
            "Start",
            &[("Start", "UIViewController-start"), ("Map", "UIViewController-map")],
        );
        let bundle = bundle_at(&app);
        let template = decoded(
            "UIStoryboardModalSegueTemplate",
            vec![
                ("UIIdentifier", text("ShowMapView")),
                ("UIDestinationViewControllerIdentifier", text("Map")),
            ],
        );
        let source = test_controller("start-view", &[template]);
        let destination = test_controller("map-view", &[]);
        scene_nib(
            "en.lproj/SegueBoard.storyboardc/UIViewController-start",
            source,
            vec![template],
        );
        scene_nib(
            "en.lproj/SegueBoard.storyboardc/UIViewController-map",
            destination,
            vec![],
        );
        let source_view = plain_view(568.0, 320.0);
        let destination_view = plain_view(100.0, 100.0);
        view_nib("en.lproj/SegueBoard.storyboardc/start-view", source_view);
        view_nib("en.lproj/SegueBoard.storyboardc/map-view", destination_view);
        let storyboard = runtime::send(
            runtime::class_named("UIStoryboard"),
            "storyboardWithName:bundle:",
            &[string::make("SegueBoard"), bundle],
        );
        assert_eq!(
            runtime::send(storyboard, "instantiateInitialViewController", &[]),
            source
        );

        let window = new_window();
        runtime::send(window, "setRootViewController:", &[source]);
        runtime::send(window, "makeKeyAndVisible", &[]);
        assert_eq!(view_state(source_view).superview, window);
        let appeared = events_of(&[source]);
        assert_eq!(
            appeared,
            [
                (source, "viewWillAppear: NO".to_string()),
                (source, "viewDidAppear: NO".to_string())
            ],
            "the root controller appears with its window"
        );

        runtime::send(
            source,
            "performSegueWithIdentifier:sender:",
            &[string::make("ShowMapView"), source],
        );
        let segue = property_get(source, "testPreparedSegue").unwrap_or(0) as Id;
        assert_ne!(segue, 0, "the source prepared the segue");
        assert_eq!(string::describe_class_of(segue), "UIStoryboardModalSegue");
        assert_eq!(text_of(segue, "identifier"), "ShowMapView");
        assert_eq!(runtime::send(segue, "sourceViewController", &[]), source);
        assert_eq!(runtime::send(segue, "destinationViewController", &[]), destination);
        assert_eq!(property_get(source, "testPreparedSender"), Some(source as u64));
        assert_eq!(runtime::send(source, "presentedViewController", &[]), destination);
        assert_eq!(runtime::send(destination, "presentingViewController", &[]), source);
        assert_eq!(
            view_state(destination_view).superview,
            window,
            "the presented view is in the window"
        );
        assert_eq!(
            call::<Rect>(destination_view, "frame"),
            call::<Rect>(window, "bounds"),
            "full screen"
        );
        // Animated (a modal segue animates): the new view slides up over the
        // source's for 0.4 s; then the source's view leaves the window, as on iOS.
        let mut told = events_of(&[source, destination]);
        run_loop::run_main_loop_after(SLIDE_OVER_SECONDS);
        told.extend(events_of(&[source, destination]));
        assert_eq!(
            view_state(source_view).superview,
            0,
            "the source's view leaves the window once the slide is done"
        );
        assert_eq!(
            told,
            [
                (source, "prepareForSegue:sender:".to_string()),
                (source, "viewWillDisappear: YES".to_string()),
                (destination, "viewWillAppear: YES".to_string()),
                (destination, "viewDidAppear: YES".to_string()),
                (source, "viewDidDisappear: YES".to_string()),
            ],
            "performSegueWithIdentifier: doesn't ask shouldPerformSegueWithIdentifier:sender:"
        );

        runtime::send(destination, "dismissViewControllerAnimated:completion:", &[0, 0]);
        assert_eq!(runtime::send(source, "presentedViewController", &[]), 0);
        assert_eq!(view_state(destination_view).superview, 0);
        assert_eq!(
            view_state(source_view).superview,
            window,
            "the source's view comes back"
        );
        assert_eq!(
            events_of(&[source, destination]),
            [
                (destination, "viewWillDisappear: NO".to_string()),
                (source, "viewWillAppear: NO".to_string()),
                (source, "viewDidAppear: NO".to_string()),
                (destination, "viewDidDisappear: NO".to_string()),
            ]
        );

        // A button wired to the template (-perform:) asks the source first.
        property_set(source, "testRefuseSegues", 1);
        runtime::send(template, "perform:", &[source_view]);
        assert_eq!(runtime::send(source, "presentedViewController", &[]), 0, "refused");
        assert_eq!(
            events_of(&[source, destination]),
            [(source, "shouldPerformSegueWithIdentifier:sender:".to_string())]
        );
        property_set(source, "testRefuseSegues", 0);
        runtime::send(template, "perform:", &[source_view]);
        assert_eq!(runtime::send(source, "presentedViewController", &[]), destination);
        assert_eq!(
            property_get(source, "testPreparedSender"),
            Some(source_view as u64),
            "the button is the sender"
        );
        // A dismiss while the slide runs is refused (as UIKit's): wait for it.
        run_loop::run_main_loop_after(SLIDE_OVER_SECONDS);
        runtime::send(source, "dismissViewControllerAnimated:completion:", &[0, 0]);
        assert_eq!(view_state(source_view).superview, window);

        // An identifier no template has does nothing.
        let _ = events_of(&[source, destination]);
        runtime::send(
            source,
            "performSegueWithIdentifier:sender:",
            &[string::make("Nothing"), 0],
        );
        assert_eq!(runtime::send(source, "presentedViewController", &[]), 0);
        assert!(events_of(&[source, destination]).is_empty());
    });
}

/// Runs the block passed to `+[UIStoryboardSegue segueWithIdentifier:source:destination:performHandler:]`.
#[own_test]
fn segue_made_in_code_runs_its_handler() {
    setup();
    static RAN: AtomicUsize = AtomicUsize::new(0);
    let handler = media::make_callback(7, |value| RAN.store(value, Ordering::SeqCst));
    let source = runtime::send(
        runtime::send(runtime::class_named("UIViewController"), "alloc", &[]),
        "init",
        &[],
    );
    let destination = runtime::send(
        runtime::send(runtime::class_named("UIViewController"), "alloc", &[]),
        "init",
        &[],
    );
    let segue = runtime::send(
        runtime::class_named("UIStoryboardSegue"),
        "segueWithIdentifier:source:destination:performHandler:",
        &[string::make("Custom"), source, destination, handler],
    );
    assert_ne!(segue, 0);
    assert_eq!(text_of(segue, "identifier"), "Custom");
    assert_eq!(runtime::send(segue, "sourceViewController", &[]), source);
    assert_eq!(runtime::send(segue, "destinationViewController", &[]), destination);
    runtime::send(segue, "perform", &[]);
    assert_eq!(RAN.load(Ordering::SeqCst), 7);
}

/// Selects the device-specific main storyboard, assigns the delegate window, and shows it once.
#[own_test]
fn the_main_storyboard_makes_and_shows_the_window() {
    let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    setup();
    let both = Value::Dict(vec![
        ("UIMainStoryboardFile".into(), Value::String("Main_iPhone".into())),
        ("UIMainStoryboardFile~ipad".into(), Value::String("Main_iPad".into())),
    ]);
    assert_eq!(main_storyboard_name(&both, false).as_deref(), Some("Main_iPhone"));
    assert_eq!(main_storyboard_name(&both, true).as_deref(), Some("Main_iPad"));
    let variant = Value::Dict(vec![
        ("UIMainStoryboardFile".into(), Value::String("Any".into())),
        ("UIMainStoryboardFile~iphone".into(), Value::String("Phone".into())),
    ]);
    assert_eq!(main_storyboard_name(&variant, false).as_deref(), Some("Phone"));
    assert_eq!(main_storyboard_name(&variant, true).as_deref(), Some("Any"));
    assert_eq!(main_storyboard_name(&Value::Dict(vec![]), false), None);

    let app = test_app("main");
    write_storyboard(
        &app,
        "Base.lproj",
        "MainLaunch",
        "Root",
        &[("Root", "UIViewController-root")],
    );
    let bundle = bundle_at(&app);
    let info = Value::Dict(vec![(
        "UIMainStoryboardFile".into(),
        Value::String("MainLaunch".into()),
    )]);
    let controller = test_controller("root-view", &[]);
    scene_nib(
        "Base.lproj/MainLaunch.storyboardc/UIViewController-root",
        controller,
        vec![],
    );
    let view = plain_view(10.0, 10.0);
    view_nib("Base.lproj/MainLaunch.storyboardc/root-view", view);
    let delegate = runtime::send(
        runtime::send(runtime::class_named("StoryboardTestDelegate"), "alloc", &[]),
        "init",
        &[],
    );

    let window = load_main_interface_from(&info, bundle, delegate);
    assert_ne!(window, 0, "a window for the storyboard");
    assert_eq!(string::describe_class_of(window), "UIWindow");
    let (width, height, _) = screen_points();
    assert_eq!(
        call::<Rect>(window, "frame"),
        Rect::new(0.0, 0.0, width, height),
        "the screen's size"
    );
    assert_eq!(
        runtime::send(delegate, "window", &[]),
        window,
        "the delegate is given the window"
    );
    assert_eq!(runtime::send(window, "rootViewController", &[]), controller);
    // As UIKit's setRootViewController: (0x3c95e): the root's view joins a
    // window only once it shows.
    assert_eq!(view_state(view).superview, 0, "the window is still hidden");
    assert!(!windows().contains(&window), "not shown before the app's launch code");
    assert!(events_of(&[controller]).is_empty());

    show_main_window(delegate, window);
    assert!(windows().contains(&window), "shown after didFinishLaunching");
    assert_eq!(view_state(view).superview, window);
    assert_eq!(
        events_of(&[controller]),
        [
            (controller, "viewWillAppear: NO".to_string()),
            (controller, "viewDidAppear: NO".to_string())
        ]
    );
    show_main_window(delegate, window);
    assert!(events_of(&[controller]).is_empty(), "shown once");

    // A delegate with no window property still gets its storyboard shown.
    let plain_delegate = runtime::send(runtime::class_named("NSObject"), "new", &[]);
    let window = load_main_interface_from(&info, bundle, plain_delegate);
    assert_ne!(window, 0);
    show_main_window(plain_delegate, window);
    assert!(windows().contains(&window));

    // An app that put up its own window keeps it: the storyboard's isn't shown.
    let replacing = runtime::send(
        runtime::send(runtime::class_named("StoryboardTestDelegate"), "alloc", &[]),
        "init",
        &[],
    );
    let window = load_main_interface_from(&info, bundle, replacing);
    let own = new_window();
    runtime::send(replacing, "setWindow:", &[own]);
    runtime::send(own, "makeKeyAndVisible", &[]);
    show_main_window(replacing, window);
    assert!(!windows().contains(&window));

    // No main storyboard: nothing is made.
    assert_eq!(load_main_interface_from(&Value::Dict(vec![]), bundle, delegate), 0);
}

/// `-loadView` probes `<ClassWithoutController>.nib` then `<Class>.nib` when `nibName` is nil.
#[own_test]
fn load_view_finds_implicit_class_named_nib() {
    setup();
    let app = test_app("implicit-nib");
    std::fs::write(format!("{app}/ImplicitFullViewController.nib"), b"stub").unwrap();
    std::fs::write(format!("{app}/ImplicitStrippedView.nib"), b"stub").unwrap();
    std::fs::write(format!("{app}/ImplicitStrippedViewController.nib"), b"stub").unwrap();
    let bundle = bundle_at(&app);

    let full_class = crate::apple::shared::object::define_class("ImplicitFullViewController", "UIViewController", 8);
    let full_view = plain_view(120.0, 240.0);
    view_nib("ImplicitFullViewController", full_view);
    let full = runtime::send(
        runtime::send(full_class, "alloc", &[]),
        "initWithNibName:bundle:",
        &[0, bundle],
    );
    assert_eq!(runtime::send(full, "view", &[]), full_view);

    let stripped_class =
        crate::apple::shared::object::define_class("ImplicitStrippedViewController", "UIViewController", 8);
    let stripped_view = plain_view(150.0, 300.0);
    view_nib("ImplicitStrippedView", stripped_view);
    view_nib("ImplicitStrippedViewController", plain_view(99.0, 99.0));
    let stripped = runtime::send(
        runtime::send(stripped_class, "alloc", &[]),
        "initWithNibName:bundle:",
        &[0, bundle],
    );
    assert_eq!(runtime::send(stripped, "view", &[]), stripped_view);

    let bare_class = crate::apple::shared::object::define_class("ImplicitBareViewController", "UIViewController", 8);
    let bare = runtime::send(
        runtime::send(bare_class, "alloc", &[]),
        "initWithNibName:bundle:",
        &[0, bundle],
    );
    let fallback_view = runtime::send(bare, "view", &[]);
    assert_ne!(fallback_view, 0);
    assert_eq!(string::describe_class_of(fallback_view), "UIView");
}
