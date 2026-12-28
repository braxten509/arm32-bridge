//! Integration tests for bundle nib lookup, caching, main nibs, image placeholders, and storyboards.
//!
//! Used by `cargo test` via `super::loading_tests`. Exercises `super::loader`,
//! `super::connections`, and `crate::apple::screens::storyboard` end to end using temporary
//! bundles built with `super::test_support`.
//!
//! Main parts, in order: storyboard archive builders (`storyboard_scene`, `storyboard_view`,
//! `write_storyboard`, `rect_of`) and tests for caching, bundle search, main nibs, images, and
//! full storyboard scene loading.

use std::path::Path;

use super::loader::{load_main_nib_from, main_nib_name};
use super::test_support::{class_of, floats, record, recorder_set_thing, small_nib, test_classes, Builder, Put};
use crate::apple::core_data::plist::Value as Plist;
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::png;
use crate::apple::screens::views;
use crate::apple::shared::object;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Builds a scene controller nib with a `UIClassSwapper`, view nib name, and segue templates.
fn storyboard_scene(class: &str, view_nib: &str, segues: &[(&str, &str)]) -> Vec<u8> {
    let mut builder = Builder::new();
    let owner = builder.proxy("IBFilesOwner");
    let storyboard = builder.proxy("UIStoryboardPlaceholder");
    let class_name = builder.string(class);
    let original = builder.string("UIViewController");
    let view_name = builder.string(view_nib);
    let mut templates = Vec::new();
    for (identifier, destination) in segues {
        let identifier = builder.string(identifier);
        let destination = builder.string(destination);
        templates.push(builder.object(
            "UIStoryboardModalSegueTemplate",
            vec![
                ("UIIdentifier", Put::Ref(identifier)),
                ("UIDestinationViewControllerIdentifier", Put::Ref(destination)),
            ],
        ));
    }
    let template_list = builder.list("NSArray", &templates);
    let controller = builder.object(
        "UIClassSwapper",
        vec![
            ("UINibName", Put::Ref(view_name)),
            ("UIStoryboardSegueTemplates", Put::Ref(template_list)),
            ("UIClassName", Put::Ref(class_name)),
            ("UIOriginalClassName", Put::Ref(original)),
        ],
    );
    let outlet = |builder: &mut Builder, label: &str, source: usize, destination: usize| {
        let label = builder.string(label);
        builder.object(
            "UIRuntimeOutletConnection",
            vec![
                ("UILabel", Put::Ref(label)),
                ("UISource", Put::Ref(source)),
                ("UIDestination", Put::Ref(destination)),
            ],
        )
    };
    let mut connections = vec![
        outlet(&mut builder, "storyboard", controller, storyboard),
        outlet(&mut builder, "sceneViewController", owner, controller),
    ];
    for &template in &templates {
        connections.push(outlet(&mut builder, "viewController", template, controller));
    }
    let mut objects = vec![controller, owner, storyboard];
    objects.extend(&templates);
    builder.standard_root(&objects, &[controller, owner, storyboard], &connections);
    builder.bytes()
}

/// Builds a scene view nib holding a label, button, view/label outlets, and button action.
fn storyboard_view() -> Vec<u8> {
    let mut builder = Builder::new();
    let owner = builder.proxy("IBFilesOwner");
    let red = builder.object(
        "UIColor",
        vec![
            ("UIColorComponentCount", Put::I8(4)),
            ("UIRed", Put::F32(1.0)),
            ("UIGreen", Put::F32(0.25)),
            ("UIBlue", Put::F32(0.0)),
            ("UIAlpha", Put::F32(1.0)),
        ],
    );
    let font_name = builder.string("Helvetica");
    let font = builder.object(
        "UIFont",
        vec![("UIFontName", Put::Ref(font_name)), ("UIFontPointSize", Put::F64(17.0))],
    );
    let text = builder.object(
        "NSMutableString",
        vec![("NS.bytes", Put::Data(b"Select your hero".to_vec()))],
    );
    let label = builder.object(
        "UILabel",
        vec![
            ("UIBounds", Put::Data(floats(6, &[0.0, 0.0, 200.0, 30.0]))),
            ("UICenter", Put::Data(floats(6, &[240.0, 40.0]))),
            ("UIText", Put::Ref(text)),
            ("UIFont", Put::Ref(font)),
            ("UITextColor", Put::Ref(red)),
            ("UIShadowOffset", Put::Data(floats(6, &[0.0, -1.0]))),
        ],
    );
    let normal = builder.object("NSNumber", vec![("NS.intval", Put::I8(0))]);
    let title = builder.string("Play");
    let content = builder.object("UIButtonContent", vec![("UITitle", Put::Ref(title))]);
    let states = builder.list("NSMutableDictionary", &[normal, content]);
    let button = builder.object(
        "UIButton",
        vec![
            ("UIBounds", Put::Data(floats(6, &[0.0, 0.0, 100.0, 40.0]))),
            ("UICenter", Put::Data(floats(6, &[240.0, 280.0]))),
            ("UIButtonStatefulContent", Put::Ref(states)),
            ("UITitleShadowOffset", Put::Data(floats(6, &[1.0, 1.0]))),
        ],
    );
    let subviews = builder.list("NSMutableArray", &[label, button]);
    let view = builder.object(
        "UIView",
        vec![
            ("UIBounds", Put::Data(floats(6, &[0.0, 0.0, 480.0, 320.0]))),
            ("UICenter", Put::Data(floats(6, &[240.0, 160.0]))),
            ("UISubviews", Put::Ref(subviews)),
            ("UIBackgroundColor", Put::Ref(red)),
        ],
    );
    let mut connections = Vec::new();
    for (name, destination) in [("view", view), ("titleLabel", label)] {
        let name = builder.string(name);
        connections.push(builder.object(
            "UIRuntimeOutletConnection",
            vec![
                ("UILabel", Put::Ref(name)),
                ("UISource", Put::Ref(owner)),
                ("UIDestination", Put::Ref(destination)),
            ],
        ));
    }
    let action = builder.string("play:");
    connections.push(builder.object(
        "UIRuntimeEventConnection",
        vec![
            ("UILabel", Put::Ref(action)),
            ("UISource", Put::Ref(button)),
            ("UIDestination", Put::Ref(owner)),
            ("UIEventMask", Put::I8(64)),
        ],
    ));
    builder.standard_root(&[view, owner, label, button], &[view, owner], &connections);
    builder.bytes()
}

/// Writes a compiled `en.lproj/Main.storyboardc` bundle with two linked scenes.
fn write_storyboard(app: &Path) {
    let folder = app.join("en.lproj/Main.storyboardc");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("Info.plist"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>UIStoryboardDesignatedEntryPointIdentifier</key><string>UIViewController-1</string>
<key>UIStoryboardVersion</key><integer>1</integer>
<key>UIViewControllerIdentifiersToNibNames</key><dict>
<key>UIViewController-1</key><string>UIViewController-1</string>
<key>UIViewController-2</key><string>UIViewController-2</string>
</dict></dict></plist>"#,
    )
    .unwrap();
    std::fs::write(
        folder.join("UIViewController-1.nib"),
        storyboard_scene(
            "NibTestMenuController",
            "1-view-1",
            &[("ShowNext", "UIViewController-2")],
        ),
    )
    .unwrap();
    std::fs::write(folder.join("1-view-1.nib"), storyboard_view()).unwrap();
    std::fs::write(
        folder.join("UIViewController-2.nib"),
        storyboard_scene("UIViewController", "2-view-2", &[]),
    )
    .unwrap();
    std::fs::write(folder.join("2-view-2.nib"), storyboard_view()).unwrap();
}

fn rect_of(object: Id, selector_name: &str) -> Rect {
    let selector = runtime::sel(selector_name);
    let implementation = runtime::imp_for(object, selector).unwrap_or_else(|| panic!("no {selector_name}"));
    let getter: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(implementation) };
    getter(object, selector)
}

#[own_test]
fn storyboard_scenes_load_through_the_nib_reader() {
    test_classes();
    let menu = runtime::existing_class("NibTestMenuController", false)
        .unwrap_or_else(|| object::define_class("NibTestMenuController", "UIViewController", 16));
    object::methods(menu, &[("setTitleLabel:", recorder_set_thing as usize)]);
    let folder = std::env::temp_dir().join(format!("gamebridge-nib-storyboard-{}", std::process::id()));
    let app = folder.join("Game.app");
    write_storyboard(&app);
    let bundle = runtime::send(
        runtime::class_named("NSBundle"),
        "bundleWithPath:",
        &[string::make(&app.to_string_lossy())],
    );
    let storyboard = runtime::send(
        runtime::class_named("UIStoryboard"),
        "storyboardWithName:bundle:",
        &[string::make("Main"), bundle],
    );
    assert_ne!(storyboard, 0, "the storyboard opens");
    let controller = runtime::send(storyboard, "instantiateInitialViewController", &[]);
    assert_ne!(controller, 0, "the first scene makes its controller");
    assert_eq!(
        class_of(controller),
        "NibTestMenuController",
        "the game's own class, through UIClassSwapper"
    );
    assert_eq!(
        runtime::send(controller, "storyboard", &[]),
        storyboard,
        "the storyboard outlet reached -setStoryboard:"
    );
    // The view comes from the scene's view nib, its outlets and action set.
    let view = runtime::send(controller, "view", &[]);
    assert_ne!(view, 0);
    assert_eq!(class_of(view), "UIView");
    assert_eq!(rect_of(view, "frame"), Rect::new(0.0, 0.0, 480.0, 320.0));
    let subviews = collections::array_items(runtime::send(view, "subviews", &[]));
    assert_eq!(subviews.len(), 2);
    let (label, button) = (subviews[0], subviews[1]);
    assert_eq!(
        record(controller).thing,
        label,
        "the titleLabel outlet reached the game's setter"
    );
    assert_eq!(rect_of(label, "frame"), Rect::new(140.0, 25.0, 200.0, 30.0));
    assert_eq!(string::get(runtime::send(label, "text", &[])), "Select your hero");
    let selector = runtime::sel("shadowOffset");
    let shadow: extern "C" fn(Id, Sel) -> Size =
        unsafe { std::mem::transmute(runtime::imp_for(label, selector).unwrap()) };
    assert_eq!(
        shadow(label, selector),
        Size {
            width: 0.0,
            height: -1.0
        }
    );
    let targets = collections::array_items(runtime::send(
        runtime::send(button, "allTargets", &[]),
        "allObjects",
        &[],
    ));
    assert_eq!(targets, [controller], "the button's action goes to the controller");
    // The segue's template knows its controller; performing it shows scene 2.
    runtime::send(
        controller,
        "performSegueWithIdentifier:sender:",
        &[string::make("ShowNext"), 0],
    );
    let shown = runtime::send(controller, "presentedViewController", &[]);
    assert_ne!(shown, 0, "the segue presented the second scene");
    assert_eq!(class_of(shown), "UIViewController");
    assert_eq!(runtime::send(shown, "storyboard", &[]), storyboard);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Caches parsed nib archives so repeated loads do not re-read from disk.
#[own_test]
fn nib_files_are_read_once() {
    test_classes();
    let folder = std::env::temp_dir().join(format!("gamebridge-nib-once-{}", std::process::id()));
    let app = folder.join("Game.app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("Card.nib"), small_nib(7)).unwrap();
    let bundle = runtime::send(
        runtime::class_named("NSBundle"),
        "bundleWithPath:",
        &[string::make(&app.to_string_lossy())],
    );
    let load = || {
        runtime::send(
            runtime::class_named("UINib"),
            "nibWithNibName:bundle:",
            &[string::make("Card"), bundle],
        )
    };
    assert_ne!(load(), 0);
    std::fs::remove_dir_all(&folder).unwrap();
    let again = load();
    assert_ne!(again, 0, "the second load is not read from the disk");
    let top = collections::array_items(runtime::send(again, "instantiateWithOwner:options:", &[0, 0]));
    assert_eq!(record(top[0]).count, 7);
}

#[own_test]
fn nib_files_are_found_in_the_bundle() {
    test_classes();
    let folder = std::env::temp_dir().join(format!("gamebridge-nib-{}", std::process::id()));
    let app = folder.join("Game.app");
    std::fs::create_dir_all(app.join("en.lproj/Main.storyboardc")).unwrap();
    std::fs::create_dir_all(app.join("Folder.nib")).unwrap();
    std::fs::write(app.join("Plain.nib"), small_nib(1)).unwrap();
    std::fs::write(app.join("en.lproj/Localized.nib"), small_nib(2)).unwrap();
    std::fs::write(
        app.join("en.lproj/Main.storyboardc/UIViewController-7.nib"),
        small_nib(3),
    )
    .unwrap();
    std::fs::write(app.join("Device.nib"), small_nib(4)).unwrap();
    std::fs::write(app.join("Device~iphone.nib"), small_nib(5)).unwrap();
    std::fs::write(app.join("Folder.nib/runtime.nib"), small_nib(6)).unwrap();
    let bundle = runtime::send(
        runtime::class_named("NSBundle"),
        "bundleWithPath:",
        &[string::make(&app.to_string_lossy())],
    );
    assert_ne!(bundle, 0);
    let count_in = |name: &str| -> Option<i64> {
        let nib = runtime::send(
            runtime::class_named("UINib"),
            "nibWithNibName:bundle:",
            &[string::make(name), bundle],
        );
        if nib == 0 {
            return None;
        }
        let top = collections::array_items(runtime::send(nib, "instantiateWithOwner:options:", &[0, 0]));
        Some(record(top[0]).count)
    };
    assert_eq!(count_in("Plain"), Some(1));
    assert_eq!(count_in("Plain.nib"), Some(1));
    assert_eq!(count_in("Localized"), Some(2));
    assert_eq!(count_in("Main.storyboardc/UIViewController-7"), Some(3));
    assert_eq!(count_in("Device"), Some(5), "the iPhone version is preferred");
    assert_eq!(count_in("Folder"), Some(6));
    assert_eq!(count_in("Nothing"), None);
    // -[NSBundle loadNibNamed:owner:options:] gives the top-level objects.
    let top = runtime::send(
        bundle,
        "loadNibNamed:owner:options:",
        &[string::make("Localized"), 0, 0],
    );
    let top = collections::array_items(top);
    assert_eq!(top.len(), 1);
    assert_eq!(record(top[0]).count, 2);
    assert_eq!(
        runtime::send(bundle, "loadNibNamed:owner:options:", &[string::make("Nothing"), 0, 0]),
        0
    );
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Loads `NSMainNibFile` with the app as owner so outlets populate its delegate and window.
#[own_test]
fn the_main_nib_gives_the_app_its_delegate() {
    test_classes();
    let info = Plist::Dict(vec![
        ("NSMainNibFile".into(), Plist::String("Launch".into())),
        ("NSMainNibFile~ipad".into(), Plist::String("Launch-Tablet".into())),
    ]);
    assert_eq!(main_nib_name(&info, false).as_deref(), Some("Launch"));
    assert_eq!(main_nib_name(&info, true).as_deref(), Some("Launch-Tablet"));
    assert_eq!(main_nib_name(&Plist::Dict(vec![]), false), None);

    let mut builder = Builder::new();
    let owner = builder.proxy("IBFilesOwner");
    let responder = builder.proxy("IBFirstResponder");
    let class_name = builder.string("NibTestRecorder");
    let original = builder.string("UICustomObject");
    let delegate = builder.object(
        "UIClassSwapper",
        vec![
            ("UIClassName", Put::Ref(class_name)),
            ("UIOriginalClassName", Put::Ref(original)),
        ],
    );
    let window = builder.object("UIWindow", vec![]);
    let outlet = |builder: &mut Builder, label: &str, source: usize, destination: usize| {
        let label = builder.string(label);
        builder.object(
            "UIRuntimeOutletConnection",
            vec![
                ("UILabel", Put::Ref(label)),
                ("UISource", Put::Ref(source)),
                ("UIDestination", Put::Ref(destination)),
            ],
        )
    };
    let to_delegate = outlet(&mut builder, "delegate", owner, delegate);
    let to_window = outlet(&mut builder, "thing", delegate, window);
    builder.standard_root(
        &[owner, responder, delegate, window],
        &[owner, responder, delegate, window],
        &[to_delegate, to_window],
    );
    let folder = std::env::temp_dir().join(format!("gamebridge-main-nib-{}", std::process::id()));
    let app_folder = folder.join("Game.app");
    std::fs::create_dir_all(&app_folder).unwrap();
    std::fs::write(app_folder.join("Launch.nib"), builder.bytes()).unwrap();
    let bundle = runtime::send(
        runtime::class_named("NSBundle"),
        "bundleWithPath:",
        &[string::make(&app_folder.to_string_lossy())],
    );

    let app = runtime::send(
        runtime::send(runtime::class_named("NibTestApp"), "alloc", &[]),
        "init",
        &[],
    );
    let top = load_main_nib_from(&info, bundle, app, false);
    assert_eq!(
        collections::array_items(top).len(),
        2,
        "the delegate and the window (placeholders left out)"
    );
    let made = record(app).partner;
    assert_ne!(made, 0, "the nib set the app's delegate");
    assert_eq!(string::describe_class_of(made), "NibTestRecorder");
    assert_eq!(
        string::describe_class_of(record(made).thing),
        "UIWindow",
        "the delegate got its window"
    );
    let none = Plist::Dict(vec![]);
    assert_eq!(load_main_nib_from(&none, bundle, app, false), 0, "no main nib named");
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Resolves `UIImageNibPlaceholder` images from the nib's bundle or falls back to a blank image.
#[own_test]
fn nib_image_placeholders_become_images() {
    test_classes();
    let folder = std::env::temp_dir().join(format!("gamebridge-nib-image-{}", std::process::id()));
    let app = folder.join("Pictures.bundle");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("hero.png"), png::encode(2, 3, &[255; 2 * 3 * 4], false)).unwrap();
    let mut builder = Builder::new();
    let name = builder.string("hero.png");
    let missing = builder.string("nothing.png");
    let picture = builder.object(
        "UIImageNibPlaceholder",
        vec![
            ("UIImageWidth", Put::F32(2.0)),
            ("UIImageHeight", Put::F32(3.0)),
            ("UIResourceName", Put::Ref(name)),
        ],
    );
    let lost = builder.object("UIImageNibPlaceholder", vec![("UIResourceName", Put::Ref(missing))]);
    let sized = builder.object(
        "UIImageNibPlaceholder",
        vec![
            ("UIImageWidth", Put::F32(4.0)),
            ("UIImageHeight", Put::F32(5.0)),
            ("UIResourceName", Put::Ref(missing)),
        ],
    );
    let with_picture = builder.object("NibTestRecorder", vec![("image", Put::Ref(picture))]);
    let without = builder.object("NibTestRecorder", vec![("image", Put::Ref(lost))]);
    let blank = builder.object("NibTestRecorder", vec![("image", Put::Ref(sized))]);
    builder.standard_root(&[with_picture, without, blank], &[with_picture, without, blank], &[]);
    let bytes = data::make(&builder.bytes());
    let bundle = runtime::send(
        runtime::class_named("NSBundle"),
        "bundleWithPath:",
        &[string::make(&app.to_string_lossy())],
    );
    let nib = runtime::send(runtime::class_named("UINib"), "nibWithData:bundle:", &[bytes, bundle]);
    let top = collections::array_items(runtime::send(nib, "instantiateWithOwner:options:", &[0, 0]));
    let image = record(top[0]).image;
    assert_ne!(image, 0);
    assert_eq!(class_of(image), "UIImage");
    assert_eq!(
        views::image_points(image),
        Size {
            width: 2.0,
            height: 3.0
        }
    );
    assert_eq!(record(top[1]).image, 0, "a missing picture of no size is nil");
    // One the nib gives a size is a blank picture of that size, as UIKit's.
    let blank = record(top[2]).image;
    assert_ne!(blank, 0, "a missing picture with a size is a blank picture");
    assert_eq!(
        views::image_points(blank),
        Size {
            width: 4.0,
            height: 5.0
        }
    );
    std::fs::remove_dir_all(&folder).unwrap();
}
