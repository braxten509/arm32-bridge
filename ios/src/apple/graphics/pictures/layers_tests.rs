//! Unit tests for `CALayer` drawing order, shape strokes, sublayer transforms, and gravity.
//!
//! Run under `cargo test` for `crate::apple::graphics::pictures`. Uses `super::{cache, layers,
//! resolve, snapshot, test_support, types, walk}`, `crate::apple::core_data::{collections,
//! string}`, `crate::apple::graphics::{drawing, geometry, layers}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: shape-layer stroke tests, anchor/z-order/animation tests,
//! `sublayerTransform` tests, Core Animation draw-order tests, and `contentsGravity`/scale tests.

use super::cache::Classes;
use super::layers::{gravity_rect, layer_content};
use super::resolve::{box_path, color_path, drawn_file, CG_IMAGE_PREFIX};
use super::snapshot::snapshot;
use super::test_support::{at, new_layer, new_view, rect, send_struct, setup, view, window};
use super::types::{Shadow, END_MARK, GROUP_MARK};
use super::walk::flatten;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{self, Bitmap, Space, ALPHA_LAST};
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform, IDENTITY, IDENTITY_3D};
use crate::apple::graphics::layers as ca_layers;
use crate::apple_objects::runtime::{self, Id};

/// A shape layer strokes with its own `lineCap`, `lineJoin`, `miterLimit`,
/// `lineDashPattern` and `lineDashPhase` (as `-[CAShapeLayer
/// _renderForegroundInContext:]` sets them), on the screen and in a
/// picture of it (`renderInContext:`).
#[own_test]
fn shape_layers_stroke_with_their_caps_joins_and_dashes() {
    setup();
    let shape = runtime::send(runtime::class_named("CAShapeLayer"), "layer", &[]);
    send_struct(shape, "setFrame:", rect(0.0, 0.0, 30.0, 10.0));
    let path = drawing::new_path();
    drawing::path_move(path, Point { x: 4.0, y: 5.0 });
    drawing::path_line(path, Point { x: 20.0, y: 5.0 });
    runtime::send(shape, "setPath:", &[path]);
    runtime::send(shape, "setFillColor:", &[0]);
    runtime::send(shape, "setStrokeColor:", &[drawing::make_color([1.0, 0.0, 0.0, 1.0])]);
    send_struct(shape, "setLineWidth:", 4.0f64);
    runtime::send(shape, "setLineCap:", &[string::make("round")]);
    // On 4, off 8 from x 4; each dash gets round ends 2 long.
    let dashes: Vec<Id> = [4.0, 8.0]
        .iter()
        .map(|&length| collections::number_float(length))
        .collect();
    runtime::send(shape, "setLineDashPattern:", &[collections::array_from(&dashes)]);
    // The alpha at layer points, on the screen's picture and in a snapshot.
    let screen = || {
        let shown = layer_content(shape, rect(0.0, 0.0, 30.0, 10.0), &Classes::find(), 0.0)
            .pop()
            .expect("a shape picture");
        let file = drawn_file(&shown.path, 1.0).flatten().expect("drawn");
        let pixels = image::open(file).expect("a picture").to_rgba8();
        move |x: f64, y: f64| pixels.get_pixel((x - shown.rect.origin.x) as u32, (y - shown.rect.origin.y) as u32)[3]
    };
    let rendered = || {
        let context = drawing::test_begin_context(30.0, 10.0);
        runtime::send(shape, "renderInContext:", &[context]);
        let pixels = drawing::test_end_context();
        move |x: f64, y: f64| pixels[(y as usize * 30 + x as usize) * 4 + 3]
    };
    for (what, at) in [
        ("screen", Box::new(screen()) as Box<dyn Fn(f64, f64) -> u8>),
        ("snapshot", Box::new(rendered())),
    ] {
        assert!(at(3.5, 5.5) > 128, "{what}: a round end past the start");
        assert_eq!((at(6.5, 5.5), at(12.5, 5.5)), (255, 0), "{what}: on, then off");
    }
    send_struct(shape, "setLineDashPhase:", 4.0f64);
    for (what, at) in [
        ("screen", Box::new(screen()) as Box<dyn Fn(f64, f64) -> u8>),
        ("snapshot", Box::new(rendered())),
    ] {
        assert_eq!(
            (at(6.5, 5.5), at(12.5, 5.5)),
            (0, 255),
            "{what}: the dash moved by its phase"
        );
    }
}

/// A view's layer decides how it is drawn: it turns around its anchor
/// point, a higher `zPosition` puts it in front of its siblings, and a
/// running Core Animation animation shows over its own values.
#[own_test]
fn views_follow_their_layers_anchor_z_order_and_animations() {
    let _still = crate::apple::core_data::run_loop::hold_media_time();
    setup();
    let parent = new_view("UIView", rect(0.0, 0.0, 300.0, 300.0));
    let (turned, plain) = (
        new_view("UIView", rect(100.0, 100.0, 40.0, 20.0)),
        new_view("UIView", rect(0.0, 0.0, 10.0, 10.0)),
    );
    let color = |name: &str| runtime::send(runtime::class_named("UIColor"), name, &[]);
    runtime::send(turned, "setBackgroundColor:", &[color("redColor")]);
    runtime::send(plain, "setBackgroundColor:", &[color("blueColor")]);
    runtime::send(parent, "addSubview:", &[turned]);
    runtime::send(parent, "addSubview:", &[plain]);
    let layer = runtime::send(turned, "layer", &[]);
    send_struct(layer, "setAnchorPoint:", Point { x: 0.0, y: 0.0 });
    send_struct(
        turned,
        "setTransform:",
        Transform {
            a: 0.0,
            b: 1.0,
            c: -1.0,
            d: 0.0,
            tx: 0.0,
            ty: 0.0,
        },
    );
    send_struct(layer, "setZPosition:", 1.0f64);
    let animation = runtime::send(
        runtime::class_named("CABasicAnimation"),
        "animationWithKeyPath:",
        &[string::make("opacity")],
    );
    runtime::send(animation, "setFromValue:", &[collections::number_float(0.25)]);
    runtime::send(animation, "setToValue:", &[collections::number_float(0.25)]);
    send_struct(animation, "setDuration:", 100.0f64);
    runtime::send(
        runtime::send(plain, "layer", &[]),
        "addAnimation:forKey:",
        &[animation, 0],
    );
    let pictures = flatten(&window(vec![snapshot(parent, &Classes::find(), 0)]));
    let paths: Vec<&str> = pictures.iter().map(|picture| picture.path.as_str()).collect();
    assert_eq!(
        paths,
        [color_path([0.0, 0.0, 1.0, 1.0]), color_path([1.0, 0.0, 0.0, 1.0])],
        "the higher zPosition in front"
    );
    // Its top-left corner is the anchor: it stays where the position is.
    assert_eq!(at(&pictures[1], 0.0, 0.0), (120.0, 110.0));
    assert_eq!(at(&pictures[1], 40.0, 0.0), (120.0, 150.0));
    assert!(
        (pictures[0].alpha - 0.25).abs() < 1e-6,
        "animated opacity: {}",
        pictures[0].alpha
    );
    runtime::send(runtime::send(plain, "layer", &[]), "removeAllAnimations", &[]);
}

/// A layer's `sublayerTransform` moves and turns what is inside it about
/// its anchor point, in 3D before flattening: with a perspective there
/// (as card flips set it), a sublayer turned about y is drawn in
/// perspective.
#[own_test]
fn sublayer_transforms_move_and_turn_what_is_inside() {
    setup();
    let holder = new_view("UIView", rect(0.0, 0.0, 100.0, 100.0));
    let inner = new_view("UIView", rect(0.0, 0.0, 10.0, 10.0));
    runtime::send(
        inner,
        "setBackgroundColor:",
        &[runtime::send(runtime::class_named("UIColor"), "redColor", &[])],
    );
    runtime::send(holder, "addSubview:", &[inner]);
    let layer = runtime::send(holder, "layer", &[]);
    send_struct(
        layer,
        "setSublayerTransform:",
        ca_layers::affine_to_3d(Transform { tx: 5.0, ..IDENTITY }),
    );
    let pictures = flatten(&window(vec![snapshot(holder, &Classes::find(), 0)]));
    assert_eq!(at(&pictures[0], 0.0, 0.0), (5.0, 0.0), "moved by the sublayerTransform");
    // A perspective (m34) on the holder, the sublayer turned about y.
    let mut perspective = IDENTITY_3D;
    perspective.0[11] = -1.0 / 500.0;
    send_struct(layer, "setSublayerTransform:", perspective);
    let (cosine, sine) = (0.5f64.cos(), 0.5f64.sin());
    let mut turn = IDENTITY_3D;
    (turn.0[0], turn.0[2], turn.0[8], turn.0[10]) = (cosine, -sine, sine, cosine);
    send_struct(runtime::send(inner, "layer", &[]), "setTransform:", turn);
    let pictures = flatten(&window(vec![snapshot(holder, &Classes::find(), 0)]));
    assert!(
        pictures[0].perspective.is_some(),
        "drawn in perspective: {:?}",
        pictures[0]
    );
}

/// Layers draw in Core Animation order: shadow, background, contents, sublayers, then border.
///
/// Sublayers inserted at index 0 sit behind view subviews, higher `zPosition` sits in front,
/// hidden sublayers are omitted, and opacity multiplies down the hierarchy.
#[own_test]
fn layers_draw_in_core_animation_order() {
    setup();
    let rgba = drawing::make_color;
    let (red, green, blue, yellow, white) = (
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        [1.0, 1.0, 0.0, 1.0],
        [1.0, 1.0, 1.0, 1.0],
    );
    let window = new_view("UIWindow", rect(0.0, 0.0, 480.0, 320.0));
    let panel = new_view("UIView", rect(10.0, 20.0, 100.0, 50.0));
    runtime::send(window, "addSubview:", &[panel]);
    let child = new_view("UIView", rect(0.0, 0.0, 10.0, 10.0));
    runtime::send(child, "setBackgroundColor:", &[rgba(blue)]);
    runtime::send(panel, "addSubview:", &[child]);
    let host = runtime::send(panel, "layer", &[]);
    runtime::send(host, "setBackgroundColor:", &[rgba(red)]);
    send_struct(host, "setCornerRadius:", 8.0f64);
    send_struct(host, "setBorderWidth:", 2.0f64);
    runtime::send(host, "setBorderColor:", &[rgba(green)]);
    send_struct(host, "setShadowOpacity:", 0.5f32);
    let under = new_layer("CALayer", rect(0.0, 0.0, 100.0, 50.0));
    runtime::send(under, "setBackgroundColor:", &[rgba(yellow)]);
    runtime::send(host, "insertSublayer:atIndex:", &[under, 0]);
    let front = new_layer("CALayer", rect(0.0, 0.0, 5.0, 5.0));
    runtime::send(front, "setBackgroundColor:", &[rgba(white)]);
    send_struct(front, "setZPosition:", 1.0f64);
    runtime::send(host, "addSublayer:", &[front]);
    let over = new_layer("CALayer", rect(5.0, 5.0, 20.0, 10.0));
    let bitmap = Bitmap {
        width: 2,
        height: 1,
        bits_per_pixel: 32,
        bytes_per_row: 8,
        info: ALPHA_LAST,
        space: Space::Rgb,
        data: vec![255; 8],
    };
    runtime::send(over, "setContents:", &[drawing::make_image(bitmap)]);
    send_struct(over, "setOpacity:", 0.5f32);
    runtime::send(host, "addSublayer:", &[over]);
    let hidden = new_layer("CALayer", rect(0.0, 0.0, 5.0, 5.0));
    runtime::send(hidden, "setBackgroundColor:", &[rgba(white)]);
    runtime::send(hidden, "setHidden:", &[1]);
    runtime::send(host, "addSublayer:", &[hidden]);
    let pictures = flatten(&snapshot(window, &Classes::find(), 0));
    let kinds: Vec<String> = pictures
        .iter()
        .map(|picture| {
            if picture.path.starts_with(CG_IMAGE_PREFIX) {
                CG_IMAGE_PREFIX.into()
            } else {
                picture.path.clone()
            }
        })
        .collect();
    let mut rounded = view(Rect::new(0.0, 0.0, 100.0, 50.0), None, Vec::new());
    rounded.radius = 8.0;
    assert_eq!(
        kinds,
        [
            GROUP_MARK.to_string(),
            box_path(&rounded, rounded.frame.size, red, None),
            color_path(yellow),
            color_path(blue),
            CG_IMAGE_PREFIX.into(),
            color_path(white),
            box_path(&rounded, rounded.frame.size, [0.0; 4], Some((green, 2.0))),
            END_MARK.into(),
        ]
    );
    let shadow = pictures[0].group.as_ref().and_then(|group| group.shadow.clone());
    assert_eq!(
        shadow,
        Some(Shadow {
            color: [0.0, 0.0, 0.0, 0.5],
            radius: 3.0,
            offset: (0.0, -3.0),
            path: None
        }),
        "Core Animation's defaults"
    );
    let contents = &pictures[4];
    assert_eq!(
        (at(contents, 0.0, 0.0), contents.area, contents.alpha),
        ((15.0, 25.0), (20.0, 10.0), 0.5)
    );
}

/// Every `contentsGravity`, for a plain iOS layer (`contentsAreFlipped`:
/// Core Animation's `"top"` is the visual bottom) and a `geometryFlipped` one
/// (not flipped: `"top"` is the top). 20x20 contents in a 100x50 layer.
#[own_test]
fn contents_gravity_places_contents() {
    let size = Size {
        width: 100.0,
        height: 50.0,
    };
    // Name, then where it goes flipped (iOS's default) and not flipped.
    let table = [
        ("center", rect(40.0, 15.0, 20.0, 20.0), rect(40.0, 15.0, 20.0, 20.0)),
        ("top", rect(40.0, 30.0, 20.0, 20.0), rect(40.0, 0.0, 20.0, 20.0)),
        ("bottom", rect(40.0, 0.0, 20.0, 20.0), rect(40.0, 30.0, 20.0, 20.0)),
        ("left", rect(0.0, 15.0, 20.0, 20.0), rect(0.0, 15.0, 20.0, 20.0)),
        ("right", rect(80.0, 15.0, 20.0, 20.0), rect(80.0, 15.0, 20.0, 20.0)),
        ("topLeft", rect(0.0, 30.0, 20.0, 20.0), rect(0.0, 0.0, 20.0, 20.0)),
        ("topRight", rect(80.0, 30.0, 20.0, 20.0), rect(80.0, 0.0, 20.0, 20.0)),
        ("bottomLeft", rect(0.0, 0.0, 20.0, 20.0), rect(0.0, 30.0, 20.0, 20.0)),
        ("bottomRight", rect(80.0, 0.0, 20.0, 20.0), rect(80.0, 30.0, 20.0, 20.0)),
        ("resize", rect(0.0, 0.0, 100.0, 50.0), rect(0.0, 0.0, 100.0, 50.0)),
        ("resizeAspect", rect(25.0, 0.0, 50.0, 50.0), rect(25.0, 0.0, 50.0, 50.0)),
        (
            "resizeAspectFill",
            rect(0.0, -25.0, 100.0, 100.0),
            rect(0.0, -25.0, 100.0, 100.0),
        ),
    ];
    for (name, flipped, upright) in table {
        assert_eq!(gravity_rect(name, (20.0, 20.0), size, true), flipped, "{name}, flipped");
        assert_eq!(
            gravity_rect(name, (20.0, 20.0), size, false),
            upright,
            "{name}, geometryFlipped"
        );
    }
}

/// A `CGImage` as a layer's contents shows at `contentsScale` pixels per
/// point where its gravity puts it; `geometryFlipped` turns `"bottom"` up.
#[own_test]
fn cg_image_contents_follow_scale_and_gravity() {
    setup();
    let window = new_view("UIWindow", rect(0.0, 0.0, 200.0, 200.0));
    let host = runtime::send(window, "layer", &[]);
    let layer = new_layer("CALayer", rect(10.0, 10.0, 100.0, 100.0));
    let bitmap = Bitmap {
        width: 40,
        height: 20,
        bits_per_pixel: 32,
        bytes_per_row: 160,
        info: ALPHA_LAST,
        space: Space::Rgb,
        data: vec![255; 3200],
    };
    runtime::send(layer, "setContents:", &[drawing::make_image(bitmap)]);
    send_struct(layer, "setContentsScale:", 2.0f64);
    runtime::send(layer, "setContentsGravity:", &[string::make("bottomRight")]);
    runtime::send(host, "addSublayer:", &[layer]);
    let contents = || {
        let pictures = flatten(&snapshot(window, &Classes::find(), 0));
        let picture = pictures
            .into_iter()
            .find(|picture| picture.path.starts_with(CG_IMAGE_PREFIX))
            .expect("the contents");
        (at(&picture, 0.0, 0.0), picture.area)
    };
    assert_eq!(
        contents(),
        ((90.0, 10.0), (20.0, 10.0)),
        "40x20 pixels at 2x, Core Animation's bottom: the visual top"
    );
    runtime::send(layer, "setGeometryFlipped:", &[1]);
    assert_eq!(runtime::send(layer, "contentsAreFlipped", &[]) & 0xFF, 0);
    assert_eq!(contents(), ((90.0, 100.0), (20.0, 10.0)), "geometryFlipped: the bottom");
}
