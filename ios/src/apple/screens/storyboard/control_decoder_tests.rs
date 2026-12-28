//! Unit tests for scroll view, text input, button, spinner, slider, web view, and table decoding.
//!
//! Used by `cargo test` via `super::control_decoder_tests`. Exercises `super::control_decoders`
//! using the map-backed coder and stand-in nib helpers in `super::test_support`.
//!
//! Main parts, in order: layout-counter helper for button decoding, scroll and text decoder tests,
//! button and control decoder tests, and table prototype cell tests.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::coder::is_kind_of;
use super::test_support::{
    array, call, decoded, fake_nib, flag, nib_loads, plain_view, setup, text, text_of, Held, GAME_SETTERS,
};
use super::TEST_NIB_CLASS;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls::Insets;
use crate::apple::screens::views::view_state;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, lock, Id, Sel};

static CODER_LAYOUTS: AtomicUsize = AtomicUsize::new(0);

extern "C" fn coder_button_layout(this: Id, selector: Sel) {
    CODER_LAYOUTS.fetch_add(1, Ordering::SeqCst);
    let class = runtime::class_named("UIButton"); // before taking the lock: it locks too
    let implementation = lock().lookup(class, selector).unwrap();
    unsafe { std::mem::transmute::<usize, extern "C" fn(Id, Sel)>(implementation)(this, selector) }
}

/// Decodes scroll view paging, bouncing, indicators, content size, zoom, and delegate.
#[own_test]
fn scroll_view_reads_its_scrolling_from_coder() {
    setup();
    let delegate = runtime::send(
        runtime::send(runtime::class_named("NSObject"), "alloc", &[]),
        "init",
        &[],
    );
    let scroll = decoded(
        "UIScrollView",
        vec![
            ("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 320.0, 100.0))),
            ("UIPagingEnabled", Held::Bool(true)),
            ("UIAlwaysBounceHorizontal", Held::Bool(true)),
            ("UIShowsHorizontalScrollIndicator", Held::Bool(false)),
            ("UIBounceEnabled", Held::Bool(false)),
            (
                "UIContentSize",
                Held::Size(Size {
                    width: 960.0,
                    height: 100.0,
                }),
            ),
            ("UIMaximumZoomScale", Held::Double(2.0)),
            ("UIDelegate", Held::Object(delegate)),
        ],
    );
    assert!(flag(scroll, "isPagingEnabled"));
    assert!(flag(scroll, "alwaysBounceHorizontal"));
    assert!(!flag(scroll, "showsHorizontalScrollIndicator"));
    assert!(!flag(scroll, "bounces"));
    assert_eq!(
        call::<Size>(scroll, "contentSize"),
        Size {
            width: 960.0,
            height: 100.0
        }
    );
    assert_eq!(call::<f64>(scroll, "maximumZoomScale"), 2.0);
    assert_eq!(runtime::send(scroll, "delegate", &[]), delegate);
    let plain = decoded("UIScrollView", vec![("UIScrollDisabled", Held::Bool(true))]);
    assert!(!flag(plain, "isScrollEnabled"));
    assert!(!flag(plain, "isPagingEnabled") && flag(plain, "bounces") && flag(plain, "showsVerticalScrollIndicator"));
}

/// Decodes `UITextField` and `UITextView` text, appearance, and keyboard input traits.
#[own_test]
fn text_fields_and_text_views_read_their_text_from_coder() {
    setup();
    let white = decoded(
        "UIColor",
        vec![("UIWhite", Held::Double(1.0)), ("UIAlpha", Held::Double(1.0))],
    );
    let font = decoded(
        "UIFont",
        vec![
            ("UIFontName", text("Philosopher")),
            ("UIFontPointSize", Held::Double(20.0)),
        ],
    );
    let field = decoded(
        "UITextField",
        vec![
            ("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 200.0, 30.0))),
            ("UIText", text("Merlin")),
            ("UITextColor", Held::Object(white)),
            ("UIFont", Held::Object(font)),
            ("UITextAlignment", Held::Integer(1)),
            ("UIPlaceholder", text("Name")),
            ("UIBorderStyle", Held::Integer(3)),
            ("UIClearButtonMode", Held::Integer(3)),
            ("UIClearsOnBeginEditing", Held::Bool(true)),
            ("UIMinimumFontSize", Held::Double(14.0)),
            ("UIAdjustsFontSizeToFit", Held::Bool(true)),
            ("UIAutocapitalizationType", Held::Integer(1)),
            ("UIAutocorrectionType", Held::Integer(1)),
            ("UIKeyboardType", Held::Integer(7)),
            ("UIReturnKeyType", Held::Integer(9)),
            ("UIEnablesReturnKeyAutomatically", Held::Bool(true)),
            ("UISecureTextEntry", Held::Bool(true)),
        ],
    );
    assert_eq!(text_of(field, "text"), "Merlin");
    assert_eq!(runtime::send(field, "textColor", &[]), white);
    assert_eq!(runtime::send(field, "font", &[]), font);
    assert_eq!(text_of(field, "placeholder"), "Name");
    for (getter, value) in [
        ("textAlignment", 1),
        ("borderStyle", 3),
        ("clearButtonMode", 3),
        ("autocapitalizationType", 1),
        ("autocorrectionType", 1),
        ("keyboardType", 7),
        ("returnKeyType", 9),
    ] {
        assert_eq!(call::<isize>(field, getter), value, "{getter}");
    }
    assert!(flag(field, "clearsOnBeginEditing") && flag(field, "adjustsFontSizeToFitWidth"));
    assert!(flag(field, "enablesReturnKeyAutomatically") && flag(field, "isSecureTextEntry"));
    assert_eq!(call::<f64>(field, "minimumFontSize"), 14.0);

    let view = decoded(
        "UITextView",
        vec![
            ("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 200.0, 80.0))),
            ("UIText", text("An offer")),
            ("UIFont", Held::Object(font)),
            ("UITextColor", Held::Object(white)),
            ("UITextAlignment", Held::Integer(2)),
            ("UIEditable", Held::Bool(false)),
        ],
    );
    assert_eq!(text_of(view, "text"), "An offer");
    assert_eq!(runtime::send(view, "font", &[]), font);
    assert_eq!(runtime::send(view, "textColor", &[]), white);
    assert_eq!(call::<isize>(view, "textAlignment"), 2);
    assert!(!flag(view, "isEditable"));
}

/// Decodes button type, edge insets, title line break, and `UIRoundedRectButton`.
#[own_test]
fn button_reads_its_type_insets_and_line_break_from_coder() {
    setup();
    let insets = |top, left, bottom, right| Insets {
        top,
        left,
        bottom,
        right,
    };
    let button = decoded(
        "UIButton",
        vec![
            ("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 100.0, 40.0))),
            ("UIButtonType", Held::Integer(1)),
            ("UIContentEdgeInsets", Held::Insets(insets(0.0, 10.0, 0.0, 0.0))),
            ("UITitleEdgeInsets", Held::Insets(insets(2.0, 0.0, 0.0, 0.0))),
            ("UIImageEdgeInsets", Held::Insets(insets(0.0, 0.0, 0.0, 4.0))),
            ("UILineBreakMode", Held::Integer(0)),
        ],
    );
    assert_eq!(call::<isize>(button, "buttonType"), 1);
    assert_eq!(call::<Insets>(button, "contentEdgeInsets"), insets(0.0, 10.0, 0.0, 0.0));
    assert_eq!(call::<Insets>(button, "titleEdgeInsets"), insets(2.0, 0.0, 0.0, 0.0));
    assert_eq!(call::<Insets>(button, "imageEdgeInsets"), insets(0.0, 0.0, 0.0, 4.0));
    assert_eq!(
        call::<isize>(runtime::send(button, "titleLabel", &[]), "lineBreakMode"),
        0
    );
    assert!(
        runtime::existing_class("UIRoundedRectButton", false).is_some(),
        "UIRoundedRectButton exists"
    );
    let rounded = decoded("UIRoundedRectButton", vec![("UIButtonType", Held::Integer(1))]);
    assert!(is_kind_of(rounded, "UIButton"));
    assert_eq!(call::<isize>(rounded, "buttonType"), 1);
}

/// Reads both modern and legacy nib keys for `reversesTitleShadowWhenHighlighted`.
#[own_test]
fn button_reads_either_name_of_its_shadow_reversing() {
    setup();
    let newer = decoded(
        "UIButton",
        vec![("UIReversesTitleShadowWhenHighlighted", Held::Bool(true))],
    );
    let older = decoded("UIButton", vec![("UIReversesTitleShadowOnHighlight", Held::Bool(true))]);
    let plain = decoded("UIButton", vec![]);
    assert!(flag(newer, "reversesTitleShadowWhenHighlighted"));
    assert!(
        flag(older, "reversesTitleShadowWhenHighlighted"),
        "the older name is read too"
    );
    assert!(!flag(plain, "reversesTitleShadowWhenHighlighted"));
}

/// Verifies decoders dispatch setters by message when UIKit lets subclasses override them.
#[own_test]
fn decoders_send_the_setters_game_can_override() {
    setup();
    let button = decoded(
        "StoryboardTestGameButton",
        vec![("UIShowsTouchWhenHighlighted", Held::Bool(true))],
    );
    let field = decoded("StoryboardTestGameField", vec![("UIText", text("Merlin"))]);
    let heard = |object: Id| -> Vec<&str> {
        GAME_SETTERS
            .lock()
            .unwrap()
            .iter()
            .filter(|(id, ..)| *id == object)
            .map(|&(_, name, _)| name)
            .collect()
    };
    assert_eq!(heard(button), ["setShowsTouchWhenHighlighted:"]);
    assert_eq!(heard(field), ["setText:"]);
}

/// Decodes activity indicator, slider, and web view archived attributes.
#[own_test]
fn spinners_sliders_and_web_views_read_their_settings_from_coder() {
    setup();
    let red = runtime::send(runtime::class_named("UIColor"), "redColor", &[]);
    let spinner = decoded(
        "UIActivityIndicatorView",
        vec![
            ("UIActivityIndicatorViewStyle", Held::Integer(2)),
            ("UIHidesWhenStopped", Held::Bool(false)),
            ("UIAnimating", Held::Bool(true)),
            ("UITintColor", Held::Object(red)),
        ],
    );
    assert_eq!(call::<isize>(spinner, "activityIndicatorViewStyle"), 2);
    assert!(!flag(spinner, "hidesWhenStopped"));
    assert!(flag(spinner, "isAnimating"));
    assert_eq!(runtime::send(spinner, "color", &[]), red);

    let slider = decoded(
        "UISlider",
        vec![
            ("UIValue", Held::Double(5.0)),
            ("UIMinValue", Held::Double(1.0)),
            ("UIMaxValue", Held::Double(20.0)),
        ],
    );
    assert_eq!(
        (
            call::<f32>(slider, "value"),
            call::<f32>(slider, "minimumValue"),
            call::<f32>(slider, "maximumValue")
        ),
        (5.0, 1.0, 20.0)
    );
    assert!(flag(slider, "isContinuous"), "continuous unless the nib says not");
    assert!(is_kind_of(slider, "UIControl"));

    let delegate = runtime::send(
        runtime::send(runtime::class_named("NSObject"), "alloc", &[]),
        "init",
        &[],
    );
    let web = decoded(
        "UIWebView",
        vec![
            ("UIScalesPageToFit", Held::Bool(true)),
            ("UIDelegate", Held::Object(delegate)),
        ],
    );
    assert!(flag(web, "scalesPageToFit"));
    assert_eq!(runtime::send(web, "delegate", &[]), delegate);
}

/// Decodes button per-state titles, colors, images, font, and title shadow offset.
#[own_test]
fn button_reads_its_content_per_state_from_coder() {
    setup();
    let white = decoded(
        "UIColor",
        vec![("UIWhite", Held::Double(1.0)), ("UIAlpha", Held::Double(1.0))],
    );
    let black = decoded(
        "UIColor",
        vec![("UIWhite", Held::Double(0.0)), ("UIAlpha", Held::Double(1.0))],
    );
    let picture = runtime::send(runtime::class_named("UIImage"), "alloc", &[]);
    let normal = decoded(
        "UIButtonContent",
        vec![
            ("UITitle", text("Play")),
            ("UITitleColor", Held::Object(white)),
            ("UIShadowColor", Held::Object(black)),
        ],
    );
    let highlighted = decoded(
        "UIButtonContent",
        vec![
            ("UIImage", Held::Object(picture)),
            ("UIBackgroundImage", Held::Object(picture)),
            ("UITitleColor", Held::Object(black)),
        ],
    );
    let content = collections::dictionary_from(&[
        (collections::number_int(0), normal),
        (collections::number_int(1), highlighted),
    ]);
    let font = decoded(
        "UIFont",
        vec![
            ("UIFontName", text("Philosopher")),
            ("UIFontPointSize", Held::Double(15.0)),
        ],
    );
    let button = decoded(
        "UIButton",
        vec![
            ("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 50.0, 50.0))),
            ("UICenter", Held::Point(Point { x: 59.0, y: 156.0 })),
            ("UIButtonStatefulContent", Held::Object(content)),
            ("UIAdjustsImageWhenHighlighted", Held::Bool(false)),
            ("UIFont", Held::Object(font)),
            (
                "UITitleShadowOffset",
                Held::Size(Size {
                    width: 1.0,
                    height: 1.0,
                }),
            ),
        ],
    );
    assert_eq!(call::<Rect>(button, "frame"), Rect::new(34.0, 131.0, 50.0, 50.0));
    assert_eq!(string::get(runtime::send(button, "titleForState:", &[0])), "Play");
    assert_eq!(runtime::send(button, "titleColorForState:", &[0]), white);
    assert_eq!(runtime::send(button, "titleColorForState:", &[1]), black);
    assert_eq!(runtime::send(button, "titleShadowColorForState:", &[0]), black);
    assert_eq!(runtime::send(button, "imageForState:", &[1]), picture);
    assert_eq!(runtime::send(button, "backgroundImageForState:", &[1]), picture);
    assert!(!flag(button, "adjustsImageWhenHighlighted"));
    let label = runtime::send(button, "titleLabel", &[]);
    assert_eq!(runtime::send(label, "font", &[]), font);
    assert_eq!(
        call::<Size>(label, "shadowOffset"),
        Size {
            width: 1.0,
            height: 1.0
        }
    );
    assert!(flag(button, "isUserInteractionEnabled"), "buttons take touches");
}

/// Defers `-layoutSubviews` while decoding a selected button with stateful content.
#[own_test]
fn decoded_selected_button_is_not_laid_out_during_its_init() {
    setup();
    let class = define_class("StoryboardTestLayoutButton", "UIButton", 16);
    methods(class, &[("layoutSubviews", coder_button_layout as usize)]);
    let selected = decoded("UIButtonContent", vec![("UITitle", text("On"))]);
    let content = collections::dictionary_from(&[(collections::number_int(4), selected)]);
    let before = CODER_LAYOUTS.load(Ordering::SeqCst);
    let button = decoded(
        "StoryboardTestLayoutButton",
        vec![
            ("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 80.0, 30.0))),
            ("UISelected", Held::Bool(true)),
            ("UIButtonStatefulContent", Held::Object(content)),
        ],
    );
    assert_eq!(
        CODER_LAYOUTS.load(Ordering::SeqCst),
        before,
        "no layout inside initWithCoder:"
    );
    runtime::send(button, "layoutIfNeeded", &[]);
    assert_eq!(CODER_LAYOUTS.load(Ordering::SeqCst), before + 1, "marked for layout");
    assert_eq!(
        string::get(runtime::send(runtime::send(button, "titleLabel", &[]), "text", &[])),
        "On"
    );
}

/// Registers storyboard table prototype nibs and dequeues fresh decoded cells with externals.
#[own_test]
fn table_makes_cells_from_its_prototypes() {
    setup();
    fake_nib("TestCharacterCell", |_owner, _external| {
        let label = |text_shown: &str, y: f64| {
            decoded(
                "UILabel",
                vec![
                    ("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 40.0, 20.0))),
                    ("UICenter", Held::Point(Point { x: 30.0, y })),
                    ("UIText", text(text_shown)),
                ],
            )
        };
        let content = plain_view(240.0, 44.0);
        let cell = decoded(
            "UITableViewCell",
            vec![
                ("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 240.0, 44.0))),
                ("UICenter", Held::Point(Point { x: 120.0, y: 22.0 })),
                ("UISubviews", array(&[content])),
                ("UIReuseIdentifier", text("characterCell")),
                ("UITableViewCellStyle", Held::Integer(3)),
                ("UIContentView", Held::Object(content)),
                ("UITextLabel", Held::Object(label("Title", 14.0))),
                ("UIDetailTextLabel", Held::Object(label("Subtitle", 33.0))),
            ],
        );
        vec![cell]
    });
    let nib = runtime::send(
        runtime::class_named(TEST_NIB_CLASS),
        "nibWithNibName:bundle:",
        &[string::make("TestCharacterCell"), 0],
    );
    let externals = collections::dictionary_from(&[]);
    let table = decoded(
        "UITableView",
        vec![
            ("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 240.0, 174.0))),
            ("UICenter", Held::Point(Point { x: 120.0, y: 87.0 })),
            (
                "UITableViewCellPrototypeNibs",
                Held::Object(collections::dictionary_from(&[(string::make("characterCell"), nib)])),
            ),
            (
                "UITableViewCellPrototypeNibExternalObjects",
                Held::Object(collections::dictionary_from(&[(
                    string::make("characterCell"),
                    externals,
                )])),
            ),
        ],
    );
    let cell = runtime::send(
        table,
        "dequeueReusableCellWithIdentifier:",
        &[string::make("characterCell")],
    );
    assert!(cell != 0, "a cell from the prototype");
    assert_eq!(text_of(runtime::send(cell, "textLabel", &[]), "text"), "Title");
    assert_eq!(text_of(runtime::send(cell, "detailTextLabel", &[]), "text"), "Subtitle");
    assert_eq!(text_of(cell, "reuseIdentifier"), "characterCell");
    let content = runtime::send(cell, "contentView", &[]);
    assert!(
        view_state(cell).subviews.contains(&content),
        "its content view is inside it"
    );
    assert_eq!(
        view_state(runtime::send(cell, "textLabel", &[])).superview,
        content,
        "its labels are in the content view"
    );
    let loads = nib_loads("TestCharacterCell");
    assert_eq!(loads.len(), 1);
    assert_eq!(loads[0].external, externals, "the prototype's external objects");
    let other = runtime::send(
        table,
        "dequeueReusableCellWithIdentifier:forIndexPath:",
        &[string::make("characterCell"), 0],
    );
    assert!(other != 0 && other != cell, "each dequeue makes a new cell");
    assert_eq!(
        runtime::send(table, "dequeueReusableCellWithIdentifier:", &[string::make("nothing")]),
        0
    );
}

/// Skips nil cell subview entries and verifies `UITableViewLabel` and `UITableViewCellContentView`.
#[own_test]
fn cell_nibs_name_uikits_own_cell_classes() {
    setup();
    let without = decoded(
        "UITableViewCell",
        vec![
            ("UIBounds", Held::Rect(Rect::new(0.0, 0.0, 240.0, 44.0))),
            ("UIDetailTextLabel", Held::Object(0)),
        ],
    );
    assert!(without != 0);
    for name in ["UITableViewLabel", "UITableViewCellContentView"] {
        assert!(runtime::existing_class(name, false).is_some(), "{name}");
    }
    let label = decoded("UITableViewLabel", vec![("UIText", text("Subtitle"))]);
    assert_eq!(text_of(label, "text"), "Subtitle");
}
