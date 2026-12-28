//! Unit tests for `CATransition`, `UIView` transitions, bounds animation, and multi-frame lists.
//!
//! Run under `cargo test` for `crate::apple::graphics::pictures`. Uses `super::{cache, encode,
//! resolve, snapshot, test_support, transitions, types, walk}`, `crate::apple::core_data::{
//! collections, run_loop, string}`, `crate::apple::graphics::{animation, drawing, geometry,
//! layers}`, `crate::apple_objects::runtime`, and `crate::apple::screens::views`.
//!
//! Main parts, in order: transition old-frame capture (GL, layer, timing, groups), UIKit view
//! transition mapping, bounds-around-center scaling, and moving-view coming-frame encoding.

use std::sync::Arc;

use super::cache::Classes;
use super::encode::{encode, encode_frames};
use super::resolve::{color_path, compose_groups, resolve};
use super::snapshot::snapshot;
use super::test_support::{at, new_layer, new_view, rect, send_struct, setup, view, window, FAR_AHEAD, TEXT_FILES};
use super::transitions::{layer_pictures, pick_transitions, screen_seen, TRANSITIONS};
use super::types::{with_gl_contents, with_sampling, Picture, Sampling};
use super::walk::frames;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::geometry::Point;
use crate::apple::graphics::{animation, drawing, layers};
use crate::apple::screens::views;
use crate::apple_objects::runtime::{self, Id, Sel};

/// The old side of a transition shows a GL view's last frame (Core Animation
/// renders the `CAEAGLLayer`'s contents into it), so what lies behind the GL
/// view can't show through once the game deleted its framebuffer.
#[own_test]
fn transitions_old_side_keeps_gl_views_last_frame() {
    let full = rect(0.0, 0.0, 960.0, 540.0);
    let mut gl = view(full, None, vec![]);
    (gl.gl, gl.gl_layer, gl.layer) = (true, 0x100, 0x100);
    let hud = view(rect(10.0, 10.0, 50.0, 50.0), Some("hud.png"), vec![]);
    let mut container = view(
        full,
        None,
        vec![Arc::new(view(full, None, vec![Arc::new(gl), Arc::new(hud)]))],
    );
    container.layer = 0x20;
    let mut root = window(vec![Arc::new(container)]);
    root.background = Some([1.0, 1.0, 1.0, 1.0]);
    let windows = [Arc::new(root)];
    let old = with_gl_contents(Some((0x100, "frame.png".into())), || {
        layer_pictures(&windows, 0x20, 0, None)
    })
    .unwrap();
    assert_eq!(
        old.iter().map(|picture| picture.path.as_str()).collect::<Vec<_>>(),
        ["frame.png", "hud.png"]
    );
    assert_eq!(
        (at(&old[0], 0.0, 0.0), at(&old[0], 960.0, 540.0), old[0].alpha),
        ((0.0, 0.0), (960.0, 540.0), 1.0)
    );
    let other = with_gl_contents(Some((0x200, "frame.png".into())), || {
        layer_pictures(&windows, 0x20, 0, None)
    })
    .unwrap();
    assert_eq!(
        other.iter().map(|picture| picture.path.as_str()).collect::<Vec<_>>(),
        ["hud.png"]
    );
}

/// A `CATransition` brackets only its own layer from old pictures to new pictures.
///
/// The encoded list emits the transition header (type, subtype, duration, begin time, timing
/// curve, progress, layer place/size, and fixed clip), old pictures, `! to`, new pictures, and
/// `! end`, while sibling views stay outside. Any key maps to `"transition"`.
#[own_test]
fn transition_takes_only_its_layer_from_old_pictures_to_new() {
    setup();
    let color = |name: &str| runtime::send(runtime::class_named("UIColor"), name, &[]);
    let window = new_view("UIWindow", rect(0.0, 0.0, 320.0, 480.0));
    let (beside, card, inside) = (
        new_view("UIView", rect(0.0, 0.0, 100.0, 100.0)),
        new_view("UIView", rect(50.0, 0.0, 100.0, 100.0)),
        new_view("UIView", rect(10.0, 10.0, 20.0, 20.0)),
    );
    // The card sits in a holder that clips: that clip stays where it is while the card moves.
    let holder = new_view("UIView", rect(50.0, 0.0, 200.0, 200.0));
    runtime::send(holder, "setClipsToBounds:", &[1]);
    runtime::send(beside, "setBackgroundColor:", &[color("redColor")]);
    runtime::send(card, "setBackgroundColor:", &[color("greenColor")]);
    runtime::send(inside, "setBackgroundColor:", &[color("blueColor")]);
    runtime::send(window, "addSubview:", &[beside]);
    runtime::send(window, "addSubview:", &[holder]);
    runtime::send(holder, "addSubview:", &[card]);
    runtime::send(card, "addSubview:", &[inside]);
    let nodes = || vec![snapshot(window, &Classes::find(), 0)];
    screen_seen(nodes(), None);
    let transition = runtime::send(runtime::class_named("CATransition"), "animation", &[]);
    runtime::send(transition, "setType:", &[string::make("push")]);
    runtime::send(transition, "setSubtype:", &[string::make("fromRight")]);
    send_struct(transition, "setDuration:", 0.5f64);
    let curve = runtime::send(
        runtime::class_named("CAMediaTimingFunction"),
        "functionWithName:",
        &[string::make("easeInEaseOut")],
    );
    runtime::send(transition, "setTimingFunction:", &[curve]);
    let layer = runtime::send(card, "layer", &[]);
    runtime::send(layer, "addAnimation:forKey:", &[transition, string::make("x")]);
    let keys = collections::array_items(runtime::send(layer, "animationKeys", &[]));
    assert_eq!(keys.into_iter().map(string::get).collect::<Vec<_>>(), ["transition"]);
    runtime::send(inside, "setBackgroundColor:", &[color("yellowColor")]);
    pick_transitions();
    let text = encode((320.0, 480.0), &frames(&nodes(), 1).remove(0));
    runtime::send(layer, "removeAllAnimations", &[]);
    pick_transitions();
    let lines: Vec<&str> = text.lines().skip(1).collect();
    let shown: Vec<String> = lines
        .iter()
        .map(|line| {
            if line.starts_with('!') {
                line.split('\t').take(4).collect::<Vec<_>>().join(" ")
            } else {
                line.rsplit('\t').next().unwrap().to_string()
            }
        })
        .collect();
    let [red, green, blue, yellow] = [
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        [1.0, 1.0, 0.0, 1.0],
    ]
    .map(color_path);
    assert_eq!(
        shown,
        [
            red,
            "! transition push fromRight".into(),
            green.clone(),
            blue,
            "! to".into(),
            green,
            yellow,
            "! end".into()
        ],
        "{text}"
    );
    let fields: Vec<&str> = lines[1].split('\t').collect();
    assert_eq!(fields[4], "500", "{text}");
    assert_eq!(
        fields[6..],
        ["0.42", "0", "0.58", "1", "0", "1", "1", "0", "0", "1", "100", "0", "100", "100", "50", "0", "200", "200"],
        "curve, progress, the card's place and size, the clip around it that doesn't move"
    );
}

/// A transition captures its old pictures at the moment the transition begins.
///
/// Even when the previous screen list was produced earlier during a busy turn, sampling uses the
/// transition's begin time rather than the start of the older list—both for baked multi-frame
/// lists and single-frame live lists.
#[own_test]
fn transitions_old_pictures_are_screen_as_it_begins() {
    setup();
    for count in [5, 1] {
        let window = new_view("UIWindow", rect(0.0, 0.0, 320.0, 480.0));
        let holder = new_view("UIView", rect(0.0, 0.0, 320.0, 480.0));
        let cover = new_view("UIView", rect(0.0, 0.0, 320.0, 480.0));
        runtime::send(
            cover,
            "setBackgroundColor:",
            &[runtime::send(runtime::class_named("UIColor"), "blackColor", &[])],
        );
        runtime::send(holder, "addSubview:", &[cover]);
        runtime::send(window, "addSubview:", &[holder]);
        let dim = runtime::send(
            runtime::class_named("CABasicAnimation"),
            "animationWithKeyPath:",
            &[string::make("opacity")],
        );
        runtime::send(dim, "setFromValue:", &[collections::number_float(0.0)]);
        runtime::send(dim, "setToValue:", &[collections::number_float(1.0)]);
        send_struct(dim, "setDuration:", 0.4f64);
        let start = run_loop::media_time() + FAR_AHEAD;
        send_struct(dim, "setBeginTime:", start);
        runtime::send(runtime::send(cover, "layer", &[]), "addAnimation:forKey:", &[dim, 0]);
        let sampling = Sampling {
            start,
            step: 0.1,
            count,
        };
        screen_seen(
            with_sampling(sampling, || vec![snapshot(window, &Classes::find(), 0)]),
            Some(sampling),
        );
        let fade = runtime::send(runtime::class_named("CATransition"), "animation", &[]);
        runtime::send(fade, "setType:", &[string::make("fade")]);
        send_struct(fade, "setDuration:", 0.5f64);
        send_struct(fade, "setBeginTime:", start + 0.3);
        let layer = runtime::send(holder, "layer", &[]);
        runtime::send(layer, "addAnimation:forKey:", &[fade, 0]);
        pick_transitions();
        let old = TRANSITIONS
            .with(|items| {
                items
                    .borrow()
                    .iter()
                    .find(|transition| transition.layer == layer)
                    .map(|transition| transition.old.clone())
            })
            .expect("the fade runs");
        runtime::send(layer, "removeAllAnimations", &[]);
        pick_transitions();
        let black = color_path([0.0, 0.0, 0.0, 1.0]);
        let shown = old
            .iter()
            .find(|picture| picture.path == black)
            .map(|picture| picture.alpha);
        assert!(
            shown.is_some_and(|alpha| (alpha - 0.75).abs() < 0.05),
            "the cover as the fade begins (0.3 s into its 0.4 s), {count} frame(s) in the list: {shown:?}"
        );
    }
}

/// A transition inside a group drawn as one picture (here a rasterized,
/// faded parent) still runs: the group is drawn once as it was and once
/// as it is, and the two dissolve along the transition's timing (a slide
/// or flip of one layer can't be drawn inside the group's one picture).
#[own_test]
fn transition_inside_group_dissolves_groups_old_and_new_pictures() {
    setup();
    let _files = TEXT_FILES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let rgba = drawing::make_color;
    let window = new_view("UIWindow", rect(0.0, 0.0, 200.0, 200.0));
    let group = new_layer("CALayer", rect(10.0, 10.0, 100.0, 100.0));
    runtime::send(group, "setShouldRasterize:", &[1]);
    send_struct(group, "setOpacity:", 0.5f32);
    let card = new_layer("CALayer", rect(10.0, 10.0, 50.0, 50.0));
    runtime::send(card, "setBackgroundColor:", &[rgba([1.0, 0.0, 0.0, 1.0])]);
    runtime::send(group, "addSublayer:", &[card]);
    runtime::send(runtime::send(window, "layer", &[]), "addSublayer:", &[group]);
    let nodes = || vec![snapshot(window, &Classes::find(), 0)];
    screen_seen(nodes(), None);
    let transition = runtime::send(runtime::class_named("CATransition"), "animation", &[]);
    runtime::send(transition, "setType:", &[string::make("push")]);
    send_struct(transition, "setDuration:", 0.5f64);
    runtime::send(card, "addAnimation:forKey:", &[transition, 0]);
    runtime::send(card, "setBackgroundColor:", &[rgba([0.0, 0.0, 1.0, 1.0])]);
    pick_transitions();
    let pictures = compose_groups(resolve(frames(&nodes(), 1).remove(0)));
    runtime::send(card, "removeAllAnimations", &[]);
    pick_transitions();
    let text = encode((200.0, 200.0), &pictures);
    let lines: Vec<&str> = text.lines().skip(1).collect();
    let shown: Vec<String> = lines
        .iter()
        .map(|line| {
            if line.starts_with('!') {
                line.split('\t').take(4).collect::<Vec<_>>().join(" ")
            } else {
                "picture".into()
            }
        })
        .collect();
    assert_eq!(
        shown,
        ["! transition fade ", "picture", "! to", "picture", "! end"],
        "{text}"
    );
    assert_ne!(
        lines[1].rsplit('\t').next(),
        lines[3].rsplit('\t').next(),
        "the group as it was and as it is"
    );
    assert_eq!(lines[0].split('\t').nth(4), Some("500"), "the transition's own time");
}

/// UIKit view transitions install matching `CATransition` animations on the view's layer.
///
/// Mirrors `+[UIViewAnimationState popAnimationState]`: flips map to `"oglFlip"`, curls map to
/// `"pageCurl"` / `"pageUnCurl"`, and cross-dissolve maps to `"fade"`, with the block's duration,
/// curve (defaulting to ease-in-out), and `"both"` fill mode.
#[own_test]
fn view_transitions_are_uikits_catransitions_on_view() {
    setup();
    let target = new_view("UIView", rect(0.0, 0.0, 100.0, 100.0));
    let layer = runtime::send(target, "layer", &[]);
    let ui_view = runtime::class_named("UIView");
    let shown = || {
        let transition = runtime::send(layer, "animationForKey:", &[string::make("transition")]);
        assert_ne!(transition, 0, "a transition on the view's layer");
        let text = |name: &str| match runtime::send(transition, name, &[]) {
            0 => String::new(),
            value => string::get(value),
        };
        let duration = views::property_get(transition, "duration").map(f64::from_bits);
        let curve = animation::curve_of(runtime::send(transition, "timingFunction", &[])).map(|curve| curve.0);
        runtime::send(layer, "removeAllAnimations", &[]);
        (text("type"), text("subtype"), duration, curve, text("fillMode"))
    };
    let selector = runtime::sel("transitionWithView:duration:options:animations:completion:");
    let transition_with: extern "C" fn(Id, Sel, Id, f64, usize, usize, usize) =
        unsafe { std::mem::transmute(runtime::imp_for(ui_view, selector).unwrap()) };
    transition_with(ui_view, selector, target, 0.3, 6 << 20, 0, 0);
    assert_eq!(
        shown(),
        (
            "oglFlip".into(),
            "fromTop".into(),
            Some(0.3),
            Some([0.42, 0.0, 0.58, 1.0]),
            "both".into()
        )
    );
    transition_with(ui_view, selector, target, 0.5, 5 << 20 | 1 << 8 | 3 << 16, 0, 0);
    assert_eq!(
        shown(),
        (
            "fade".into(),
            String::new(),
            Some(0.5),
            Some([0.0, 0.0, 1.0, 1.0]),
            "both".into()
        ),
        "a cross-dissolve, linear"
    );
    runtime::send(ui_view, "beginAnimations:context:", &[0, 0]);
    send_struct(ui_view, "setAnimationDuration:", 0.4f64);
    runtime::send(ui_view, "setAnimationTransition:forView:cache:", &[3, target, 1]);
    runtime::send(ui_view, "commitAnimations", &[]);
    assert_eq!(
        shown(),
        (
            "pageCurl".into(),
            String::new(),
            Some(0.4),
            Some([0.42, 0.0, 0.58, 1.0]),
            "both".into()
        ),
        "an iOS 3 block's curl up"
    );
}

/// A view resized in place (`setBounds:` keeps its centre) grows around
/// its anchor on the way, as Core Animation draws a layer's bounds about
/// its position.
#[own_test]
fn view_growing_in_place_grows_around_its_middle() {
    setup();
    let target = new_view("UIView", rect(0.0, 0.0, 100.0, 100.0));
    views::send_rect(target, "setBounds:", rect(0.0, 0.0, 200.0, 100.0));
    let animation = runtime::send(
        runtime::class_named("CABasicAnimation"),
        "animationWithKeyPath:",
        &[string::make("bounds")],
    );
    runtime::send(
        animation,
        "setFromValue:",
        &[layers::boxed("valueWithCGRect:", rect(0.0, 0.0, 100.0, 100.0))],
    );
    send_struct(animation, "setDuration:", 1.0f64);
    let start = run_loop::media_time() + FAR_AHEAD;
    send_struct(animation, "setBeginTime:", start);
    runtime::send(
        runtime::send(target, "layer", &[]),
        "addAnimation:forKey:",
        &[animation, 0],
    );
    let sampling = Sampling {
        start: start + 0.5,
        step: 0.25,
        count: 1,
    };
    let node = with_sampling(sampling, || snapshot(target, &Classes::find(), 0));
    assert!(
        (node.frame.size.width - 150.0).abs() < 1e-6 && (node.frame.origin.x + 25.0).abs() < 1e-6,
        "half grown about x = 50: {:?}",
        node.frame
    );
}

/// Moving views sample their coming frames and encode frame timestamps in nanoseconds.
#[own_test]
fn moving_views_send_their_coming_frames() {
    setup();
    let parent = new_view("UIView", rect(0.0, 0.0, 300.0, 300.0));
    // Already at its end, as a game sets it before animating there.
    let moving = new_view("UIView", rect(100.0, 0.0, 10.0, 10.0));
    runtime::send(
        moving,
        "setBackgroundColor:",
        &[runtime::send(runtime::class_named("UIColor"), "redColor", &[])],
    );
    runtime::send(parent, "addSubview:", &[moving]);
    let animation = runtime::send(
        runtime::class_named("CABasicAnimation"),
        "animationWithKeyPath:",
        &[string::make("position")],
    );
    runtime::send(
        animation,
        "setFromValue:",
        &[layers::boxed("valueWithCGPoint:", Point { x: 5.0, y: 5.0 })],
    );
    runtime::send(
        animation,
        "setToValue:",
        &[layers::boxed("valueWithCGPoint:", Point { x: 105.0, y: 5.0 })],
    );
    send_struct(animation, "setDuration:", 1.0f64);
    let layer = runtime::send(moving, "layer", &[]);
    // Begins at a set time, so a slow machine doesn't move it on before sampling.
    let start = run_loop::media_time() + FAR_AHEAD;
    send_struct(animation, "setBeginTime:", start);
    runtime::send(layer, "addAnimation:forKey:", &[animation, 0]);
    let sampling = Sampling {
        start,
        step: 0.25,
        count: 5,
    };
    let node = with_sampling(sampling, || snapshot(parent, &Classes::find(), 0));
    let sampled = frames(&[Arc::new(window(vec![node]))], sampling.count);
    let lefts: Vec<f64> = sampled.iter().map(|frame| at(&frame[0], 0.0, 0.0).0).collect();
    assert_eq!(
        lefts,
        [0.0, 25.0, 50.0, 75.0, 100.0],
        "each frame where the animation has it then"
    );
    let timed: Vec<(f64, Vec<Picture>)> = sampled
        .into_iter()
        .enumerate()
        .map(|(frame_index, frame)| (start + frame_index as f64 * 0.25, frame))
        .collect();
    let text = encode_frames((300.0, 300.0), &timed);
    let times: Vec<i64> = text
        .lines()
        .filter_map(|line| line.strip_prefix("@\t"))
        .map(|value| value.parse().unwrap())
        .collect();
    assert_eq!(times.len(), 4, "{text}");
    assert!(
        times
            .windows(2)
            .all(|pair| (pair[1] - pair[0] - 250_000_000).abs() < 1000),
        "{times:?}"
    );
    assert_eq!(
        text.lines()
            .next()
            .unwrap()
            .split('\t')
            .nth(2)
            .map(|value| value.parse::<i64>().unwrap()),
        Some((start * 1e9) as i64)
    );
    runtime::send(layer, "removeAllAnimations", &[]);
}
