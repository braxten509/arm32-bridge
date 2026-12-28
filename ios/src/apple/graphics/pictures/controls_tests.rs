//! Unit tests for UIKit labels, buttons, progress bars, and animated image views.
//!
//! Run under `cargo test` for `crate::apple::graphics::pictures`. Uses `super::{cache, resolve,
//! snapshot, test_support, types, walk}`, `crate::apple::core_data::{collections, progress,
//! run_loop, string}`, and `crate::apple::graphics::{animation, drawing, geometry, layers}`.
//!
//! Also uses `crate::apple::shared::object`, `crate::apple_objects::runtime`, and
//! `crate::fw::{controls, uikit}`.
//!
//! Main parts, in order: multi-window text retention and custom/plain label tests, button state/
//! layout/attributed-title/darkening tests, progress bar tests, and `animationImages` tests.

use crate::doors::graphics as doors;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use super::cache::Classes;
use super::resolve::{color_path, pixels_per_point, resolve, screen_pictures, IMAGE_PREFIX};
use super::snapshot::snapshot;
use super::test_support::{
    at, button_pictures, first_pixel, new_view, rect, send_struct, setup, white_picture, window, TEXT_FILES,
};
use super::types::{with_sampling, Sampling, Shown};
use super::walk::{flatten, frames};
use crate::apple::core_data::{collections, progress, string};
use crate::apple::graphics::drawing::{self, TextLook};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::{animation, layers};
use crate::apple::screens::controls::{self, Insets};
use crate::apple::screens::views::{image_info, make_image, ImageInfo};
use crate::apple::shared::object;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Text on two windows at once keeps every file while both show it,
/// however many labels there are between them.
#[own_test]
fn text_on_every_window_keeps_its_files() {
    setup();
    let _files = TEXT_FILES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let windows: Vec<Id> = [200, 57]
        .iter()
        .enumerate()
        .map(|(window_index, &count)| {
            let window = new_view("UIWindow", rect(0.0, 0.0, 568.0, 320.0));
            for label_index in 0..count {
                let label = new_view(
                    "UILabel",
                    rect(
                        (label_index % 50) as f64 * 10.0,
                        (label_index / 50) as f64 * 10.0,
                        8.0,
                        8.0,
                    ),
                );
                runtime::send(
                    label,
                    "setText:",
                    &[string::make(&format!("{window_index}.{label_index}"))],
                );
                runtime::send(window, "addSubview:", &[label]);
            }
            window
        })
        .collect();
    let shown = screen_pictures(&windows, &Classes::find());
    assert_eq!(shown.len(), 257);
    let gone: Vec<&str> = shown
        .iter()
        .map(|picture| picture.path.as_str())
        .filter(|path| !std::path::Path::new(path).exists())
        .collect();
    assert!(gone.is_empty(), "{} shown labels lost their files", gone.len());
}

/// A label whose class draws its own text (SpellCraft's price labels
/// draw a coin, then `[super drawTextInRect:]`) is drawn by the display
/// pass into its layer, coin and text, and has no separate text
/// picture (the text would show twice). Plain labels keep the picture.
#[own_test]
fn labels_that_draw_their_own_text_draw_into_their_layer() {
    setup();
    extern "C" fn draw_text(this: Id, selector: Sel, area: Rect) {
        drawing::test_fill(rect(area.origin.x, area.origin.y, 2.0, 2.0), [1.0, 0.0, 0.0, 1.0]);
        let plain = new_view("UILabel", rect(0.0, 0.0, 1.0, 1.0));
        let implementation = runtime::imp_for(plain, selector).expect("UILabel's own drawTextInRect:");
        let own: extern "C" fn(Id, Sel, Rect) = unsafe { std::mem::transmute(implementation) };
        own(this, selector, area);
    }
    let class = object::define_class("G32CoinLabel", "UILabel", 16);
    object::methods(class, &[("drawTextInRect:", draw_text as usize)]);
    let white = runtime::send(runtime::class_named("UIColor"), "whiteColor", &[]);
    let make = |class: &str| {
        let label = new_view(class, rect(0.0, 0.0, 40.0, 10.0));
        runtime::send(label, "setText:", &[string::make("30")]);
        runtime::send(label, "setTextColor:", &[white]);
        label
    };
    let (coin, plain) = (make("G32CoinLabel"), make("UILabel"));
    doors::display_tree(coin);
    doors::display_tree(plain);
    let contents = layers::contents(runtime::send(coin, "layer", &[]));
    assert_ne!(contents, 0, "the coin label's drawing is its layer's contents");
    let pixels = drawing::straight_pixels(contents).unwrap();
    assert_eq!(pixels[..4], [255, 0, 0, 255], "the coin");
    let width = drawing::cg_size(contents).unwrap().0;
    let text = pixels
        .chunks(4)
        .enumerate()
        .filter(|(i, pixel)| i % width > width / 4 && pixel[3] > 0)
        .count();
    assert!(text > 0, "the text is drawn after the coin");
    assert!(
        snapshot(coin, &Classes::find(), 0)
            .pictures
            .iter()
            .all(|shown| shown.text.is_none()),
        "no second text picture"
    );
    assert_eq!(
        layers::contents(runtime::send(plain, "layer", &[])),
        0,
        "a plain label isn't drawn"
    );
    assert!(snapshot(plain, &Classes::find(), 0)
        .pictures
        .iter()
        .any(|shown| shown.text.is_some()));
}

/// A `UILabel` shows its text: a picture over its bounds drawn from its
/// text, font, colours, alignment and lines, made into a file at the
/// screen's pixels when shown. A label with no text shows nothing.
#[own_test]
fn labels_show_their_text() {
    setup();
    let label = new_view("UILabel", rect(10.0, 20.0, 100.0, 30.0));
    runtime::send(label, "setText:", &[string::make("Score")]);
    runtime::send(
        label,
        "setTextColor:",
        &[runtime::send(runtime::class_named("UIColor"), "redColor", &[])],
    );
    runtime::send(
        label,
        "setShadowColor:",
        &[runtime::send(runtime::class_named("UIColor"), "blackColor", &[])],
    );
    runtime::send(label, "setTextAlignment:", &[1]);
    runtime::send(label, "setFont:", &[controls::font("Helvetica-Bold", 12.0)]);
    let pictures = flatten(&window(vec![snapshot(label, &Classes::find(), 0)]));
    assert_eq!(pictures.len(), 1, "{pictures:?}");
    assert_eq!(
        (at(&pictures[0], 0.0, 0.0), pictures[0].area),
        ((10.0, 20.0), (100.0, 30.0))
    );
    let look = pictures[0].text.clone().expect("the label's text");
    assert_eq!(
        look,
        TextLook {
            text: "Score".into(),
            font: ("Helvetica-Bold".into(), 12.0),
            color: [1.0, 0.0, 0.0, 1.0],
            shadow: Some(([0.0, 0.0, 0.0, 1.0], (0.0, -1.0))),
            alignment: 1,
            line_break: 4,
            lines: 1,
            size: (100.0, 30.0),
            minimum_font_size: None,
            rich: None,
        }
    );
    let _files = TEXT_FILES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let shown = resolve(pictures);
    let scale = pixels_per_point();
    let made = image::image_dimensions(&shown[0].path).expect("a picture file");
    assert_eq!(made, ((100.0 * scale).ceil() as u32, (30.0 * scale).ceil() as u32));
    runtime::send(label, "setText:", &[0]);
    assert!(snapshot(label, &Classes::find(), 0).pictures.is_empty());
}

/// A `UIButton` lays out its state background, icon, and title subviews with insets.
///
/// Stretchable backgrounds keep their caps, icon and title sit centred inside content insets and
/// shift by their own edge insets, and hiding the `titleLabel` hides the title.
#[own_test]
fn buttons_show_their_state_pictures_and_title() {
    setup();
    let picture = |w: u32, h: u32, caps| {
        make_image(ImageInfo {
            path: format!("/nowhere/{w}x{h}.png"),
            pixels: (w, h),
            scale: 1.0,
            caps,
            ..Default::default()
        })
    };
    let (background, pressed, icon) = (
        picture(20, 20, Some([5.0; 4])),
        picture(20, 21, None),
        picture(20, 10, None),
    );
    let color = |name: &str| runtime::send(runtime::class_named("UIColor"), name, &[]);
    let button = new_view("UIButton", rect(0.0, 0.0, 100.0, 40.0));
    runtime::send(button, "setBackgroundImage:forState:", &[background, 0]);
    runtime::send(button, "setBackgroundImage:forState:", &[pressed, 1]);
    runtime::send(button, "setImage:forState:", &[icon, 0]);
    runtime::send(button, "setTitle:forState:", &[string::make("Go"), 0]);
    runtime::send(button, "setTitleColor:forState:", &[color("redColor"), 0]);
    runtime::send(button, "setTitleColor:forState:", &[color("whiteColor"), 1]);
    runtime::send(button, "setTitleShadowColor:forState:", &[color("blackColor"), 0]);
    send_struct(
        runtime::send(button, "titleLabel", &[]),
        "setShadowOffset:",
        Size {
            width: 1.0,
            height: 1.0,
        },
    );
    let shown = || button_pictures(button);
    let found = shown();
    assert_eq!(found.len(), 3, "{found:?}");
    assert_eq!(
        (&found[0].path, found[0].rect, found[0].caps),
        (
            &format!("{IMAGE_PREFIX}{background:x}"),
            rect(0.0, 0.0, 100.0, 40.0),
            Some([5.0; 4])
        )
    );
    let (image, title) = (&found[1], &found[2]);
    assert_eq!(
        (&image.path, image.rect.size, image.rect.origin.y),
        (
            &format!("{IMAGE_PREFIX}{icon:x}"),
            Size {
                width: 20.0,
                height: 10.0
            },
            15.0
        )
    );
    let look = title.text.clone().expect("the title");
    assert_eq!(
        (look.text.as_str(), look.color, look.shadow, look.lines),
        ("Go", [1.0, 0.0, 0.0, 1.0], Some(([0.0, 0.0, 0.0, 1.0], (1.0, 1.0))), 1)
    );
    assert_eq!(look.size, (title.rect.size.width, title.rect.size.height));
    assert!(
        title.rect.size.width > 10.0 && title.rect.size.height > 15.0,
        "{:?}",
        title.rect
    );
    // Side by side, together in the middle both ways.
    let middle = |found: &[Shown]| (found[1].rect.origin.x + found[2].rect.origin.x + found[2].rect.size.width) / 2.0;
    assert_eq!(image.rect.origin.x + 20.0, title.rect.origin.x);
    assert!((middle(&found) - 50.0).abs() < 1e-9, "{found:?}");
    assert!(
        (title.rect.origin.y + title.rect.size.height / 2.0 - 20.0).abs() < 1e-9,
        "{:?}",
        title.rect
    );
    // Pressed: its own background (not stretchable) and title colour.
    runtime::send(button, "setHighlighted:", &[1]);
    let found = shown();
    assert_eq!(
        (&found[0].path, found[0].caps),
        (&format!("{IMAGE_PREFIX}{pressed:x}"), None)
    );
    assert_eq!(found[2].text.as_ref().unwrap().color, [1.0, 1.0, 1.0, 1.0]);
    runtime::send(button, "setHighlighted:", &[0]);
    // Content insets move the content's middle; the title's own move only it (half, centred).
    send_struct(
        button,
        "setContentEdgeInsets:",
        Insets {
            top: 0.0,
            left: 20.0,
            bottom: 0.0,
            right: 0.0,
        },
    );
    let found = shown();
    assert!((middle(&found) - 60.0).abs() < 1e-9, "{found:?}");
    send_struct(
        button,
        "setTitleEdgeInsets:",
        Insets {
            top: 0.0,
            left: 10.0,
            bottom: 0.0,
            right: 0.0,
        },
    );
    let moved = shown();
    assert_eq!(
        (moved[1].rect, moved[2].rect.origin.x),
        (found[1].rect, found[2].rect.origin.x + 5.0)
    );
    // Left aligned content starts at the content's left.
    runtime::send(button, "setContentHorizontalAlignment:", &[1]);
    assert_eq!(shown()[1].rect.origin.x, 20.0);
    // The game hides the title label: no title shown.
    runtime::send(runtime::send(button, "titleLabel", &[]), "setHidden:", &[1]);
    assert_eq!(shown().len(), 2);
    // No title and no pictures: nothing.
    let plain = new_view("UIButton", rect(0.0, 0.0, 100.0, 40.0));
    assert!(button_pictures(plain).is_empty());
}

/// A press may last one frame, and picture files are made on their own
/// thread: the pictures a pressed button would show of its own (not the
/// normal ones drawn darker) have their files started while it is shown
/// unpressed, so the first press doesn't show the button without them.
#[own_test]
fn shown_buttons_own_pressed_pictures_are_made_beforehand() {
    setup();
    let picture = |caps| {
        make_image(ImageInfo {
            path: "/nowhere/pressed.png".to_string(),
            pixels: (20, 20),
            scale: 1.0,
            orientation: 1,
            caps,
            ..Default::default()
        })
    };
    let started = |image: Id| {
        let info = image_info(image).unwrap();
        info.parts_started.load(Ordering::Relaxed) || info.picture_started.load(Ordering::Relaxed)
    };
    let (normal, pressed_background, pressed_icon) = (picture(Some([5.0; 4])), picture(Some([5.0; 4])), picture(None));
    let button = new_view("UIButton", rect(0.0, 0.0, 100.0, 40.0));
    runtime::send(button, "setBackgroundImage:forState:", &[normal, 0]);
    runtime::send(button, "setBackgroundImage:forState:", &[pressed_background, 1]);
    runtime::send(button, "setImage:forState:", &[pressed_icon, 1]);
    assert!(!started(pressed_background) && !started(pressed_icon));
    snapshot(button, &Classes::find(), 0);
    assert!(started(pressed_background), "the pressed background's parts");
    assert!(started(pressed_icon), "the pressed picture's file");
}

/// A title given only as an attributed string is drawn with its text,
/// font and colour.
#[own_test]
fn buttons_draw_their_attributed_titles() {
    setup();
    let red = runtime::send(runtime::class_named("UIColor"), "redColor", &[]);
    let font = controls::font("Helvetica-Bold", 20.0);
    let attributes = collections::dictionary_from(&[(string::make("NSFont"), font), (string::make("NSColor"), red)]);
    let class = runtime::class_named("NSAttributedString");
    assert_ne!(class, 0, "no NSAttributedString");
    let title = runtime::send(
        runtime::send(class, "alloc", &[]),
        "initWithString:attributes:",
        &[string::make("Go"), attributes],
    );
    let button = new_view("UIButton", rect(0.0, 0.0, 100.0, 40.0));
    runtime::send(button, "setAttributedTitle:forState:", &[title, 0]);
    let found = button_pictures(button);
    let look = found
        .iter()
        .find_map(|shown| shown.text.clone())
        .expect("the title drawn");
    assert_eq!(
        (look.text.as_str(), look.font, look.color),
        ("Go", ("Helvetica-Bold".into(), 20.0), [1.0, 0.0, 0.0, 1.0])
    );
}

/// Content alignment Fill (3) stretches the picture over the content
/// area (less its insets) that way; the other way it keeps its size.
#[own_test]
fn filled_button_content_stretches_picture() {
    setup();
    let icon = make_image(ImageInfo {
        path: "/nowhere/20x10.png".into(),
        pixels: (20, 10),
        scale: 1.0,
        ..Default::default()
    });
    let button = new_view("UIButton", rect(0.0, 0.0, 100.0, 40.0));
    runtime::send(button, "setImage:forState:", &[icon, 0]);
    runtime::send(button, "setContentVerticalAlignment:", &[3]);
    let image_rect = || button_pictures(button)[0].rect;
    assert_eq!(image_rect(), rect(40.0, 0.0, 20.0, 40.0));
    runtime::send(button, "setContentHorizontalAlignment:", &[3]);
    send_struct(
        button,
        "setImageEdgeInsets:",
        Insets {
            top: 2.0,
            left: 4.0,
            bottom: 6.0,
            right: 8.0,
        },
    );
    assert_eq!(image_rect(), rect(4.0, 2.0, 88.0, 32.0));
}

/// A progress bar shows its track over its bounds and the part done
/// from the left, in their colours (or pictures); its progress stays
/// between 0 and 1.
#[own_test]
fn progress_bars_show_how_far_along_they_are() {
    setup();
    assert_ne!(runtime::class_named("UIProgressView"), 0, "no UIProgressView");
    let bar = new_view("UIProgressView", rect(0.0, 0.0, 100.0, 9.0));
    send_struct(bar, "setProgress:", 0.25f32);
    runtime::send(
        bar,
        "setProgressTintColor:",
        &[runtime::send(runtime::class_named("UIColor"), "redColor", &[])],
    );
    let shown = || {
        snapshot(bar, &Classes::find(), 0)
            .pictures
            .iter()
            .map(|picture| (picture.path.clone(), picture.rect))
            .collect::<Vec<_>>()
    };
    let track = color_path(progress::TRACK);
    assert_eq!(
        shown(),
        [
            (track.clone(), rect(0.0, 0.0, 100.0, 9.0)),
            (color_path([1.0, 0.0, 0.0, 1.0]), rect(0.0, 0.0, 25.0, 9.0))
        ]
    );
    send_struct(bar, "setProgress:", 3.0f32);
    assert_eq!(shown()[1].1, rect(0.0, 0.0, 100.0, 9.0));
    send_struct(bar, "setProgress:", 0.0f32);
    assert_eq!(shown(), [(track, rect(0.0, 0.0, 100.0, 9.0))]);
}

/// An image view's `animationImages` show one after another while it
/// animates (Apple: a discrete key frame animation of their pictures on
/// its layer's contents, `animationDuration` long, repeating for ever), then
/// its image again once stopped.
#[own_test]
fn image_views_show_their_animation_pictures_in_turn() {
    setup();
    let shown = new_view("UIImageView", rect(0.0, 0.0, 4.0, 4.0));
    let (still, first, second) = (white_picture(4, 4), white_picture(4, 4), white_picture(4, 4));
    runtime::send(shown, "setImage:", &[still]);
    runtime::send(
        shown,
        "setAnimationImages:",
        &[collections::array_from(&[first, second])],
    );
    send_struct(shown, "setAnimationDuration:", 2.0f64);
    assert_eq!(runtime::send(shown, "isAnimating", &[]) & 0xFF, 0);
    runtime::send(shown, "startAnimating", &[]);
    animation::commit();
    assert_eq!(runtime::send(shown, "isAnimating", &[]) & 0xFF, 1);
    // The animation's own begin, so a slow machine can't move the samples along it.
    let copy = runtime::send(
        runtime::send(shown, "layer", &[]),
        "animationForKey:",
        &[string::make("contents")],
    );
    let start = property_get(copy, "beginTime")
        .map(f64::from_bits)
        .expect("a begin time");
    let at = |offset: f64| {
        let node = with_sampling(
            Sampling {
                start: start + offset,
                step: 0.1,
                count: 1,
            },
            || snapshot(shown, &Classes::find(), 0),
        );
        node.pictures
            .iter()
            .map(|picture| picture.path.clone())
            .collect::<Vec<_>>()
    };
    let path = |image: Id| format!("{IMAGE_PREFIX}{image:x}");
    assert_eq!(at(0.5), [path(first)], "the first picture for its half");
    assert_eq!(at(1.5), [path(second)], "then the second");
    assert_eq!(at(2.5), [path(first)], "and round again");
    // The coming frames worked out ahead (while the game thread is busy)
    // step through the pictures too.
    let window_node = with_sampling(
        Sampling {
            start: start + 0.25,
            step: 0.5,
            count: 4,
        },
        || window(vec![snapshot(shown, &Classes::find(), 0)]),
    );
    let coming: Vec<String> = frames(&[Arc::new(window_node)], 4)
        .into_iter()
        .map(|pictures| pictures.last().unwrap().path.clone())
        .collect();
    assert_eq!(
        coming,
        [path(first), path(first), path(second), path(second)],
        "frames at 0.25, 0.75, 1.25 and 1.75 seconds"
    );
    runtime::send(shown, "stopAnimating", &[]);
    assert_eq!(runtime::send(shown, "isAnimating", &[]) & 0xFF, 0);
    assert_eq!(at(0.5), [path(still)], "its image once stopped");
}

/// Pressed, a button's pictures are drawn darker (`adjustsImageWhenHighlighted`,
/// unless it has a picture of its own for being pressed); disabled, they
/// are drawn darker too, still solid (`adjustsImageWhenDisabled`; Apple's
/// docs: "drawn darker"). The title stays as it is.
#[own_test]
fn pressed_and_disabled_buttons_darken() {
    setup();
    let (background, icon) = (white_picture(4, 4), white_picture(2, 2));
    let button = new_view("UIButton", rect(0.0, 0.0, 100.0, 40.0));
    runtime::send(button, "setBackgroundImage:forState:", &[background, 0]);
    runtime::send(button, "setImage:forState:", &[icon, 0]);
    runtime::send(button, "setTitle:forState:", &[string::make("Go"), 0]);
    let shown = || button_pictures(button);
    let image_of =
        |shown: &Shown| usize::from_str_radix(shown.path.strip_prefix(IMAGE_PREFIX).expect("an image"), 16).unwrap();
    let plain = shown();
    assert_eq!((image_of(&plain[0]), image_of(&plain[1])), (background, icon));
    assert!(plain.iter().all(|item| item.alpha == 1.0));
    runtime::send(button, "setHighlighted:", &[1]);
    let pressed = shown();
    let (dark_background, dark_icon) = (image_of(&pressed[0]), image_of(&pressed[1]));
    assert!(dark_background != background && dark_icon != icon, "darker copies");
    let [red, green, blue, alpha] = first_pixel(dark_background);
    assert!(
        red < 160 && red > 60 && red == green && green == blue && alpha == 255,
        "darker: {red} {green} {blue} {alpha}"
    );
    assert_eq!(
        image_info(dark_background).unwrap().caps,
        image_info(background).unwrap().caps
    );
    assert_eq!(image_of(&shown()[0]), dark_background, "made once");
    runtime::send(button, "setAdjustsImageWhenHighlighted:", &[0]);
    assert_eq!(image_of(&shown()[0]), background);
    runtime::send(button, "setAdjustsImageWhenHighlighted:", &[1]);
    // Its own pressed picture is shown as it is.
    let own = white_picture(4, 4);
    runtime::send(button, "setBackgroundImage:forState:", &[own, 1]);
    assert_eq!(image_of(&shown()[0]), own);
    runtime::send(button, "setHighlighted:", &[0]);
    // Disabled: the same darker pictures, solid; the title as it is.
    runtime::send(button, "setEnabled:", &[0]);
    let disabled = shown();
    assert_eq!(
        (image_of(&disabled[0]), image_of(&disabled[1])),
        (dark_background, dark_icon),
        "darker copies"
    );
    assert!(disabled.iter().all(|item| item.alpha == 1.0), "solid: {disabled:?}");
    runtime::send(button, "setAdjustsImageWhenDisabled:", &[0]);
    let plain_again = shown();
    assert_eq!(
        (image_of(&plain_again[0]), image_of(&plain_again[1])),
        (background, icon)
    );
}

/// A press is often one frame long: the darker pictures are made while
/// the button shows normally, so the first pressed frame has them all.
#[own_test]
fn pressed_pictures_are_ready_on_first_pressed_frame() {
    setup();
    let background = white_picture(6, 6);
    let button = new_view("UIButton", rect(0.0, 0.0, 100.0, 40.0));
    runtime::send(button, "setBackgroundImage:forState:", &[background, 0]);
    let _files = TEXT_FILES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let drawn = || {
        runtime::send(button, "layoutIfNeeded", &[]);
        resolve(flatten(&window(vec![snapshot(button, &Classes::find(), 0)]))).len()
    };
    // Shown normally once its picture files are ready (made on their own threads). Drawing asks
    // for them, and may ask for more once the first are there.
    drawn();
    drawing::PICTURE_WRITTEN.wait_until(|| drawing::writing_here() == 0);
    assert_eq!(drawn(), 1);
    drawing::PICTURE_WRITTEN.wait_until(|| drawing::writing_here() == 0);
    runtime::send(button, "setHighlighted:", &[1]);
    assert_eq!(drawn(), 1, "the darker background is ready at once");
}
