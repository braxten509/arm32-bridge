//! Unit tests for `UIScreen`, `UIDevice`, launch-image sizing, and legacy orientation turning.
//!
//! Covers screen modes, overscan settings, aspect/point fitting for legacy and storyboard apps,
//! iOS 6 SDK version reporting, upright window rotation, and rotated touch hit-testing.
//!
//! Uses `super::{device, hierarchy, screen, view}`, `crate::apple::core_data::plist`,
//! `crate::apple::graphics::geometry`, `crate::apple::screens::touch`,
//! `crate::apple_objects::runtime`, and `crate::loader::run`.
//!
//! Main parts, in order: shared test helpers, screen/device sizing and orientation tests, and
//! rotated window/view/touch geometry tests.

use super::state::view_state;
use crate::apple::screens::views::count_as_shown;
use std::sync::Once;

use super::hierarchy::attach;
use super::screen::{
    app_aspect, fit_points, geometry_for, interface, legacy_screen, oriented_screen, place_upright_in, reported_screen,
    screen_pixel_size, screen_turn, told_screen, Geometry, Interface,
};
use super::view::{view_bounds, view_center, view_init_with_frame, view_set_center, view_set_transform};
use crate::apple::core_data::plist::Value;
use crate::apple::core_data::system_version::system_version_for;
use crate::apple::graphics::geometry::{apply, concat, Point, Rect, Size, Transform, IDENTITY};
use crate::apple::screens::touch;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::run;

fn screen_info(sdk: &str, orientations: &[&str]) -> Value {
    Value::Dict(vec![
        ("DTSDKName".into(), Value::String(sdk.into())),
        (
            "UISupportedInterfaceOrientations".into(),
            Value::Array(orientations.iter().map(|name| Value::String((*name).into())).collect()),
        ),
    ])
}

fn old_landscape(orientation: &str) -> Geometry {
    geometry_for((568.0, 320.0, 2.0), Some(&screen_info("iphoneos6.1", &[orientation])))
}

fn near(first: (f64, f64), second: (f64, f64)) -> bool {
    (first.0 - second.0).abs() < 1e-6 && (first.1 - second.1).abs() < 1e-6
}

fn new_test_view(class: &str, frame: Rect) -> Id {
    view_init_with_frame(runtime::send(runtime::class_named(class), "alloc", &[]), 0, frame)
}

/// Asking to rotate to the device's orientation is fine; the interface is already there.
#[own_test]
fn rotation_request_keeps_the_device_orientation() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = runtime::class_named("UIViewController");
    assert!(
        runtime::responds(class, "attemptRotationToDeviceOrientation"),
        "+[UIViewController attemptRotationToDeviceOrientation] is missing"
    );
    runtime::send(class, "attemptRotationToDeviceOrientation", &[]);
    let controller = runtime::send(runtime::alloc_instance(class), "init", &[]);
    let device = runtime::send(runtime::class_named("UIDevice"), "currentDevice", &[]);
    assert_eq!(
        runtime::send(controller, "interfaceOrientation", &[]),
        runtime::send(device, "orientation", &[])
    );
}

/// The screen takes one of its own modes back, and keeps its overscan setting.
#[own_test]
fn screen_takes_its_mode_and_overscan_setting() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let screen = runtime::send(runtime::class_named("UIScreen"), "mainScreen", &[]);
    let mode = runtime::send(screen, "preferredMode", &[]);
    assert!(
        runtime::responds(screen, "setCurrentMode:"),
        "-[UIScreen setCurrentMode:] is missing"
    );
    runtime::send(screen, "setCurrentMode:", &[mode]);
    assert_eq!(runtime::send(screen, "currentMode", &[]), mode);
    assert_eq!(runtime::send(screen, "overscanCompensation", &[]), 0);
    runtime::send(screen, "setOverscanCompensation:", &[2]);
    assert_eq!(runtime::send(screen, "overscanCompensation", &[]), 2);
    runtime::send(screen, "setOverscanCompensation:", &[0]);
}

#[own_test]
fn old_app_keeps_its_launch_image_shape_at_the_display_height() {
    let files = vec!["Default-568h@2x.png".to_string(), "Default.png".to_string()];
    let aspect = app_aspect((2424.0, 1080.0), Some(&Value::Dict(vec![])), &files);
    assert!((aspect - 568.0 / 320.0).abs() < 1e-9);
    let (w, h) = fit_points((2424.0, 1080.0), aspect);
    assert_eq!((w, h), (958.0, 540.0)); // 1916x1080 pixels, side bars
    assert!(w / h > 1.7 && w / h < 1.8);
}

#[own_test]
fn storyboard_app_fills_the_display() {
    let info = Value::Dict(vec![("UILaunchStoryboardName".into(), Value::String("Launch".into()))]);
    let aspect = app_aspect((2424.0, 1080.0), Some(&info), &[]);
    assert_eq!(fit_points((2424.0, 1080.0), aspect), (1212.0, 540.0));
}

#[own_test]
fn old_apps_get_real_iphone_size_unreal_and_storyboard_apps_the_display() {
    let display = (2424.0, 1080.0);
    let tall = ["Default-568h@2x.png".to_string()];
    // Old app (TownCraft): an iPhone 5's screen, stretched by the window.
    assert_eq!(told_screen(display, None, &tall, false), (568.0, 320.0, 2.0));
    // Nothing declared: the first iPhones' screen.
    assert_eq!(told_screen(display, None, &[], false), (480.0, 320.0, 2.0));
    // Unreal games draw well at any size: the shape at the display's pixels.
    assert_eq!(told_screen(display, None, &tall, true), (958.0, 540.0, 2.0));
    let info = Value::Dict(vec![("UILaunchStoryboardName".into(), Value::String("Launch".into()))]);
    assert_eq!(told_screen(display, Some(&info), &[], false), (1212.0, 540.0, 2.0));
    // SpellCraft's fight backgrounds are drawn about 557 points wide: it gets a screen that
    // wide, so no dark band shows at the sides (it lays itself out to any width).
    let spellcraft = Value::Dict(vec![(
        "CFBundleIdentifier".into(),
        Value::String("com.appyentertainment.spellcraft".into()),
    )]);
    assert_eq!(
        told_screen(display, Some(&spellcraft), &tall, false),
        (557.0, 320.0, 2.0)
    );
}

#[own_test]
fn launch_image_list_and_no_images() {
    let image = Value::Dict(vec![("UILaunchImageSize".into(), Value::String("{375, 667}".into()))]);
    let info = Value::Dict(vec![("UILaunchImages".into(), Value::Array(vec![image]))]);
    assert!((app_aspect((2424.0, 1080.0), Some(&info), &[]) - 667.0 / 375.0).abs() < 1e-9);
    // Nothing declared: the 3:2 screen of the first iPhones.
    assert_eq!(app_aspect((2424.0, 1080.0), None, &[]), 1.5);
    // A 4:3 tablet is narrower than 16:9: the shape is fitted by width.
    let aspect = app_aspect((2048.0, 1536.0), None, &["Default-568h@2x.png".into()]);
    assert_eq!(aspect, 1.5);
    assert_eq!(fit_points((2048.0, 1536.0), aspect), (1024.0, 682.0));
}

#[own_test]
fn old_landscape_apps_report_portrait_but_keep_landscape_game_geometry() {
    let info = screen_info(
        "iphoneos6.1",
        &[
            "UIInterfaceOrientationLandscapeRight",
            "UIInterfaceOrientationLandscapeLeft",
        ],
    );
    assert!(legacy_screen(Some(&info)));
    assert_eq!(
        interface(Some(&info)),
        Interface {
            orientation: 3,
            mask: (1 << 3) | (1 << 4)
        }
    );
    assert_eq!(oriented_screen((568.0, 320.0, 2.0), Some(&info)), (568.0, 320.0, 2.0));
    assert_eq!(reported_screen((568.0, 320.0, 2.0), Some(&info)), (320.0, 568.0, 2.0));
    assert_eq!(screen_pixel_size((568.0, 320.0, 2.0)), (640.0, 1136.0));
}

#[own_test]
fn portrait_apps_stay_portrait_old_or_new_and_blank_apps_start_upright() {
    let portrait = screen_info("iphoneos7.1", &["UIInterfaceOrientationPortrait"]);
    assert_eq!(
        interface(Some(&portrait)),
        Interface {
            orientation: 1,
            mask: 1 << 1
        }
    );
    assert_eq!(
        oriented_screen((568.0, 320.0, 2.0), Some(&portrait)),
        (320.0, 568.0, 2.0)
    );
    assert_eq!(
        reported_screen((320.0, 568.0, 2.0), Some(&portrait)),
        (320.0, 568.0, 2.0)
    );
    assert_eq!(screen_pixel_size((320.0, 568.0, 2.0)), (640.0, 1136.0));
    let initial_only = Value::Dict(vec![
        ("DTSDKName".into(), Value::String("iphoneos5.0".into())),
        (
            "UIInterfaceOrientation".into(),
            Value::String("UIInterfaceOrientationPortrait".into()),
        ),
    ]);
    assert_eq!(
        interface(Some(&initial_only)),
        Interface {
            orientation: 1,
            mask: 1 << 1
        }
    );

    let mut newer_entries = match screen_info("iphoneos8.2", &["UIInterfaceOrientationPortrait"]) {
        Value::Dict(entries) => entries,
        _ => unreachable!(),
    };
    newer_entries.push(("MinimumOSVersion".into(), Value::String("5.0".into())));
    let newer = Value::Dict(newer_entries);
    assert!(!legacy_screen(Some(&newer)));
    // iOS 8 and newer: an upright game is told an upright screen, and UIScreen agrees.
    assert_eq!(oriented_screen((568.0, 320.0, 2.0), Some(&newer)), (320.0, 568.0, 2.0));
    assert_eq!(reported_screen((320.0, 568.0, 2.0), Some(&newer)), (320.0, 568.0, 2.0));
    assert_eq!(
        interface(Some(&newer)),
        Interface {
            orientation: 1,
            mask: 1 << 1
        }
    );
    let newer_landscape = screen_info("iphoneos8.2", &["UIInterfaceOrientationLandscapeRight"]);
    assert_eq!(
        oriented_screen((320.0, 568.0, 2.0), Some(&newer_landscape)),
        (568.0, 320.0, 2.0)
    );
    assert!(!legacy_screen(None));
    // Like iOS, an app that declares no orientation starts upright.
    let upright = Interface {
        orientation: 1,
        mask: 1 << 1,
    };
    assert_eq!(interface(None), upright);
    assert_eq!(interface(Some(&screen_info("iphoneos2.2.1", &[]))), upright);
    let ipad_only = Value::Dict(vec![
        ("DTSDKName".into(), Value::String("iphoneos5.0".into())),
        (
            "UISupportedInterfaceOrientations~ipad".into(),
            Value::Array(vec![Value::String("UIInterfaceOrientationLandscapeLeft".into())]),
        ),
    ]);
    assert_eq!(interface(Some(&ipad_only)).orientation, 4, "an iPad-only list is read");
}

/// An app built with the iOS 6 SDK (or older) is told it runs on iOS 6.1,
/// the system it was made for; newer apps keep the newer answer.
#[own_test]
fn old_apps_are_told_the_ios_they_were_made_for() {
    assert_eq!(system_version_for(Some(&screen_info("iphoneos6.1", &[]))), "6.1");
    assert_eq!(system_version_for(Some(&screen_info("iphoneos5.0", &[]))), "6.1");
    assert_eq!(system_version_for(Some(&screen_info("iphoneos8.2", &[]))), "8.2");
    assert_eq!(system_version_for(None), "8.2");
    // Scenes came with iOS 13: told of an older one, such an app would start itself twice.
    let Value::Dict(mut entries) = screen_info("iphoneos17.0", &[]) else {
        unreachable!()
    };
    entries.push(("UIApplicationSceneManifest".into(), Value::Dict(vec![])));
    assert_eq!(system_version_for(Some(&Value::Dict(entries))), "13.0");
}

/// Legacy landscape windows stay upright while the screen turns them; newer and portrait windows do not.
#[own_test]
fn old_landscape_windows_stay_upright_and_the_screen_turns_them() {
    let right = old_landscape("UIInterfaceOrientationLandscapeRight");
    let turn = screen_turn(right).expect("an old landscape app's window is turned");
    // Home button on the right: the window's top edge is the screen's left.
    assert!(near(apply(turn, 0.0, 0.0), (0.0, 320.0)));
    assert!(near(apply(turn, 320.0, 568.0), (568.0, 0.0)));
    assert!(near(apply(turn, 160.0, 284.0), (284.0, 160.0)));
    let left = screen_turn(old_landscape("UIInterfaceOrientationLandscapeLeft")).unwrap();
    assert!(near(apply(left, 0.0, 0.0), (568.0, 0.0)));
    assert!(near(apply(left, 320.0, 568.0), (0.0, 320.0)));
    let newer = geometry_for(
        (568.0, 320.0, 2.0),
        Some(&screen_info("iphoneos8.0", &["UIInterfaceOrientationLandscapeRight"])),
    );
    assert_eq!(screen_turn(newer), None);
    let portrait = geometry_for(
        (568.0, 320.0, 2.0),
        Some(&screen_info("iphoneos6.1", &["UIInterfaceOrientationPortrait"])),
    );
    assert_eq!(screen_turn(portrait), None);
    assert_eq!(screen_turn(geometry_for((568.0, 320.0, 2.0), None)), None);
}

/// Controller views inside an old app's window are turned back upright to fill the screen.
#[own_test]
fn old_apps_controller_views_are_turned_upright() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    for name in [
        "UIInterfaceOrientationLandscapeRight",
        "UIInterfaceOrientationLandscapeLeft",
    ] {
        let geometry = old_landscape(name);
        let window = new_test_view("UIWindow", Rect::new(0.0, 0.0, 320.0, 568.0));
        count_as_shown(window);
        let view = new_test_view("UIView", Rect::new(0.0, 0.0, 320.0, 568.0));
        attach(window, view, None);
        place_upright_in(geometry, window, view);
        assert_eq!(
            view_bounds(view, 0).size,
            Size {
                width: 568.0,
                height: 320.0
            },
            "{name}"
        );
        assert_eq!(view_center(view, 0), Point { x: 160.0, y: 284.0 }, "{name}");
        let to_screen = concat(touch::view_to_window(view), screen_turn(geometry).unwrap());
        assert!(near(apply(to_screen, 0.0, 0.0), (0.0, 0.0)), "{name}: {to_screen:?}");
        assert!(
            near(apply(to_screen, 568.0, 320.0), (568.0, 320.0)),
            "{name}: {to_screen:?}"
        );
    }
    // Newer apps: the view just fills the window, unturned.
    let newer = geometry_for(
        (568.0, 320.0, 2.0),
        Some(&screen_info("iphoneos8.0", &["UIInterfaceOrientationLandscapeRight"])),
    );
    let window = new_test_view("UIWindow", Rect::new(0.0, 0.0, 568.0, 320.0));
    count_as_shown(window);
    let view = new_test_view("UIView", Rect::new(0.0, 0.0, 10.0, 10.0));
    attach(window, view, None);
    place_upright_in(newer, window, view);
    assert_eq!(view_state(view).frame, Rect::new(0.0, 0.0, 568.0, 320.0));
    assert_eq!(view_state(view).transform, IDENTITY);
}

/// Hand-rotated views added straight to a legacy window come out upright and centered on screen.
#[own_test]
fn hand_turned_views_on_an_old_window_come_out_upright() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let geometry = old_landscape("UIInterfaceOrientationLandscapeRight");
    let window = new_test_view("UIWindow", Rect::new(0.0, 0.0, 320.0, 568.0));
    count_as_shown(window);
    let back = new_test_view("UIView", view_state(window).frame);
    let alert = new_test_view("UIView", Rect::new(0.0, 0.0, 200.0, 100.0));
    attach(window, back, None);
    attach(back, alert, None);
    view_set_center(alert, 0, Point { x: 160.0, y: 284.0 });
    view_set_transform(
        alert,
        0,
        Transform {
            a: 0.0,
            b: 1.0,
            c: -1.0,
            d: 0.0,
            tx: 0.0,
            ty: 0.0,
        },
    );
    let to_screen = concat(touch::view_to_window(alert), screen_turn(geometry).unwrap());
    assert!(
        near((to_screen.a, to_screen.d), (1.0, 1.0)) && near((to_screen.b, to_screen.c), (0.0, 0.0)),
        "upright: {to_screen:?}"
    );
    assert!(
        near(apply(to_screen, 0.0, 0.0), (184.0, 110.0)),
        "centred: {to_screen:?}"
    );
}

/// Touches follow each view's transform inside turned legacy views and scaled views.
#[own_test]
fn touches_follow_turned_and_scaled_views() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let geometry = old_landscape("UIInterfaceOrientationLandscapeRight");
    let window = new_test_view("UIWindow", Rect::new(0.0, 0.0, 320.0, 568.0));
    count_as_shown(window);
    let root = new_test_view("UIView", Rect::new(0.0, 0.0, 320.0, 568.0));
    attach(window, root, None);
    place_upright_in(geometry, window, root);
    let button = new_test_view("UIView", Rect::new(10.0, 10.0, 50.0, 50.0));
    attach(root, button, None);
    // A tap at screen point (30, 30) is in the button, 20 points in.
    let location = touch::screen_to_window_with(screen_turn(geometry), Point { x: 30.0, y: 30.0 });
    assert!(near((location.x, location.y), (290.0, 30.0)), "{location:?}");
    assert_eq!(touch::hit_test(window, location), button);
    let inside = touch::point_in_view(button, location);
    assert!(near((inside.x, inside.y), (20.0, 20.0)), "{inside:?}");

    let plain = new_test_view("UIWindow", Rect::new(0.0, 0.0, 568.0, 320.0));
    count_as_shown(plain);
    let scaled = new_test_view("UIView", Rect::new(100.0, 100.0, 100.0, 100.0));
    attach(plain, scaled, None);
    view_set_transform(
        scaled,
        0,
        Transform {
            a: 2.0,
            b: 0.0,
            c: 0.0,
            d: 2.0,
            tx: 0.0,
            ty: 0.0,
        },
    );
    // Scaled about its centre (150, 150): it covers 50..250.
    let tap = Point { x: 60.0, y: 60.0 };
    assert_eq!(touch::hit_test(plain, tap), scaled);
    let inside = touch::point_in_view(scaled, tap);
    assert!(near((inside.x, inside.y), (5.0, 5.0)), "{inside:?}");
    assert_eq!(touch::hit_test(plain, Point { x: 260.0, y: 60.0 }), plain);
}

/// Upright overlays stay centered on screen even when a legacy landscape window has landscape or smaller bounds.
#[own_test]
fn place_upright_centers_in_mismatched_legacy_windows() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    for orientation in [
        "UIInterfaceOrientationLandscapeRight",
        "UIInterfaceOrientationLandscapeLeft",
    ] {
        let geometry = old_landscape(orientation);
        let turn = screen_turn(geometry).unwrap();
        for window_frame in [
            Rect::new(0.0, 0.0, 568.0, 320.0),
            Rect::new(0.0, 0.0, 320.0, 480.0),
            Rect::default(),
        ] {
            let window = new_test_view("UIWindow", window_frame);
            count_as_shown(window);
            let overlay = new_test_view("UIView", Rect::default());
            attach(window, overlay, None);
            place_upright_in(geometry, window, overlay);
            let to_screen = concat(touch::view_to_window(overlay), turn);
            assert!(
                near(apply(to_screen, 0.0, 0.0), (0.0, 0.0)),
                "{orientation} {window_frame:?}: {to_screen:?}"
            );
            assert!(
                near(apply(to_screen, 568.0, 320.0), (568.0, 320.0)),
                "{orientation} {window_frame:?}: {to_screen:?}"
            );
            let button = new_test_view("UIView", Rect::new(234.0, 140.0, 100.0, 40.0));
            attach(overlay, button, None);
            let center_tap = touch::screen_to_window_with(Some(turn), Point { x: 284.0, y: 160.0 });
            assert_eq!(
                touch::hit_test(window, center_tap),
                button,
                "{orientation} {window_frame:?}"
            );
        }
    }
}

/// A window made without a frame fills the screen, so what measures itself by the window has room.
#[own_test]
fn plain_window_fills_the_screen() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let window = runtime::send(
        runtime::send(runtime::class_named("UIWindow"), "alloc", &[]),
        "init",
        &[],
    );
    let size = view_state(window).frame.size;
    let (width, height, _) = super::screen::reported_screen_points();
    assert!(near((size.width, size.height), (width, height)) && width > 0.0);
}
