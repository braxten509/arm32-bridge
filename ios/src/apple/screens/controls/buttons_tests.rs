//! Unit tests for `UIButton` state pictures, subview layout, press glow, `UILabel`, and text sizing.
//!
//! Used by Cargo test builds via `super::buttons_tests`. Covers button image retention, selected
//! tab press fallback, glow animations, button part subviews, title-label font relayout, frame
//! resize layout, label text-rect alignment, and `text_size` wrapping.
//!
//! Uses `super::{button_layout, buttons, fonts, helpers, labels}`, `core_data::string`,
//! `graphics::{drawing, geometry}`, `screens::{touch, views}`, `shared::{counted, object,
//! properties}`, `apple_objects::runtime`, and `loader::run`.
//!
//! Main parts, in order: button picture/state tests, button glow and subview layout tests, and
//! label rect and text-measuring tests.

use crate::apple::screens::views::count_as_shown;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Once;

use super::button_layout::button_press_pictures;
use super::buttons::GLOW_TAG;
use super::fonts::{font, font_name_and_size, text_size, BOLD_FONT, SYSTEM_FONT};
use super::helpers::{class_is, frame_of, get_id, new_view, new_view_named, text_of};
use super::labels::{label_look, label_set_shadow_offset, label_text_rect};
use crate::apple::core_data::string;
use crate::apple::graphics::drawing::{image_cg, straight_pixels, test_solid_image};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::touch;
use crate::apple::screens::views::{make_image, send_rect, view_state, ImageInfo};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::run;

/// A button retains the pictures it is given per state and releases replaced or cleared ones.
#[own_test]
fn buttons_keep_their_state_pictures() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let picture = || {
        make_image(ImageInfo {
            path: "/nowhere/frame.png".into(),
            pixels: (4, 4),
            scale: 1.0,
            ..Default::default()
        })
    };
    let button = runtime::send(runtime::class_named("UIButton"), "buttonWithType:", &[0]);
    let (first, second, icon) = (picture(), picture(), picture());
    runtime::send(button, "setBackgroundImage:forState:", &[first, 0]);
    runtime::send(button, "setImage:forState:", &[icon, 1]);
    counted::release(first);
    counted::release(icon);
    assert_eq!(
        (counted::count(first), counted::count(icon)),
        (Some(1), Some(1)),
        "kept by the button"
    );
    assert_eq!(runtime::send(button, "backgroundImageForState:", &[0]), first);
    runtime::send(button, "setBackgroundImage:forState:", &[second, 0]);
    counted::release(second);
    assert_eq!(
        (counted::count(first), counted::count(second)),
        (None, Some(1)),
        "the replaced one is let go of"
    );
    runtime::send(button, "setImage:forState:", &[0, 1]);
    assert_eq!(counted::count(icon), None);
}

/// A tab-like button shows its selected picture while still pressed without darkening normal state.
///
/// Preloads both highlighted and selected pictures via `button_press_pictures`, while keeping
/// `-backgroundImageForState:` aligned with UIKit's normal-state fallback.
#[own_test]
fn tab_button_shows_selected_picture_while_still_pressed() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let solid = |shade: f64| test_solid_image(8.0, 8.0, [shade, shade, shade, 1.0]);
    let (inactive, highlighted, active) = (solid(0.2), solid(0.5), solid(0.8));
    let button = runtime::send(runtime::class_named("UIButton"), "buttonWithType:", &[0]);
    send_rect(button, "setFrame:", Rect::new(0.0, 0.0, 40.0, 20.0));
    runtime::send(button, "setBackgroundImage:forState:", &[inactive, 0]);
    runtime::send(button, "setBackgroundImage:forState:", &[highlighted, 1]);
    runtime::send(button, "setBackgroundImage:forState:", &[active, 4]);
    let ready = button_press_pictures(button);
    assert!(ready.contains(&highlighted) && ready.contains(&active), "{ready:x?}");
    runtime::send(button, "setSelected:", &[1]);
    assert_eq!(
        button_press_pictures(button),
        vec![active],
        "selected: its selected picture, not a darker one"
    );
    runtime::send(button, "setHighlighted:", &[1]);
    runtime::send(button, "layoutIfNeeded", &[]);
    let back = get_id(button, "backgroundView");
    assert_eq!(
        runtime::send(back, "image", &[]),
        active,
        "selected and pressed shows the selected picture"
    );
    assert_eq!(property_get(back, "drawMode").unwrap_or(0), 0, "not darkened");
    assert_eq!(
        runtime::send(button, "backgroundImageForState:", &[5]),
        inactive,
        "the game reads UIKit's fallback"
    );
}

/// Button state setters mark the button for layout so subclass `-layoutSubviews` runs.
#[own_test]
fn button_state_changes_lay_the_button_out() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static LAID_OUT: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn layout(_: Id, _: Sel) {
        LAID_OUT.fetch_add(1, Ordering::SeqCst);
    }
    let class = define_class("LayoutTestButton", "UIButton", 8);
    methods(class, &[("layoutSubviews", layout as usize)]);
    let button = new_view(class, Rect::new(0.0, 0.0, 100.0, 40.0));
    runtime::send(button, "layoutIfNeeded", &[]);
    for (setter, value) in [("setHighlighted:", 1), ("setSelected:", 1), ("setEnabled:", 0)] {
        let before = LAID_OUT.load(Ordering::SeqCst);
        runtime::send(button, setter, &[value]);
        runtime::send(button, "layoutIfNeeded", &[]);
        assert_eq!(LAID_OUT.load(Ordering::SeqCst), before + 1, "{setter}");
    }
}

/// `showsTouchWhenHighlighted` attaches a centered glow image view that fades out over 0.25 s.
#[own_test]
fn pressed_button_can_glow() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let alpha = |view: Id| {
        let selector = runtime::sel("alpha");
        let function: extern "C" fn(Id, Sel) -> f64 =
            unsafe { std::mem::transmute(runtime::imp_for(view, selector).unwrap()) };
        function(view, selector)
    };
    let button = runtime::send(runtime::class_named("UIButton"), "buttonWithType:", &[0]);
    send_rect(button, "setFrame:", Rect::new(10.0, 10.0, 100.0, 40.0));
    assert_eq!(runtime::send(button, "viewWithTag:", &[GLOW_TAG]), 0);
    runtime::send(button, "setShowsTouchWhenHighlighted:", &[1]);
    let glow = runtime::send(button, "viewWithTag:", &[GLOW_TAG]);
    assert!(glow != 0 && runtime::send(glow, "isKindOfClass:", &[runtime::class_named("UIImageView")]) & 0xFF != 0);
    assert_eq!(runtime::send(glow, "superview", &[]), button);
    assert_eq!(runtime::send(glow, "isUserInteractionEnabled", &[]) & 0xFF, 0);
    assert_eq!(alpha(glow), 0.0, "hidden until pressed");
    let frame = view_state(glow).frame;
    assert_eq!(
        (
            frame.origin.x + frame.size.width / 2.0,
            frame.origin.y + frame.size.height / 2.0
        ),
        (50.0, 20.0),
        "centred in the button"
    );
    let image = runtime::send(glow, "image", &[]);
    let pixels = straight_pixels(image_cg(image)).unwrap();
    let side = (pixels.len() / 4).isqrt();
    let at = |x: usize, y: usize| &pixels[(y * side + x) * 4..][..4];
    assert!(at(side / 2, side / 2)[3] > 200 && at(side / 2, side / 2)[..3] == [255, 255, 255]);
    assert_eq!(at(0, 0)[3], 0);

    runtime::send(button, "setHighlighted:", &[1]);
    assert_eq!(alpha(glow), 1.0, "pressed: shown at once");
    let opacity = string::make("opacity");
    assert_eq!(
        runtime::send(runtime::send(glow, "layer", &[]), "animationForKey:", &[opacity]),
        0
    );
    runtime::send(button, "setHighlighted:", &[0]);
    assert_eq!(alpha(glow), 0.0);
    let fade = runtime::send(runtime::send(glow, "layer", &[]), "animationForKey:", &[opacity]);
    assert!(fade != 0, "let go: it fades out");
    let selector = runtime::sel("duration");
    let duration: extern "C" fn(Id, Sel) -> f64 =
        unsafe { std::mem::transmute(runtime::imp_for(fade, selector).unwrap()) };
    assert_eq!(duration(fade, selector), 0.25);

    runtime::send(button, "setShowsTouchWhenHighlighted:", &[0]);
    assert_eq!(
        runtime::send(button, "viewWithTag:", &[GLOW_TAG]),
        0,
        "turned off: gone"
    );
    assert_eq!(runtime::send(glow, "superview", &[]), 0);
}

/// Button background, foreground image, and title are lazily created subviews ordered back to front.
///
/// Verifies rect placement, non-interactive hit-testing, highlight darkening versus glow mode,
/// glow insertion order below the foreground image, and hiding emptied parts.
#[own_test]
fn button_parts_are_its_subviews() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let send_rect_for = |object: Id, name: &str, rect: Rect| {
        let selector = runtime::sel(name);
        let function: extern "C" fn(Id, Sel, Rect) -> Rect =
            unsafe { std::mem::transmute(runtime::imp_for(object, selector).expect(name)) };
        function(object, selector, rect)
    };
    let is = |view: Id, class: &str| class_is(view, class);
    let window = new_view_named("UIWindow", Rect::new(0.0, 0.0, 320.0, 480.0));
    count_as_shown(window);
    let button = runtime::send(runtime::class_named("UIButton"), "buttonWithType:", &[0]);
    send_rect(button, "setFrame:", Rect::new(10.0, 10.0, 100.0, 40.0));
    runtime::send(window, "addSubview:", &[button]);
    let (background, icon) = (
        test_solid_image(20.0, 20.0, [1.0, 0.0, 0.0, 1.0]),
        test_solid_image(20.0, 10.0, [0.0, 0.0, 1.0, 1.0]),
    );
    runtime::send(button, "setBackgroundImage:forState:", &[background, 0]);
    runtime::send(button, "setImage:forState:", &[icon, 0]);
    runtime::send(button, "setTitle:forState:", &[string::make("Go"), 0]);
    assert!(view_state(button).subviews.is_empty(), "not laid out yet");
    runtime::send(button, "layoutIfNeeded", &[]);
    let parts = view_state(button).subviews.clone();
    assert_eq!(parts.len(), 3, "{parts:x?}");
    let [back, image, title] = [parts[0], parts[1], parts[2]];
    assert!(is(back, "UIImageView") && is(image, "UIImageView") && is(title, "UIButtonLabel") && is(title, "UILabel"));
    assert_eq!(
        (
            runtime::send(button, "imageView", &[]),
            runtime::send(button, "titleLabel", &[])
        ),
        (image, title)
    );
    assert_eq!(
        (runtime::send(back, "image", &[]), runtime::send(image, "image", &[])),
        (background, icon)
    );
    assert_eq!(text_of(runtime::send(title, "text", &[])), "Go");
    let bounds = Rect::new(0.0, 0.0, 100.0, 40.0);
    let content = send_rect_for(button, "contentRectForBounds:", bounds);
    assert_eq!(
        frame_of(back),
        send_rect_for(button, "backgroundRectForBounds:", bounds)
    );
    assert_eq!(
        frame_of(image),
        send_rect_for(button, "imageRectForContentRect:", content)
    );
    assert_eq!(
        frame_of(title),
        send_rect_for(button, "titleRectForContentRect:", content)
    );
    assert_eq!(
        frame_of(image).size,
        Size {
            width: 20.0,
            height: 10.0
        }
    );
    assert_eq!(
        frame_of(image).origin.x + 20.0,
        frame_of(title).origin.x,
        "side by side"
    );
    for part in parts.iter() {
        assert_eq!(runtime::send(*part, "isUserInteractionEnabled", &[]) & 0xFF, 0);
    }
    assert_eq!(
        touch::hit_test(window, Point { x: 60.0, y: 30.0 }),
        button,
        "a tap on the title lands on the button"
    );
    runtime::send(title, "setFont:", &[font(BOLD_FONT, 20.0)]);
    assert_eq!(
        label_look(title).unwrap().font,
        font_name_and_size(font(BOLD_FONT, 20.0))
    );
    let draw_mode = |view: Id| property_get(view, "drawMode").unwrap_or(0);
    runtime::send(button, "setHighlighted:", &[1]);
    runtime::send(button, "layoutIfNeeded", &[]);
    assert_eq!((draw_mode(back), draw_mode(image)), (2, 2));
    runtime::send(button, "setShowsTouchWhenHighlighted:", &[1]);
    runtime::send(button, "layoutIfNeeded", &[]);
    assert_eq!((draw_mode(back), draw_mode(image)), (0, 0));
    let glow = runtime::send(button, "viewWithTag:", &[GLOW_TAG]);
    assert_eq!(
        view_state(button).subviews,
        [back, glow, image, title],
        "the glow below the picture"
    );
    runtime::send(button, "setTitle:forState:", &[0, 0]);
    runtime::send(button, "setHighlighted:", &[0]);
    runtime::send(button, "layoutIfNeeded", &[]);
    assert_eq!(runtime::send(title, "isHidden", &[]) & 0xFF, 1);
    runtime::send(button, "removeFromSuperview", &[]);
}

/// Changing `titleLabel.font` marks the enclosing button for layout so the title frame grows.
#[own_test]
fn title_label_font_change_lays_button_out_again() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let button = runtime::send(runtime::class_named("UIButton"), "buttonWithType:", &[0]);
    send_rect(button, "setFrame:", Rect::new(0.0, 0.0, 200.0, 60.0));
    runtime::send(button, "setTitle:forState:", &[string::make("Equip"), 0]);
    let title = runtime::send(button, "titleLabel", &[]);
    let small = frame_of(title).size;
    runtime::send(title, "setFont:", &[font(SYSTEM_FONT, 30.0)]);
    runtime::send(button, "layoutIfNeeded", &[]);
    let big = frame_of(title).size;
    assert!(
        big.width > small.width * 1.5 && big.height > small.height * 1.5,
        "{small:?} -> {big:?}"
    );
}

/// Resizing a button via `-setFrame:` or `-sizeToFit` lays out its parts and autoresizing subviews.
#[own_test]
fn button_new_size_lays_it_out_at_once() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let button = runtime::send(runtime::class_named("UIButton"), "buttonWithType:", &[0]);
    send_rect(button, "setFrame:", Rect::new(0.0, 0.0, 100.0, 40.0));
    runtime::send(button, "setTitle:forState:", &[string::make("Go"), 0]);
    let title = runtime::send(button, "titleLabel", &[]);
    let middle = |view: Id| frame_of(view).origin.x + frame_of(view).size.width / 2.0;
    assert!((middle(title) - 50.0).abs() < 1e-9);
    send_rect(button, "setFrame:", Rect::new(0.0, 0.0, 200.0, 40.0));
    assert!(
        (middle(title) - 100.0).abs() < 1e-9,
        "laid out at once: {:?}",
        frame_of(title)
    );
    let child = new_view_named("UIView", Rect::new(0.0, 0.0, 200.0, 5.0));
    runtime::send(child, "setAutoresizingMask:", &[2]);
    runtime::send(button, "addSubview:", &[child]);
    runtime::send(button, "sizeToFit", &[]);
    let width = frame_of(button).size.width;
    assert!(width < 200.0, "{width}");
    assert_eq!(frame_of(child).size.width, width, "autoresized through -setFrame:");
    assert!(
        (middle(title) - width / 2.0).abs() < 1e-9,
        "laid out: {:?}",
        frame_of(title)
    );
}

/// `-textRectForBounds:limitedToNumberOfLines:` aligns the box inside bounds and includes shadows.
#[own_test]
fn label_text_rect_follows_its_alignment() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let label = runtime::send(runtime::class_named("UILabel"), "alloc", &[]);
    send_rect(label, "initWithFrame:", Rect::new(0.0, 0.0, 125.0, 32.0));
    runtime::send(label, "setText:", &[string::make("50")]);
    let bounds = Rect::new(10.0, 4.0, 125.0, 32.0);
    let rect_for = |alignment: usize| {
        runtime::send(label, "setTextAlignment:", &[alignment]);
        label_text_rect(label, 0, bounds, 1)
    };
    let left = rect_for(0);
    assert_eq!((left.origin.x, left.origin.y), (10.0, 4.0));
    assert!(
        left.size.width > 0.0 && left.size.width < 125.0 && left.size.height <= 32.0,
        "{left:?}"
    );
    let right = rect_for(2);
    assert_eq!(right.origin.x, (10.0 + 125.0 - right.size.width).round(), "right edge");
    assert_eq!(right.origin.y, 4.0);
    let center = rect_for(1);
    assert_eq!(
        center.origin.x,
        (10.0 + (125.0 - center.size.width) / 2.0).round(),
        "middle"
    );
    runtime::send(label, "setTextAlignment:", &[0]);
    runtime::send(
        label,
        "setShadowColor:",
        &[runtime::send(runtime::class_named("UIColor"), "blackColor", &[])],
    );
    label_set_shadow_offset(
        label,
        0,
        Size {
            width: 2.0,
            height: 2.0,
        },
    );
    let shadowed = label_text_rect(label, 0, bounds, 1);
    assert_eq!(shadowed.size.width, left.size.width + 2.0);
    assert_eq!(shadowed.size.height, (left.size.height + 2.0).min(32.0));
}

/// Letters count with their own widths, long text wraps, and a line limit cuts the height.
#[own_test]
fn text_is_measured_wrapped_and_cut_like_uikit() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let size_of = |text: &str, width: f64, lines: usize| text_size(text, font(SYSTEM_FONT, 20.0), width, lines);
    let line = size_of("New Game", f64::INFINITY, 1);
    assert!(line.width > size_of("nekosuko", f64::INFINITY, 1).width, "{line:?}");
    let wrapped = size_of("New Game", line.width * 0.7, 0);
    assert!(
        wrapped.width < line.width && wrapped.height > line.height,
        "{wrapped:?}"
    );
    assert_eq!(size_of("New Game", line.width * 0.7, 1).height, line.height);
    assert_eq!(size_of("New\nGame", f64::INFINITY, 0).height, wrapped.height);
    assert_eq!(size_of("", f64::INFINITY, 0), Size::default());
}
