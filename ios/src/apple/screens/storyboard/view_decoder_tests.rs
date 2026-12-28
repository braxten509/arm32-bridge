//! Unit tests for `UIView`, `UIWindow`, `UILabel`, `UIImageView`, `UIProgressView`, `UIColor`, and `UIFont` decoding.
//!
//! Used by `cargo test` via `super::view_decoder_tests`. Exercises `super::view_decoders` and
//! image caching/placeholder loading through `super::test_support`.
//!
//! Main parts, in order: core view/setter/window/progress decoding tests, label/font tests,
//! image caching and placeholder tests, and color component decoding tests.

use super::test_support::{
    array, call, call_with, decoded, flag, image_folder, parts_of, plain_view, setup, text, text_of, Held,
    GAME_INIT_WITH_FRAME, GAME_SETTERS, IMAGE_TESTS,
};
use crate::apple::core_data::{data, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::{drawing, png};
use crate::apple::screens::views::{clear_app_files, property_get, screen_points, view_state};
use crate::apple_objects::runtime::{self, Id};

/// Decodes view geometry, subview order, visual properties, and absent-key defaults.
#[own_test]
fn view_reads_its_place_look_and_subviews_from_coder() {
    setup();
    let first = plain_view(10.0, 10.0);
    let second = plain_view(20.0, 20.0);
    let red = runtime::send(runtime::class_named("UIColor"), "redColor", &[]);
    let view = decoded(
        "UIView",
        vec![
            ("UIBounds", Held::Rect(Rect::new(5.0, 6.0, 100.0, 50.0))),
            ("UICenter", Held::Point(Point { x: 160.0, y: 100.0 })),
            ("UISubviews", array(&[first, second])),
            ("UIBackgroundColor", Held::Object(red)),
            ("UIAlpha", Held::Double(0.5)),
            ("UIHidden", Held::Bool(true)),
            ("UIOpaque", Held::Bool(false)),
            ("UIClipsToBounds", Held::Bool(true)),
            ("UITag", Held::Integer(7)),
            ("UIAutoresizingMask", Held::Integer(18)),
            ("UIAutoresizeSubviews", Held::Bool(false)),
            ("UIContentMode", Held::Integer(1)),
            ("UIUserInteractionDisabled", Held::Bool(true)),
            ("UIMultipleTouchEnabled", Held::Bool(true)),
        ],
    );
    assert_eq!(
        call::<Rect>(view, "frame"),
        Rect::new(110.0, 75.0, 100.0, 50.0),
        "frame from centre and size"
    );
    assert_eq!(call::<Rect>(view, "bounds"), Rect::new(5.0, 6.0, 100.0, 50.0));
    assert_eq!(
        view_state(view).subviews,
        vec![first, second],
        "subviews in the nib's order"
    );
    assert_eq!(runtime::send(first, "superview", &[]), view);
    assert_eq!(runtime::send(view, "backgroundColor", &[]), red);
    assert_eq!(call::<f64>(view, "alpha"), 0.5);
    assert!(flag(view, "isHidden"));
    assert!(!flag(view, "isOpaque"));
    assert!(flag(view, "clipsToBounds"));
    assert_eq!(call::<isize>(view, "tag"), 7);
    assert_eq!(call::<isize>(view, "autoresizingMask"), 18);
    assert!(!flag(view, "autoresizesSubviews"));
    assert_eq!(call::<isize>(view, "contentMode"), 1);
    assert!(!flag(view, "isUserInteractionEnabled"));
    assert!(flag(view, "isMultipleTouchEnabled"));
    assert_ne!(runtime::send(view, "layer", &[]), 0, "the view has its layer");

    // Nothing stored: what -[UIView initWithCoder:] reads from absent keys
    // (opaque NO, autoresizing subviews off), not -initWithFrame:'s defaults.
    let plain = decoded("UIView", vec![]);
    assert_eq!(call::<Rect>(plain, "frame"), Rect::default());
    assert_eq!(call::<f64>(plain, "alpha"), 1.0);
    assert!(!flag(plain, "isOpaque"));
    assert!(!flag(plain, "autoresizesSubviews"));
    assert!(flag(plain, "isUserInteractionEnabled"));
    assert!(!flag(plain, "isHidden"));
}

/// Nib views accept touches unless disabled and invoke subclass setters after adding subviews.
#[own_test]
fn nib_views_take_touches_unless_told_and_their_setters_are_sent() {
    setup();
    let image_view = decoded(
        "UIImageView",
        vec![("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 40.0, 40.0)))],
    );
    assert!(
        flag(image_view, "isUserInteractionEnabled"),
        "an image view from a nib takes touches"
    );
    assert!(!flag(image_view, "isOpaque"));
    let label = decoded("UILabel", vec![("UIText", text("x"))]);
    assert!(
        flag(label, "isUserInteractionEnabled"),
        "a label from a nib takes touches unless the nib says not"
    );

    let red = runtime::send(runtime::class_named("UIColor"), "redColor", &[]);
    let child = plain_view(5.0, 5.0);
    let view = decoded(
        "StoryboardTestSetterView",
        vec![
            ("UISubviews", array(&[child])),
            ("UIBackgroundColor", Held::Object(red)),
        ],
    );
    let sent: Vec<(&str, usize)> = GAME_SETTERS
        .lock()
        .unwrap()
        .iter()
        .filter(|(id, ..)| *id == view)
        .map(|&(_, name, count)| (name, count))
        .collect();
    assert_eq!(
        sent,
        [("setHidden:", 1), ("setBackgroundColor:", 1)],
        "the game's setters, after the subviews"
    );
    assert_eq!(runtime::send(view, "backgroundColor", &[]), red);
}

/// A decoded window starts hidden and receives its root view controller.
#[own_test]
fn nib_window_gets_its_root_view_controller() {
    setup();
    let controller = runtime::send(
        runtime::send(runtime::class_named("UIViewController"), "alloc", &[]),
        "init",
        &[],
    );
    let window = decoded(
        "UIWindow",
        vec![
            ("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 320.0, 480.0))),
            ("UIRootViewController", Held::Object(controller)),
        ],
    );
    assert_eq!(runtime::send(window, "rootViewController", &[]), controller);
    assert!(flag(window, "isHidden"), "a nib window waits to be made visible");
}

/// Windows marked `UIResizesToFullScreen` expand to screen size while unmarked ones keep nib size.
#[own_test]
fn full_screen_nib_window_takes_the_screens_size() {
    setup();
    let nib_size = vec![
        ("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 320.0, 480.0))),
        ("UICenter", Held::Point(Point { x: 160.0, y: 240.0 })),
    ];
    let mut values = nib_size.clone();
    values.push(("UIResizesToFullScreen", Held::Bool(true)));
    let full = decoded("UIWindow", values);
    let (width, height, _) = screen_points();
    assert_eq!(call::<Rect>(full, "frame"), Rect::new(0.0, 0.0, width, height));
    let kept = decoded("UIWindow", nib_size);
    assert_eq!(call::<Rect>(kept, "frame"), Rect::new(0.0, 0.0, 320.0, 480.0));
}

/// Decodes `UIProgressView` progress value, style, and tint color.
#[own_test]
fn progress_bar_reads_its_progress_from_coder() {
    setup();
    let red = runtime::send(runtime::class_named("UIColor"), "redColor", &[]);
    let bar = decoded(
        "UIProgressView",
        vec![
            ("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 127.0, 9.0))),
            ("UIProgress", Held::Double(0.5)),
            ("UIProgressViewStyle", Held::Integer(1)),
            ("UIProgressTintColor", Held::Object(red)),
        ],
    );
    assert_eq!(
        call::<Rect>(bar, "frame").size,
        Size {
            width: 127.0,
            height: 9.0
        }
    );
    assert_eq!(
        (call::<f32>(bar, "progress"), call::<isize>(bar, "progressViewStyle")),
        (0.5, 1)
    );
    assert_eq!(runtime::send(bar, "progressTintColor", &[]), red);
}

/// Skips game subclass `-initWithFrame:` overrides during decoding while keeping framework setup.
#[own_test]
fn decoding_skips_the_games_init_with_frame_but_keeps_ours() {
    setup();
    let view = decoded(
        "StoryboardTestGameView",
        vec![("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 40.0, 20.0)))],
    );
    assert!(
        !GAME_INIT_WITH_FRAME.lock().unwrap().contains(&view),
        "the game's initWithFrame: was called"
    );
    assert_eq!(
        call::<Rect>(view, "frame").size,
        Size {
            width: 40.0,
            height: 20.0
        }
    );
    let text = decoded(
        "UITextView",
        vec![("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 40.0, 20.0)))],
    );
    assert_eq!(property_get(text, "editable"), Some(1), "UITextView's own setup ran");
}

/// Decodes `UILabel` text, font, colors, shadow, alignment, and system font traits.
#[own_test]
fn label_reads_its_text_font_and_colours_from_coder() {
    setup();
    let font = decoded(
        "UIFont",
        vec![
            ("UIFontName", text("Philosopher-Bold")),
            ("UIFontPointSize", Held::Double(24.0)),
            ("UIFontTraits", Held::Integer(0)),
            ("UISystemFont", Held::Bool(false)),
        ],
    );
    assert_eq!(text_of(font, "fontName"), "Philosopher-Bold");
    assert_eq!(call::<f64>(font, "pointSize"), 24.0);
    let white = decoded(
        "UIColor",
        vec![("UIWhite", Held::Double(1.0)), ("UIAlpha", Held::Double(1.0))],
    );
    let shadow = decoded(
        "UIColor",
        vec![("UIWhite", Held::Double(0.0)), ("UIAlpha", Held::Double(1.0))],
    );
    let label = decoded(
        "UILabel",
        vec![
            ("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 200.0, 30.0))),
            ("UICenter", Held::Point(Point { x: 100.0, y: 15.0 })),
            ("UIText", text("Select your character:")),
            ("UIFont", Held::Object(font)),
            ("UITextColor", Held::Object(white)),
            ("UIShadowColor", Held::Object(shadow)),
            (
                "UIShadowOffset",
                Held::Size(Size {
                    width: 1.0,
                    height: 1.0,
                }),
            ),
            ("UITextAlignment", Held::Integer(1)),
            ("UINumberOfLines", Held::Integer(0)),
            ("UIMinimumFontSize", Held::Double(9.0)),
            ("UIAdjustsFontSizeToFit", Held::Bool(true)),
            ("UIUserInteractionDisabled", Held::Bool(true)),
        ],
    );
    assert_eq!(call::<Rect>(label, "frame"), Rect::new(0.0, 0.0, 200.0, 30.0));
    assert_eq!(text_of(label, "text"), "Select your character:");
    assert_eq!(runtime::send(label, "font", &[]), font);
    assert_eq!(runtime::send(label, "textColor", &[]), white);
    assert_eq!(runtime::send(label, "shadowColor", &[]), shadow);
    assert_eq!(
        call::<Size>(label, "shadowOffset"),
        Size {
            width: 1.0,
            height: 1.0
        }
    );
    assert_eq!(call::<isize>(label, "textAlignment"), 1);
    assert_eq!(call::<isize>(label, "numberOfLines"), 0);
    assert_eq!(call::<f64>(label, "minimumFontSize"), 9.0);
    assert!(flag(label, "adjustsFontSizeToFitWidth"));
    // Nothing stored: one line, as UILabel starts.
    let plain = decoded("UILabel", vec![("UIText", text("x"))]);
    assert_eq!(call::<isize>(plain, "numberOfLines"), 1);

    // A nib's "system font" is ours, bold when its traits say so (2).
    let system = decoded(
        "UIFont",
        vec![
            ("UIFontName", text("Helvetica-Bold")),
            ("UIFontPointSize", Held::Double(15.0)),
            ("UIFontTraits", Held::Integer(2)),
            ("UISystemFont", Held::Bool(true)),
        ],
    );
    let bold = call_with::<f64, Id>(runtime::class_named("UIFont"), "boldSystemFontOfSize:", 15.0);
    assert_eq!(text_of(system, "fontName"), text_of(bold, "fontName"));
    assert_eq!(call::<f64>(system, "pointSize"), 15.0);
}

/// Caches both found and missing lookups in `+[UIImage imageNamed:]`.
#[own_test]
fn image_named_answers_seen_name_from_its_cache() {
    setup();
    let _image_tests = IMAGE_TESTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    clear_app_files();
    let named = |name: &str| runtime::send(runtime::class_named("UIImage"), "imageNamed:", &[string::make(name)]);
    let process_id = std::process::id();
    let (found, missing) = (
        format!("cache_test_found_{process_id}.png"),
        format!("cache_test_missing_{process_id}.png"),
    );
    for _ in 0..3 {
        let folder = image_folder();
        let path = |name: &str| format!("{folder}/{name}");
        std::fs::write(path(&found), png::encode(2, 2, &[0x80u8; 16], false)).unwrap();
        let image = named(&found);
        assert_eq!(named(&missing), 0);
        std::fs::remove_file(path(&found)).unwrap();
        std::fs::write(path(&missing), png::encode(2, 2, &[0x80u8; 16], false)).unwrap();
        let (again, still_missing) = (named(&found), named(&missing));
        std::fs::remove_file(path(&missing)).unwrap();
        if image_folder() != folder {
            continue;
        }
        assert_ne!(image, 0);
        assert_eq!(again, image, "a found picture comes from the cache");
        assert_eq!(still_missing, 0, "a missing one is remembered too");
        return;
    }
    panic!("the app folder kept changing");
}

/// Retains raw image file bytes so `CGImage` decodes even after the file is removed.
#[own_test]
fn picture_keeps_its_bytes_until_it_is_decoded() {
    setup();
    let _image_tests = IMAGE_TESTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    clear_app_files();
    let named = |name: &str| runtime::send(runtime::class_named("UIImage"), "imageNamed:", &[string::make(name)]);
    let name = format!("keeps_bytes_{}.png", std::process::id());
    let (width, height) = (6usize, 4usize);
    for _ in 0..3 {
        let folder = image_folder();
        let path = format!("{folder}/{name}");
        std::fs::write(
            &path,
            png::encode(width as u32, height as u32, &vec![0x80u8; width * height * 4], false),
        )
        .unwrap();
        let image = named(&name);
        std::fs::remove_file(&path).unwrap();
        if image_folder() != folder {
            continue;
        }
        assert_ne!(image, 0, "the picture is found");
        assert_eq!(
            call::<Size>(image, "size"),
            Size {
                width: width as f64,
                height: height as f64
            }
        );
        // The file is gone: the CGImage still decodes from the kept bytes.
        let bitmap = drawing::image_cg(image);
        assert_ne!(bitmap, 0, "the CGImage decodes without the file");
        assert_eq!(
            drawing::straight_pixels(bitmap).map(|pixels| pixels.len()),
            Some(width * height * 4),
            "the decoded size"
        );
        return;
    }
    panic!("the app folder kept changing");
}

/// Decodes `UIImageNibPlaceholder` and `UIImageView` image, highlighted image, and touch flags.
#[own_test]
fn image_view_reads_its_picture_from_coder() {
    setup();
    let _image_tests = IMAGE_TESTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    clear_app_files();
    // The app folder is the process's (another test may load a game and
    // change it), so the picture is there only while it is read.
    let pixels = vec![0x80u8; 8 * 4 * 4];
    let mut image = 0;
    for _ in 0..3 {
        let folder = image_folder();
        let path = format!("{folder}/storyboard_test_arrow_{}.png", std::process::id());
        std::fs::write(&path, png::encode(8, 4, &pixels, false)).unwrap();
        image = decoded(
            "UIImageNibPlaceholder",
            vec![
                (
                    "UIResourceName",
                    text(&format!("storyboard_test_arrow_{}.png", std::process::id())),
                ),
                ("UIImageWidth", Held::Double(1.0)),
                ("UIImageHeight", Held::Double(1.0)),
            ],
        );
        std::fs::remove_file(&path).unwrap();
        if image != 0 || image_folder() == folder {
            break;
        }
    }
    assert_ne!(image, 0, "the placeholder becomes the picture");
    assert_eq!(string::describe_class_of(image), "UIImage");
    assert_eq!(
        call::<Size>(image, "size"),
        Size {
            width: 8.0,
            height: 4.0
        }
    );
    let missing = decoded(
        "UIImageNibPlaceholder",
        vec![("UIResourceName", text("storyboard_test_nothing.png"))],
    );
    assert_eq!(missing, 0, "a picture the app doesn't have is nil");

    let view = decoded(
        "UIImageView",
        vec![
            ("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 16.0, 8.0))),
            ("UIImage", Held::Object(image)),
            ("UIHighlightedImage", Held::Object(image)),
            ("UIUserInteractionDisabled", Held::Bool(true)),
        ],
    );
    assert_eq!(runtime::send(view, "image", &[]), image);
    assert_eq!(runtime::send(view, "highlightedImage", &[]), image);
    assert!(!flag(view, "isUserInteractionEnabled"));
    let touchable = decoded("UIImageView", vec![("UIUserInteractionDisabled", Held::Bool(false))]);
    assert!(
        flag(touchable, "isUserInteractionEnabled"),
        "the nib can turn touches on"
    );
}

/// Decodes RGBA floats, legacy `NSRGB`/`NSWhite` text, white floats, and named system colors.
#[own_test]
fn colours_read_their_parts_from_coder() {
    setup();
    let parts = decoded(
        "UIColor",
        vec![
            ("UIColorComponentCount", Held::Integer(4)),
            ("UIRed", Held::Double(0.5)),
            ("UIGreen", Held::Double(0.25)),
            ("UIBlue", Held::Double(0.75)),
            ("UIAlpha", Held::Double(0.5)),
            ("NSRGB", Held::Object(data::make(b"0.5 0.25 0.75"))),
        ],
    );
    assert_eq!(parts_of(parts), [0.5, 0.25, 0.75, 0.5]);
    let rgb_only = decoded("UIColor", vec![("NSRGB", Held::Object(data::make(b"0.1 0.2 0.3\0")))]);
    assert_eq!(parts_of(rgb_only), [0.1, 0.2, 0.3, 1.0]);
    let white = decoded(
        "UIColor",
        vec![("UIWhite", Held::Double(0.75)), ("UIAlpha", Held::Double(1.0))],
    );
    assert_eq!(parts_of(white), [0.75, 0.75, 0.75, 1.0]);
    let white_text = decoded("UIColor", vec![("NSWhite", Held::Object(data::make(b"0.5")))]);
    assert_eq!(parts_of(white_text), [0.5, 0.5, 0.5, 1.0]);
    let clear = decoded(
        "UIColor",
        vec![
            ("UISystemColorName", text("clearColor")),
            ("UIWhite", Held::Double(0.0)),
            ("UIAlpha", Held::Double(0.0)),
        ],
    );
    assert_eq!(parts_of(clear), [0.0, 0.0, 0.0, 0.0]);
    let named_only = decoded("UIColor", vec![("UISystemColorName", text("whiteColor"))]);
    assert_eq!(parts_of(named_only), [1.0, 1.0, 1.0, 1.0]);
}
