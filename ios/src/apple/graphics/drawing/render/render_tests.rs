//! Unit tests for `-[CALayer renderInContext:]` drawing and kept-snapshot caching.
//!
//! Used by `cargo test` inside `super` (`apple::graphics::drawing::render`). Verifies
//! transparency grouping, sublayer list order, shadows, `sublayerTransform`, custom layer
//! drawing, button/image-view overlays, and every cache invalidation input.
//!
//! Uses `super::snapshot_cache` test counters, `super::super` drawing helpers,
//! `crate::apple::graphics::{geometry, layers}`, `crate::apple::core_data`, `crate::apple::screens::views`,
//! `crate::apple_objects::runtime`, and `crate::loader::run::setup`.
//!
//! Main parts, in order: test fixture helpers, core layer rendering tests, snapshot-cache
//! helpers and invalidation tests, and a small `IntoUnit` helper trait.

use super::super::{
    bitmap_context_create_image, context_fill_rect, context_set_rgb_fill_color, context_translate_ctm, current_context,
    graphics_end_image_context, make_color, new_path, path_line, path_move, test_begin_context, test_end_context,
    test_fill, test_solid_image,
};
use super::snapshot_cache::{KEEP_OFF, KEPT_HITS, KEPT_STORED};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform, IDENTITY};
use crate::apple::graphics::layers::{affine_to_3d, send_struct};
use crate::apple::screens::views;
use crate::apple::shared::{counted, object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::run;

trait IntoUnit {
    fn into_unit(self);
}

impl IntoUnit for usize {
    fn into_unit(self) {}
}

fn setup() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(run::setup);
}

fn view(class: &str, frame: Rect, rgba: Option<[f64; 4]>) -> Id {
    let view = runtime::send(runtime::class_named(class), "alloc", &[]);
    views::send_rect(view, "initWithFrame:", frame);
    if let Some(rgba) = rgba {
        runtime::send(view, "setBackgroundColor:", &[make_color(rgba)]);
    }
    view
}

fn plain_layer(class: &str, frame: Rect, rgba: Option<[f64; 4]>) -> Id {
    let layer = runtime::send(runtime::class_named(class), "layer", &[]);
    send_struct(layer, "setFrame:", frame);
    if let Some(rgba) = rgba {
        runtime::send(layer, "setBackgroundColor:", &[make_color(rgba)]);
    }
    layer
}

/// Renders `layer` into a new `width` x `height` UIKit context as straight RGBA rows.
fn picture(layer: Id, width: f64, height: f64, white: bool) -> Vec<u8> {
    let context = test_begin_context(width, height);
    if white {
        test_fill(Rect::new(0.0, 0.0, width, height), [1.0, 1.0, 1.0, 1.0]);
    }
    runtime::send(layer, "renderInContext:", &[context]);
    test_end_context()
}

fn at(pixels: &[u8], width: usize, x: usize, y: usize) -> [u8; 4] {
    pixels[(y * width + x) * 4..(y * width + x) * 4 + 4].try_into().unwrap()
}

fn near(left: [u8; 4], right: [u8; 4]) -> bool {
    left.iter()
        .zip(right)
        .all(|(&first, second)| first.abs_diff(second) <= 2)
}

/// A translucent view draws as one flat picture faded as a whole (transparency layer),
/// so its red subview underneath its blue subview does not bleed through.
#[own_test]
fn faded_view_fades_as_one_picture() {
    setup();
    let holder = view("UIView", Rect::new(0.0, 0.0, 4.0, 4.0), None);
    send_struct(holder, "setAlpha:", 0.5f64);
    for rgba in [[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]] {
        runtime::send(
            holder,
            "addSubview:",
            &[view("UIView", Rect::new(0.0, 0.0, 4.0, 4.0), Some(rgba))],
        );
    }
    let pixels = picture(runtime::send(holder, "layer", &[]), 4.0, 4.0, true);
    assert!(
        near(at(&pixels, 4, 1, 1), [128, 128, 255, 255]),
        "{:?}",
        at(&pixels, 4, 1, 1)
    );
}

/// Sublayers draw in list order (`zPosition` only orders on screen) in the layer's own space.
#[own_test]
fn sublayers_draw_in_list_order_in_the_layers_own_space() {
    setup();
    let holder = plain_layer("CALayer", Rect::new(0.0, 0.0, 4.0, 4.0), None);
    let (red, blue) = (
        plain_layer("CALayer", Rect::new(0.0, 0.0, 4.0, 4.0), Some([1.0, 0.0, 0.0, 1.0])),
        plain_layer("CALayer", Rect::new(0.0, 0.0, 4.0, 4.0), Some([0.0, 0.0, 1.0, 1.0])),
    );
    send_struct(red, "setZPosition:", 1.0f64);
    runtime::send(holder, "addSublayer:", &[red]);
    runtime::send(holder, "addSublayer:", &[blue]);
    assert_eq!(
        at(&picture(holder, 4.0, 4.0, false), 4, 1, 1),
        [0, 0, 255, 255],
        "the later sublayer is on top"
    );
    let scrolled = view("UIView", Rect::new(0.0, 0.0, 10.0, 10.0), None);
    views::send_rect(scrolled, "setBounds:", Rect::new(0.0, 10.0, 10.0, 10.0));
    runtime::send(
        runtime::send(scrolled, "layer", &[]),
        "addSublayer:",
        &[plain_layer(
            "CALayer",
            Rect::new(0.0, 10.0, 10.0, 10.0),
            Some([1.0, 0.0, 0.0, 1.0]),
        )],
    );
    let pixels = picture(runtime::send(scrolled, "layer", &[]), 10.0, 20.0, false);
    let red_rows: Vec<usize> = (0..20).filter(|&y| at(&pixels, 10, 5, y) == [255, 0, 0, 255]).collect();
    assert_eq!(red_rows, (10..20).collect::<Vec<_>>());
}

/// A layer's shadow draws under it and a superlayer's `sublayerTransform` shifts children.
#[own_test]
fn shadows_and_sublayer_transforms_are_drawn() {
    setup();
    let holder = plain_layer("CALayer", Rect::new(0.0, 0.0, 12.0, 12.0), None);
    let caster = plain_layer("CALayer", Rect::new(2.0, 2.0, 4.0, 4.0), Some([0.0, 0.0, 1.0, 1.0]));
    runtime::send(caster, "setShadowColor:", &[make_color([1.0, 0.0, 0.0, 1.0])]);
    send_struct(caster, "setShadowOpacity:", 1.0f32);
    send_struct(caster, "setShadowRadius:", 0.0f64);
    send_struct(
        caster,
        "setShadowOffset:",
        Size {
            width: 5.0,
            height: 5.0,
        },
    );
    runtime::send(holder, "addSublayer:", &[caster]);
    let pixels = picture(holder, 12.0, 12.0, false);
    assert_eq!(at(&pixels, 12, 3, 3), [0, 0, 255, 255], "the layer");
    assert_eq!(at(&pixels, 12, 8, 8), [255, 0, 0, 255], "its shadow, right and down");
    assert_eq!(at(&pixels, 12, 8, 3)[3], 0, "nothing else");
    let moved = plain_layer("CALayer", Rect::new(0.0, 0.0, 10.0, 10.0), None);
    runtime::send(
        moved,
        "addSublayer:",
        &[plain_layer(
            "CALayer",
            Rect::new(0.0, 0.0, 5.0, 10.0),
            Some([1.0, 0.0, 0.0, 1.0]),
        )],
    );
    send_struct(
        moved,
        "setSublayerTransform:",
        affine_to_3d(Transform { tx: 5.0, ..IDENTITY }),
    );
    let pixels = picture(moved, 10.0, 10.0, false);
    assert_eq!((at(&pixels, 10, 7, 5), at(&pixels, 10, 2, 5)[3]), ([255, 0, 0, 255], 0));
}

/// Core Animation blurs shadows by twice `shadowRadius` (Gaussian deviation = `shadowRadius`).
#[own_test]
fn shadows_blur_by_twice_their_radius() {
    setup();
    let holder = plain_layer("CALayer", Rect::new(0.0, 0.0, 44.0, 44.0), None);
    let caster = plain_layer("CALayer", Rect::new(12.0, 12.0, 20.0, 20.0), Some([0.0, 0.0, 1.0, 1.0]));
    runtime::send(caster, "setShadowColor:", &[make_color([1.0, 0.0, 0.0, 1.0])]);
    send_struct(caster, "setShadowOpacity:", 1.0f32);
    send_struct(caster, "setShadowRadius:", 4.0f64);
    send_struct(
        caster,
        "setShadowOffset:",
        Size {
            width: 0.0,
            height: 0.0,
        },
    );
    runtime::send(holder, "addSublayer:", &[caster]);
    let pixels = picture(holder, 44.0, 44.0, false);
    let alpha = at(&pixels, 44, 7, 22)[3];
    assert!((15..=45).contains(&alpha), "alpha 5 points out: {alpha}");
}

/// A layer without contents paints itself into the context through `-drawInContext:`.
#[own_test]
fn layer_without_contents_draws_in_the_context() {
    setup();
    extern "C" fn draw(_this: Id, _: Sel, context: Id) {
        context_set_rgb_fill_color(context, 0.0, 1.0, 0.0, 1.0);
        context_fill_rect(context, Rect::new(0.0, 0.0, 2.0, 2.0));
    }
    let class = object::define_class("G32SelfDrawnLayer", "CALayer", 8);
    object::methods(class, &[("drawInContext:", draw as usize)]);
    let holder = plain_layer("CALayer", Rect::new(0.0, 0.0, 4.0, 4.0), None);
    runtime::send(
        holder,
        "addSublayer:",
        &[plain_layer("G32SelfDrawnLayer", Rect::new(2.0, 2.0, 2.0, 2.0), None)],
    );
    let pixels = picture(holder, 4.0, 4.0, false);
    assert_eq!((at(&pixels, 4, 3, 3), at(&pixels, 4, 1, 1)[3]), ([0, 255, 0, 255], 0));
}

/// A button's background picture and an image view's highlighted picture show when rendered.
#[own_test]
fn buttons_and_highlighted_image_views_show_their_pictures() {
    setup();
    let button = view("UIButton", Rect::new(0.0, 0.0, 20.0, 10.0), None);
    let red = test_solid_image(20.0, 10.0, [1.0, 0.0, 0.0, 1.0]);
    runtime::send(button, "setBackgroundImage:forState:", &[red, 0]);
    assert_eq!(
        at(
            &picture(runtime::send(button, "layer", &[]), 20.0, 10.0, false),
            20,
            10,
            5
        ),
        [255, 0, 0, 255]
    );
    let shown = view("UIImageView", Rect::new(0.0, 0.0, 4.0, 4.0), None);
    runtime::send(shown, "setImage:", &[test_solid_image(4.0, 4.0, [1.0, 0.0, 0.0, 1.0])]);
    runtime::send(
        shown,
        "setHighlightedImage:",
        &[test_solid_image(4.0, 4.0, [0.0, 0.0, 1.0, 1.0])],
    );
    runtime::send(shown, "setHighlighted:", &[1]);
    assert_eq!(runtime::send(shown, "isHighlighted", &[]) & 0xFF, 1);
    assert_eq!(
        at(&picture(runtime::send(shown, "layer", &[]), 4.0, 4.0, false), 4, 1, 1),
        [0, 0, 255, 255]
    );
}

// ----- kept snapshots -----

fn hits() -> usize {
    KEPT_HITS.with(|hits_cell| hits_cell.get())
}

fn kept() -> usize {
    KEPT_STORED.with(|stored_cell| stored_cell.get())
}

/// Renders `layer` into a fresh blank context and reports whether a kept snapshot was used.
fn snap(layer: Id, width: f64, height: f64) -> (Vec<u8>, bool) {
    let before = hits();
    let pixels = picture(layer, width, height, false);
    (pixels, hits() > before)
}

/// Renders `layer` directly without checking or populating the kept-snapshot shelf.
fn fresh(layer: Id, width: f64, height: f64) -> Vec<u8> {
    KEEP_OFF.with(|off| off.set(true));
    let pixels = picture(layer, width, height, false);
    KEEP_OFF.with(|off| off.set(false));
    pixels
}

/// Verifies a cache hit before `change`, a cache miss matching fresh drawing after, then re-cache.
fn change_is_seen(what: &str, layer: Id, (width, height): (f64, f64), change: impl FnOnce()) {
    let (first, _) = snap(layer, width, height);
    let (again, hit) = snap(layer, width, height);
    assert!(hit, "{what}: the same tree again uses its kept picture");
    assert_eq!(again, first, "{what}: the kept picture is the drawn one");
    change();
    let (after, hit) = snap(layer, width, height);
    assert!(!hit, "{what}: changed, so drawn anew");
    assert_eq!(after, fresh(layer, width, height), "{what}: as drawn fresh");
    assert_ne!(after, first, "{what}: the change shows");
    let (again, hit) = snap(layer, width, height);
    assert!(hit && again == after, "{what}: the new picture is kept in turn");
}

/// Creates a solid `CGImage` of `width` x `height` filled with `rgba` (caller owns reference).
fn solid_cg(width: f64, height: f64, rgba: [f64; 4]) -> Id {
    test_begin_context(width, height);
    test_fill(Rect::new(0.0, 0.0, width, height), rgba);
    let picture = bitmap_context_create_image(current_context());
    graphics_end_image_context();
    picture
}

/// Builds a holder layer containing one colored child layer.
fn holder_with(rgba: [f64; 4]) -> (Id, Id) {
    let holder = plain_layer("CALayer", Rect::new(0.0, 0.0, 8.0, 8.0), None);
    let inner = plain_layer("CALayer", Rect::new(1.0, 1.0, 4.0, 4.0), Some(rgba));
    runtime::send(holder, "addSublayer:", &[inner]);
    (holder, inner)
}

/// Drawing a card-like view tree twice serves the second snapshot from cache identically.
#[own_test]
fn tree_drawn_again_uses_its_kept_picture() {
    setup();
    let card = view("UIView", Rect::new(0.0, 0.0, 40.0, 50.0), Some([0.2, 0.3, 0.4, 1.0]));
    let art = view("UIImageView", Rect::new(4.0, 4.0, 32.0, 20.0), None);
    runtime::send(art, "setImage:", &[test_solid_image(16.0, 10.0, [0.9, 0.1, 0.3, 1.0])]);
    runtime::send(card, "addSubview:", &[art]);
    let label = view("UILabel", Rect::new(2.0, 26.0, 36.0, 12.0), None);
    runtime::send(label, "setText:", &[string::make("Fire 3")]);
    runtime::send(card, "addSubview:", &[label]);
    let faded = view("UIView", Rect::new(6.0, 40.0, 20.0, 6.0), Some([1.0, 1.0, 0.0, 1.0]));
    send_struct(faded, "setAlpha:", 0.5f64);
    runtime::send(card, "addSubview:", &[faded]);
    let layer = runtime::send(card, "layer", &[]);
    runtime::send(layer, "setBorderColor:", &[make_color([0.0, 1.0, 0.0, 1.0])]);
    send_struct(layer, "setBorderWidth:", 1.5f64);
    send_struct(layer, "setCornerRadius:", 4.0f64);
    let (stored, used) = (kept(), hits());
    let (first, _) = snap(layer, 40.0, 50.0);
    assert_eq!(kept(), stored + 1, "a blank canvas's picture is kept");
    let (second, hit) = snap(layer, 40.0, 50.0);
    assert!(hit && hits() == used + 1, "the second time is the kept picture");
    assert_eq!(second, first);
    assert_eq!(second, fresh(layer, 40.0, 50.0), "byte for byte the fresh drawing");
    assert!(second.iter().any(|&byte| byte != 0));
}

/// Changing any layer visual property between snapshots forces a fresh redraw.
#[own_test]
fn every_drawn_input_changed_is_drawn_anew() {
    setup();
    let size = (8.0, 8.0);
    let (holder, inner) = holder_with([0.11, 0.0, 0.0, 1.0]);
    change_is_seen("hidden", holder, size, || {
        runtime::send(inner, "setHidden:", &[1]).into_unit()
    });
    let (holder, inner) = holder_with([0.12, 0.0, 0.0, 1.0]);
    change_is_seen("opacity", holder, size, || send_struct(inner, "setOpacity:", 0.5f32));
    let (holder, inner) = holder_with([0.13, 0.0, 0.0, 1.0]);
    change_is_seen("background", holder, size, || {
        runtime::send(inner, "setBackgroundColor:", &[make_color([0.0, 0.0, 1.0, 1.0])]).into_unit()
    });
    let (holder, inner) = holder_with([0.14, 0.0, 0.0, 1.0]);
    change_is_seen("position", holder, size, || {
        send_struct(inner, "setPosition:", Point { x: 5.0, y: 5.0 })
    });
    let (holder, inner) = holder_with([0.15, 0.0, 0.0, 1.0]);
    change_is_seen("bounds", holder, size, || {
        send_struct(inner, "setBounds:", Rect::new(0.0, 0.0, 2.0, 2.0))
    });
    let (holder, inner) = holder_with([0.16, 0.0, 0.0, 1.0]);
    change_is_seen("transform", holder, size, || {
        send_struct(inner, "setTransform:", affine_to_3d(Transform { a: 0.5, ..IDENTITY }))
    });
    let (holder, _) = holder_with([0.17, 0.0, 0.0, 1.0]);
    change_is_seen("sublayerTransform", holder, size, || {
        send_struct(
            holder,
            "setSublayerTransform:",
            affine_to_3d(Transform { tx: 2.0, ..IDENTITY }),
        )
    });
    let (holder, inner) = holder_with([0.18, 0.0, 0.0, 1.0]);
    change_is_seen("anchor", holder, size, || {
        send_struct(inner, "setAnchorPoint:", Point { x: 0.0, y: 0.0 })
    });
    let (holder, inner) = holder_with([0.19, 0.0, 0.0, 1.0]);
    change_is_seen("corner radius", holder, size, || {
        send_struct(inner, "setCornerRadius:", 2.0f64)
    });
    let (holder, inner) = holder_with([0.20, 0.0, 0.0, 1.0]);
    change_is_seen("border", holder, size, || send_struct(inner, "setBorderWidth:", 1.0f64));
    let (holder, inner) = holder_with([0.21, 0.0, 0.0, 1.0]);
    change_is_seen("shadow", holder, size, || {
        send_struct(inner, "setShadowOpacity:", 1.0f32);
        send_struct(inner, "setShadowRadius:", 0.0f64);
        send_struct(
            inner,
            "setShadowOffset:",
            Size {
                width: 2.0,
                height: 2.0,
            },
        );
    });
    let (holder, inner) = holder_with([0.22, 0.0, 0.0, 1.0]);
    let big = plain_layer("CALayer", Rect::new(2.0, 2.0, 6.0, 6.0), Some([0.0, 0.0, 1.0, 1.0]));
    runtime::send(inner, "addSublayer:", &[big]);
    change_is_seen("masksToBounds", holder, size, || {
        runtime::send(inner, "setMasksToBounds:", &[1]).into_unit()
    });
    let (holder, _) = holder_with([0.23, 0.0, 0.0, 1.0]);
    let added = plain_layer("CALayer", Rect::new(4.0, 4.0, 4.0, 4.0), Some([0.0, 1.0, 0.0, 1.0]));
    change_is_seen("sublayer added", holder, size, || {
        runtime::send(holder, "addSublayer:", &[added]).into_unit()
    });
    let (holder, inner) = holder_with([0.24, 0.0, 0.0, 1.0]);
    change_is_seen("sublayer removed", holder, size, || {
        runtime::send(inner, "removeFromSuperlayer", &[]).into_unit()
    });
    let (holder, inner) = holder_with([0.25, 0.0, 0.0, 1.0]);
    let other = plain_layer("CALayer", Rect::new(2.0, 2.0, 4.0, 4.0), Some([0.0, 1.0, 0.0, 1.0]));
    runtime::send(holder, "addSublayer:", &[other]);
    change_is_seen("sublayer order", holder, size, || {
        runtime::send(holder, "addSublayer:", &[inner]).into_unit()
    });
}

/// Pictures, labels, gradients, and shapes mutated in place invalidate cached snapshots.
#[own_test]
fn changed_pictures_text_and_shapes_are_drawn_anew() {
    setup();
    let size = (8.0, 8.0);
    // Contents swapped for a new picture made after the old one was freed.
    let (holder, inner) = holder_with([0.31, 0.0, 0.0, 1.0]);
    let red = solid_cg(4.0, 4.0, [1.0, 0.0, 0.0, 1.0]);
    runtime::send(inner, "setContents:", &[red]);
    change_is_seen("contents", holder, size, || {
        runtime::send(inner, "setContents:", &[0]);
        counted::release(red);
        let blue = solid_cg(4.0, 4.0, [0.0, 0.0, 1.0, 1.0]);
        runtime::send(inner, "setContents:", &[blue]);
        counted::release(blue);
    });
    let shown = view("UIImageView", Rect::new(0.0, 0.0, 8.0, 8.0), None);
    runtime::send(shown, "setImage:", &[test_solid_image(4.0, 4.0, [0.32, 0.0, 0.0, 1.0])]);
    let layer = runtime::send(shown, "layer", &[]);
    change_is_seen("image view picture", layer, size, || {
        runtime::send(shown, "setImage:", &[test_solid_image(4.0, 4.0, [0.0, 0.0, 1.0, 1.0])]).into_unit()
    });
    runtime::send(
        shown,
        "setHighlightedImage:",
        &[test_solid_image(4.0, 4.0, [0.0, 1.0, 0.0, 1.0])],
    );
    change_is_seen("image view highlighted", layer, size, || {
        runtime::send(shown, "setHighlighted:", &[1]).into_unit()
    });
    change_is_seen("image view content mode", layer, size, || {
        runtime::send(shown, "setContentMode:", &[4]).into_unit()
    });
    let label = view("UILabel", Rect::new(0.0, 0.0, 30.0, 12.0), None);
    runtime::send(label, "setText:", &[string::make("Ab")]);
    let layer = runtime::send(label, "layer", &[]);
    change_is_seen("label text", layer, (30.0, 12.0), || {
        runtime::send(label, "setText:", &[string::make("Cd")]).into_unit()
    });
    change_is_seen("label colour", layer, (30.0, 12.0), || {
        runtime::send(label, "setTextColor:", &[make_color([1.0, 0.0, 0.0, 1.0])]).into_unit()
    });
    // Gradient colors and a shape layer's path mutated in place.
    let gradient = plain_layer("CAGradientLayer", Rect::new(0.0, 0.0, 8.0, 8.0), None);
    let colors = |first: [f64; 4], second: [f64; 4]| collections::array_from(&[make_color(first), make_color(second)]);
    runtime::send(
        gradient,
        "setColors:",
        &[colors([0.33, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0])],
    );
    change_is_seen("gradient colours", gradient, size, || {
        runtime::send(
            gradient,
            "setColors:",
            &[colors([0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0])],
        )
        .into_unit()
    });
    let shape = plain_layer("CAShapeLayer", Rect::new(0.0, 0.0, 8.0, 8.0), None);
    let path = new_path();
    path_move(path, Point { x: 0.0, y: 0.0 });
    path_line(path, Point { x: 8.0, y: 0.0 });
    path_line(path, Point { x: 0.0, y: 8.0 });
    runtime::send(shape, "setPath:", &[path]);
    runtime::send(shape, "setFillColor:", &[make_color([0.34, 0.0, 0.0, 1.0])]);
    change_is_seen("shape path", shape, size, || path_line(path, Point { x: 8.0, y: 8.0 }));
}

/// Custom game drawing, pre-painted canvases, and differing CTMs never reuse wrong snapshots.
#[own_test]
fn game_drawing_and_drawn_on_canvases_are_never_kept() {
    setup();
    extern "C" fn draw(_this: Id, _: Sel, context: Id) {
        context_set_rgb_fill_color(context, 0.0, 0.41, 0.0, 1.0);
        context_fill_rect(context, Rect::new(0.0, 0.0, 2.0, 2.0));
    }
    let class = object::define_class("G32KeptSelfDrawnLayer", "CALayer", 8);
    object::methods(class, &[("drawInContext:", draw as usize)]);
    let (holder, _) = holder_with([0.41, 0.0, 0.0, 1.0]);
    runtime::send(
        holder,
        "addSublayer:",
        &[plain_layer(
            "G32KeptSelfDrawnLayer",
            Rect::new(4.0, 4.0, 2.0, 2.0),
            None,
        )],
    );
    let (stored, used) = (kept(), hits());
    snap(holder, 8.0, 8.0);
    let (pixels, hit) = snap(holder, 8.0, 8.0);
    assert!(!hit && kept() == stored && hits() == used, "game drawing: never kept");
    assert_eq!(at(&pixels, 8, 5, 5), [0, 105, 0, 255]);
    // A delegate that draws the layer itself.
    extern "C" fn draw_layer(_this: Id, _: Sel, _layer: Id, context: Id) {
        context_set_rgb_fill_color(context, 0.0, 0.42, 0.0, 1.0);
        context_fill_rect(context, Rect::new(0.0, 0.0, 2.0, 2.0));
    }
    let class = object::define_class("G32KeptLayerDrawer", "NSObject", 8);
    object::methods(class, &[("drawLayer:inContext:", draw_layer as usize)]);
    let drawer = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let (holder, inner) = holder_with([0.42, 0.0, 0.0, 1.0]);
    let drawn = plain_layer("CALayer", Rect::new(4.0, 4.0, 2.0, 2.0), None);
    runtime::send(drawn, "setDelegate:", &[drawer]);
    runtime::send(holder, "addSublayer:", &[drawn]);
    snap(holder, 8.0, 8.0);
    let (pixels, hit) = snap(holder, 8.0, 8.0);
    assert!(!hit && kept() == stored, "a drawing delegate: never kept");
    assert_eq!(at(&pixels, 8, 5, 5), [0, 107, 0, 255]);
    let _ = inner;
    // A canvas drawn on before.
    let (holder, _) = holder_with([0.43, 0.0, 0.0, 1.0]);
    picture(holder, 8.0, 8.0, true);
    picture(holder, 8.0, 8.0, true);
    assert!(kept() == stored && hits() == used, "a canvas drawn on: never kept");
    // A canvas with a translated CTM draws anew, then keeps for that CTM.
    let moved = |holder: Id| {
        let context = test_begin_context(8.0, 8.0);
        context_translate_ctm(context, 2.0, 1.0);
        let before = hits();
        runtime::send(holder, "renderInContext:", &[context]);
        (test_end_context(), hits() > before)
    };
    let (plain, _) = snap(holder, 8.0, 8.0);
    let (shifted, hit) = moved(holder);
    assert!(!hit && shifted != plain, "another CTM: drawn anew");
    KEEP_OFF.with(|off| off.set(true));
    let (fresh_shifted, _) = moved(holder);
    KEEP_OFF.with(|off| off.set(false));
    assert_eq!(shifted, fresh_shifted);
    assert_eq!(moved(holder), (shifted, true), "kept for that CTM");
}
