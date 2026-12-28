//! Unit tests for layer masks, shadows, rounded clips, 3D perspective, replicators, and rasterization.
//!
//! Run under `cargo test` for `crate::apple::graphics::pictures`. Uses `super::{cache, encode,
//! resolve, snapshot, test_support, types, walk}`, `crate::apple::core_data::{collections,
//! run_loop, string}`, `crate::apple::graphics::{drawing, geometry}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: offscreen clipping/mask/shadow compositing test, 3D perspective and
//! back-face culling tests, `CAReplicatorLayer` delay test, perspective-in-group and rasterized
//! opacity tests.

use super::cache::Classes;
use super::encode::encode;
use super::resolve::{color_path, screen_pictures};
use super::snapshot::snapshot;
use super::test_support::{at, new_layer, new_view, rect, send_struct, setup, window, FAR_AHEAD, TEXT_FILES};
use super::types::{with_sampling, Sampling};
use super::walk::flatten;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{self, Size, IDENTITY_3D};
use crate::apple_objects::runtime;

/// Round corners that clip, masks and shadows are drawn into pictures:
/// what the corners, the bounds or the mask's clear part cut away is
/// clear, and the shadow lies under the layer, moved by its offset.
#[own_test]
fn clipped_masked_and_shadowed_layers_become_pictures() {
    setup();
    let _files = TEXT_FILES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let rgba = drawing::make_color;
    let (red, blue, black) = ([1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0], [0.0, 0.0, 0.0, 1.0]);
    let window = new_view("UIWindow", rect(0.0, 0.0, 200.0, 200.0));
    let host = runtime::send(window, "layer", &[]);
    let round = new_layer("CALayer", rect(10.0, 10.0, 40.0, 40.0));
    runtime::send(round, "setBackgroundColor:", &[rgba(red)]);
    send_struct(round, "setCornerRadius:", 20.0f64);
    runtime::send(round, "setMasksToBounds:", &[1]);
    let inside = new_layer("CALayer", rect(-10.0, -10.0, 60.0, 60.0));
    runtime::send(inside, "setBackgroundColor:", &[rgba(blue)]);
    runtime::send(round, "addSublayer:", &[inside]);
    let masked = new_layer("CALayer", rect(100.0, 10.0, 40.0, 40.0));
    runtime::send(masked, "setBackgroundColor:", &[rgba(red)]);
    let mask = new_layer("CALayer", rect(0.0, 0.0, 20.0, 40.0));
    runtime::send(mask, "setBackgroundColor:", &[rgba(black)]);
    runtime::send(masked, "setMask:", &[mask]);
    let shadowed = new_layer("CALayer", rect(10.0, 100.0, 40.0, 40.0));
    runtime::send(shadowed, "setBackgroundColor:", &[rgba(red)]);
    send_struct(shadowed, "setShadowOpacity:", 1.0f32);
    send_struct(shadowed, "setShadowRadius:", 0.0f64);
    send_struct(
        shadowed,
        "setShadowOffset:",
        Size {
            width: 10.0,
            height: 10.0,
        },
    );
    // A shadow over a round layer: the round layer's corners still cut.
    let shadowed_round = new_layer("CALayer", rect(100.0, 100.0, 40.0, 40.0));
    send_struct(shadowed_round, "setShadowOpacity:", 1.0f32);
    send_struct(shadowed_round, "setShadowRadius:", 0.0f64);
    send_struct(
        shadowed_round,
        "setShadowOffset:",
        Size {
            width: 50.0,
            height: 50.0,
        },
    );
    let round_inside = new_layer("CALayer", rect(0.0, 0.0, 40.0, 40.0));
    runtime::send(round_inside, "setBackgroundColor:", &[rgba(blue)]);
    send_struct(round_inside, "setCornerRadius:", 20.0f64);
    runtime::send(round_inside, "setMasksToBounds:", &[1]);
    runtime::send(shadowed_round, "addSublayer:", &[round_inside]);
    // A shadowed layer inside a round one: its shadow comes from all of it (the round corner cuts afterwards).
    let round_parent = new_layer("CALayer", rect(150.0, 100.0, 40.0, 40.0));
    send_struct(round_parent, "setCornerRadius:", 20.0f64);
    runtime::send(round_parent, "setMasksToBounds:", &[1]);
    let corner_child = new_layer("CALayer", rect(0.0, 0.0, 4.0, 4.0));
    runtime::send(corner_child, "setBackgroundColor:", &[rgba(red)]);
    send_struct(corner_child, "setShadowOpacity:", 1.0f32);
    send_struct(corner_child, "setShadowRadius:", 0.0f64);
    send_struct(
        corner_child,
        "setShadowOffset:",
        Size {
            width: 18.0,
            height: 18.0,
        },
    );
    runtime::send(round_parent, "addSublayer:", &[corner_child]);
    for layer in [round, masked, shadowed, shadowed_round, round_parent] {
        runtime::send(host, "addSublayer:", &[layer]);
    }
    let pictures = screen_pictures(&[window], &Classes::find());
    assert!(
        pictures.iter().all(|picture| !picture.path.starts_with('\u{1}')),
        "every picture has its file: {pictures:?}"
    );
    // Round corners alone are cut where the pictures are shown (as Core
    // Animation does on the GPU), not drawn into one new picture: the
    // sublayer inside the round layer is still its own picture.
    assert!(
        pictures.iter().any(|picture| picture.area == (60.0, 60.0)),
        "the round layer's sublayer is shown as it is: {pictures:?}"
    );
    // The colour of the topmost picture not clear at a screen point.
    let seen = |x: f64, y: f64| -> [u8; 4] {
        for picture in pictures.iter().rev() {
            if !picture.shows_at(x, y) {
                continue;
            }
            let Some(back) = geometry::invert(picture.place) else {
                continue;
            };
            let (local_x, local_y) = geometry::apply(back, x, y);
            if !(0.0..picture.area.0).contains(&local_x) || !(0.0..picture.area.1).contains(&local_y) {
                continue;
            }
            let (bitmap, _) = drawing::decode(&std::fs::read(&picture.path).unwrap()).unwrap();
            let (pixel_x, pixel_y) = (
                (local_x / picture.area.0 * bitmap.width as f64) as usize,
                (local_y / picture.area.1 * bitmap.height as f64) as usize,
            );
            let at = pixel_y * bitmap.bytes_per_row + pixel_x * 4;
            let pixel: [u8; 4] = bitmap.data[at..at + 4].try_into().unwrap();
            if pixel[3] > 0 {
                return pixel;
            }
        }
        [0; 4]
    };
    assert_eq!(
        seen(30.0, 30.0),
        [0, 0, 255, 255],
        "the sublayer inside the round layer"
    );
    assert_eq!(seen(13.0, 13.0), [0; 4], "cut by the round corner");
    assert_eq!(seen(5.0, 30.0), [0; 4], "cut at the bounds");
    assert_eq!(seen(110.0, 30.0), [255, 0, 0, 255], "the mask lets it show");
    assert_eq!(seen(130.0, 30.0), [0; 4], "the mask is clear there");
    assert_eq!(seen(30.0, 120.0), [255, 0, 0, 255]);
    assert_eq!(
        seen(55.0, 145.0),
        [0, 0, 0, 255],
        "the shadow, 10 points right and down"
    );
    assert_eq!(seen(15.0, 145.0), [0; 4], "no shadow where it was moved away from");
    assert_eq!(seen(120.0, 120.0), [0, 0, 255, 255], "the round layer under a shadow");
    assert_eq!(
        seen(103.0, 103.0),
        [0; 4],
        "its corner cut, in the shadowed layer's picture too"
    );
    assert_eq!(
        seen(170.0, 120.0),
        [0, 0, 0, 255],
        "the shadow of a layer in a round layer's corner"
    );
}

/// A layer turned in 3D with perspective (`m34`) is drawn with it: its line
/// carries the projective part; turned away with `doubleSided` off, it
/// isn't drawn.
#[own_test]
fn layers_turned_in_3d_keep_their_perspective_and_back_faces_hide() {
    setup();
    let parent = new_view("UIView", rect(0.0, 0.0, 300.0, 300.0));
    let red = runtime::send(runtime::class_named("UIColor"), "redColor", &[]);
    let (near, away) = (
        new_view("UIView", rect(100.0, 100.0, 100.0, 100.0)),
        new_view("UIView", rect(0.0, 0.0, 50.0, 50.0)),
    );
    for card in [near, away] {
        runtime::send(card, "setBackgroundColor:", &[red]);
        runtime::send(parent, "addSubview:", &[card]);
    }
    let turned = |degrees: f64| {
        let (sine, cosine) = degrees.to_radians().sin_cos();
        let mut matrix = IDENTITY_3D;
        (matrix.0[0], matrix.0[2], matrix.0[8], matrix.0[10]) = (cosine, -sine, sine, cosine);
        matrix.0[3] = sine * 0.002; // then m34 = -1/500, as the game's CATransform3DRotate after it
        matrix.0[11] = -0.002 * cosine;
        matrix
    };
    send_struct(runtime::send(near, "layer", &[]), "setTransform:", turned(45.0));
    let away_layer = runtime::send(away, "layer", &[]);
    send_struct(away_layer, "setTransform:", turned(180.0));
    runtime::send(away_layer, "setDoubleSided:", &[0]);
    let pictures = flatten(&window(vec![snapshot(parent, &Classes::find(), 0)]));
    assert_eq!(pictures.len(), 1, "the card turned away is hidden: {pictures:?}");
    let text = encode((300.0, 300.0), &pictures);
    let fields: Vec<&str> = text.lines().nth(1).unwrap().split('\t').collect();
    assert_eq!(fields.len(), 20, "{text}");
    assert!(fields[16].parse::<f64>().unwrap() != 0.0, "{text}");
}

/// `doubleSided` NO hides only the layer's own contents, and only when its
/// plane faces away (its normal's z): a mirrored layer still shows, and
/// the sublayers of one turned away still draw (theirs default to YES).
#[own_test]
fn one_sided_layers_hide_only_their_own_contents_when_turned_away() {
    setup();
    let parent = new_view("UIView", rect(0.0, 0.0, 300.0, 300.0));
    let color = |name: &str| runtime::send(runtime::class_named("UIColor"), name, &[]);
    let (mirrored, away, inside) = (
        new_view("UIView", rect(0.0, 0.0, 50.0, 50.0)),
        new_view("UIView", rect(100.0, 100.0, 50.0, 50.0)),
        new_view("UIView", rect(10.0, 10.0, 20.0, 20.0)),
    );
    runtime::send(mirrored, "setBackgroundColor:", &[color("redColor")]);
    runtime::send(away, "setBackgroundColor:", &[color("blueColor")]);
    runtime::send(inside, "setBackgroundColor:", &[color("greenColor")]);
    runtime::send(parent, "addSubview:", &[mirrored]);
    runtime::send(parent, "addSubview:", &[away]);
    runtime::send(away, "addSubview:", &[inside]);
    let mut flip = IDENTITY_3D;
    flip.0[0] = -1.0; // CATransform3DMakeScale(-1, 1, 1)
    let mut turned = IDENTITY_3D;
    (turned.0[0], turned.0[10]) = (-1.0, -1.0); // half a turn about y
    for (view, transform) in [(mirrored, flip), (away, turned)] {
        let layer = runtime::send(view, "layer", &[]);
        send_struct(layer, "setTransform:", transform);
        runtime::send(layer, "setDoubleSided:", &[0]);
    }
    let pictures = flatten(&window(vec![snapshot(parent, &Classes::find(), 0)]));
    let paths: Vec<&str> = pictures.iter().map(|picture| picture.path.as_str()).collect();
    assert_eq!(
        paths,
        [color_path([1.0, 0.0, 0.0, 1.0]), color_path([0.0, 1.0, 0.0, 1.0])],
        "the mirrored card and the turned card's subview"
    );
}

/// A replicator's copies run its sublayers' animations `instanceDelay` apart.
#[own_test]
fn replicator_copies_run_instance_delay_apart() {
    setup();
    let parent = new_view("UIView", rect(0.0, 0.0, 300.0, 300.0));
    let replicator = new_layer("CAReplicatorLayer", rect(0.0, 0.0, 300.0, 300.0));
    runtime::send(replicator, "setInstanceCount:", &[2]);
    send_struct(replicator, "setInstanceDelay:", 0.1f64);
    let dot = new_layer("CALayer", rect(0.0, 0.0, 10.0, 10.0));
    runtime::send(
        dot,
        "setBackgroundColor:",
        &[runtime::send(runtime::class_named("UIColor"), "redColor", &[])],
    );
    runtime::send(replicator, "addSublayer:", &[dot]);
    runtime::send(runtime::send(parent, "layer", &[]), "addSublayer:", &[replicator]);
    let slide = runtime::send(
        runtime::class_named("CABasicAnimation"),
        "animationWithKeyPath:",
        &[string::make("position.x")],
    );
    runtime::send(slide, "setFromValue:", &[collections::number_float(5.0)]);
    runtime::send(slide, "setToValue:", &[collections::number_float(105.0)]);
    send_struct(slide, "setDuration:", 0.2f64);
    let start = run_loop::media_time() + FAR_AHEAD;
    send_struct(slide, "setBeginTime:", start);
    runtime::send(dot, "addAnimation:forKey:", &[slide, 0]);
    let sampling = Sampling {
        start: start + 0.15,
        step: 1.0,
        count: 1,
    };
    let node = with_sampling(sampling, || snapshot(parent, &Classes::find(), 0));
    let lefts: Vec<f64> = flatten(&window(vec![node]))
        .iter()
        .map(|picture| at(picture, 0.0, 0.0).0)
        .collect();
    assert_eq!(lefts, [75.0, 25.0], "the second copy 0.1 s behind");
    runtime::send(dot, "removeAllAnimations", &[]);
}

/// A 3D-rotated layer inside a composed group preserves its perspective warp.
///
/// Turned 60 degrees about y with `m34 = -1/200`, a 100-point square centred at `(100, 100)`
/// spans x 68 to 121, with its near left edge spanning y 36 to 164 and its far right edge 59 to
/// 141 rather than the affine skew from x 53 to 147.
#[own_test]
fn layers_turned_in_3d_keep_their_perspective_inside_groups() {
    setup();
    let _files = TEXT_FILES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let window = new_view("UIWindow", rect(0.0, 0.0, 200.0, 200.0));
    let group = new_layer("CALayer", rect(0.0, 0.0, 200.0, 200.0));
    runtime::send(group, "setShouldRasterize:", &[1]);
    send_struct(group, "setOpacity:", 0.5f32);
    let card = new_layer("CALayer", rect(50.0, 50.0, 100.0, 100.0));
    runtime::send(
        card,
        "setBackgroundColor:",
        &[drawing::make_color([1.0, 0.0, 0.0, 1.0])],
    );
    let (sine, cosine) = 60f64.to_radians().sin_cos();
    let mut turn = IDENTITY_3D;
    (turn.0[0], turn.0[2], turn.0[8], turn.0[10]) = (cosine, -sine, sine, cosine);
    // Then m34 = -1/200 (CATransform3DRotate's turn, then the perspective).
    (turn.0[3], turn.0[11]) = (-sine * -1.0 / 200.0, -cosine / 200.0);
    send_struct(card, "setTransform:", turn);
    runtime::send(group, "addSublayer:", &[card]);
    runtime::send(runtime::send(window, "layer", &[]), "addSublayer:", &[group]);
    let pictures = screen_pictures(&[window], &Classes::find());
    assert_eq!(pictures.len(), 1, "{pictures:?}");
    let picture = &pictures[0];
    let (bitmap, _) = drawing::decode(&std::fs::read(&picture.path).unwrap()).unwrap();
    let alpha_at = |x: f64, y: f64| {
        let (local_x, local_y) = (x - picture.place.tx, y - picture.place.ty);
        if !(0.0..picture.area.0).contains(&local_x) || !(0.0..picture.area.1).contains(&local_y) {
            return 0;
        }
        let (pixel_x, pixel_y) = (
            (local_x / picture.area.0 * bitmap.width as f64) as usize,
            (local_y / picture.area.1 * bitmap.height as f64) as usize,
        );
        bitmap.data[pixel_y * bitmap.bytes_per_row + pixel_x * 4 + 3]
    };
    assert!(alpha_at(100.0, 100.0) > 200, "the middle");
    assert!(alpha_at(70.0, 160.0) > 200, "the near edge reaches far down");
    assert_eq!(alpha_at(60.0, 100.0), 0, "nothing left of the near edge");
    assert_eq!(alpha_at(110.0, 150.0), 0, "the far side is shorter");
}

/// A rasterized layer is drawn as one picture and its opacity applies to
/// it as a whole (overlapping sublayers don't show through each other).
#[own_test]
fn rasterized_layers_fade_as_one_picture() {
    setup();
    let _files = TEXT_FILES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let rgba = drawing::make_color;
    let window = new_view("UIWindow", rect(0.0, 0.0, 200.0, 200.0));
    let group = new_layer("CALayer", rect(10.0, 10.0, 60.0, 60.0));
    runtime::send(group, "setShouldRasterize:", &[1]);
    send_struct(group, "setOpacity:", 0.5f32);
    for (color, frame) in [
        ([1.0, 0.0, 0.0, 1.0], rect(0.0, 0.0, 40.0, 40.0)),
        ([0.0, 0.0, 1.0, 1.0], rect(20.0, 20.0, 40.0, 40.0)),
    ] {
        let part = new_layer("CALayer", frame);
        runtime::send(part, "setBackgroundColor:", &[rgba(color)]);
        runtime::send(group, "addSublayer:", &[part]);
    }
    runtime::send(runtime::send(window, "layer", &[]), "addSublayer:", &[group]);
    let pictures = screen_pictures(&[window], &Classes::find());
    assert_eq!(pictures.len(), 1, "{pictures:?}");
    assert!((pictures[0].alpha - 0.5).abs() < 1e-9);
}
