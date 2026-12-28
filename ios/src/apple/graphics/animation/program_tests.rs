//! Unit tests for keyframe interpolation, 3D transform slerp, path/cumulative playback, and `Program`.
//!
//! Runs under `#[cfg(feature = "own_tests")]` via `super`. Exercises `super::{curves, layer_bridge, objects, program,
//! query, running, timing, values}`, `super::super::{drawing, geometry, layers}`,
//! `crate::apple::core_data::{collections, run_loop, string}`, `crate::apple_objects::runtime`, and
//! `crate::loader::run::setup`.
//!
//! Main parts, in order: test helpers (`setup`, `close`, `basic`, `scale_and_turn`, `number_of`),
//! keyframe/transform/path interpolation tests, and compiled `Program` and `CAAnimationGroup` tests.

use std::sync::{Arc, Once};

use super::super::geometry::{decompose, transform_3d_make_rotation, Point, Transform3D, IDENTITY_3D};
use super::super::{drawing, layers};
use super::curves::function_with_name;
use super::layer_bridge::{layer_animation_for_key, layer_remove_all_animations};
use super::objects::{
    anim_set_begin, anim_set_calculation_mode, anim_set_cumulative, anim_set_duration, anim_set_fill_mode,
    anim_set_from, anim_set_key_times, anim_set_path, anim_set_repeat_count, anim_set_rotation_mode, anim_set_timing,
    anim_set_timings, anim_set_to, anim_set_values, anim_with_key_path, number,
};
use super::program::{present, value_at, Program, ProgramKind, Property};
use super::query::{presented_at, programs};
use super::running::{add, commit_at};
use super::timing::Timing;
use super::values::{Shown, Value};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple_objects::runtime::{self, Id};

fn setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(crate::loader::run::setup);
}

fn close(first: f64, second: f64) -> bool {
    (first - second).abs() < 1e-3
}

fn basic(path: &str, from: Id, to: Id) -> Id {
    let animation = anim_with_key_path(runtime::class_named("CABasicAnimation"), 0, string::make(path));
    anim_set_from(animation, 0, from);
    anim_set_to(animation, 0, to);
    animation
}

/// Extracts `x` scale, `y` scale, and `z`-axis rotation (radians) from a 4x4 transform.
fn scale_and_turn(matrix: Transform3D) -> (f64, f64, f64) {
    let parts = decompose(matrix).unwrap();
    (parts.scale[0], parts.scale[1], parts.angles()[2])
}

fn number_of(found: Option<(String, Value)>) -> f64 {
    match found {
        Some((_, Value::Number(value))) => value,
        other => panic!("{other:?}"),
    }
}

/// Keyframes interpolate across explicit or uniform key times, support discrete steps,
/// and transform animations rotate cleanly through their angle.
#[own_test]
fn keyframes_and_transforms_interpolate() {
    setup();
    let class = runtime::class_named("CAKeyframeAnimation");
    let hop = anim_with_key_path(class, 0, string::make("transform.scale"));
    let numbers = |list: &[f64]| {
        collections::array_from(
            &list
                .iter()
                .map(|&value| collections::number_float(value))
                .collect::<Vec<_>>(),
        )
    };
    anim_set_values(hop, 0, numbers(&[1.0, 2.0, 1.0]));
    let model = Shown::new(1.0, Point::default(), IDENTITY_3D, None);
    assert!(close(
        value_at(hop, 0.25, 0.0, &model)
            .map(|(_, value)| match value {
                Value::Number(scalar) => scalar,
                _ => 0.0,
            })
            .unwrap(),
        1.5
    ));
    anim_set_key_times(hop, 0, numbers(&[0.0, 0.8, 1.0]));
    assert!(close(
        match value_at(hop, 0.4, 0.0, &model).unwrap().1 {
            Value::Number(scalar) => scalar,
            _ => 0.0,
        },
        1.5
    ));
    anim_set_calculation_mode(hop, 0, string::make("discrete"));
    assert_eq!(value_at(hop, 0.9, 0.0, &model).unwrap().1, Value::Number(2.0));
    let mut shown = model;
    shown.set("transform.scale", Value::Number(2.0));
    shown.set("transform.rotation.z", Value::Number(std::f64::consts::FRAC_PI_2));
    let (scale_x, scale_y, angle) = scale_and_turn(shown.transform);
    assert!(close(scale_x, 2.0) && close(scale_y, 2.0) && close(angle, std::f64::consts::FRAC_PI_2));
    // Halfway from identity to a 3-radian turn is a 1.5-radian turn, not a squash.
    let turn = transform_3d_make_rotation(3.0, 0.0, 0.0, 1.0);
    let half = Value::lerp(Value::Transform(IDENTITY_3D), Value::Transform(turn), 0.5).unwrap();
    let Value::Transform(matrix) = half else { panic!() };
    let (scale_x, _, angle) = scale_and_turn(matrix);
    assert!(close(scale_x, 1.0) && close(angle, 1.5));
}

/// Cumulative animations accumulate each lap's end, paced keyframes ignore per-segment
/// timing functions, and path animations move at uniform speed while optionally rotating.
#[own_test]
fn cumulative_paced_and_path_animations() {
    setup();
    let layer = runtime::send(
        runtime::send(runtime::class_named("CALayer"), "alloc", &[]),
        "init",
        &[],
    );
    let model = Shown::new(1.0, Point::default(), IDENTITY_3D, None);
    let step = basic(
        "position.x",
        collections::number_float(0.0),
        collections::number_float(10.0),
    );
    // Long duration so concurrent tests driving the main loop cannot expire it early.
    anim_set_duration(step, 0, 100.0);
    anim_set_repeat_count(step, 0, 2.0);
    anim_set_cumulative(step, 0, 1);
    anim_set_fill_mode(step, 0, string::make("forwards"));
    add(layer, step, string::make("step"));
    let begin = number(
        layer_animation_for_key(layer, 0, string::make("step")),
        "beginTime",
        0.0,
    );
    assert!(close(presented_at(layer, model, begin + 50.0).position.x, 5.0));
    assert!(
        close(presented_at(layer, model, begin + 150.0).position.x, 15.0),
        "second lap starts at the first's end"
    );
    assert!(
        close(presented_at(layer, model, begin + 900.0).position.x, 20.0),
        "held at the end of both laps"
    );
    layer_remove_all_animations(layer, 0);

    let class = runtime::class_named("CAKeyframeAnimation");
    let paced = anim_with_key_path(class, 0, string::make("position.x"));
    let numbers = |list: &[f64]| {
        collections::array_from(
            &list
                .iter()
                .map(|&value| collections::number_float(value))
                .collect::<Vec<_>>(),
        )
    };
    anim_set_values(paced, 0, numbers(&[0.0, 10.0, 40.0]));
    anim_set_calculation_mode(paced, 0, string::make("paced"));
    let ease_in = function_with_name(runtime::class_named("CAMediaTimingFunction"), 0, string::make("easeIn"));
    anim_set_timings(paced, 0, collections::array_from(&[ease_in, ease_in]));
    assert!(close(number_of(value_at(paced, 0.125, 0.0, &model)), 5.0));
    assert!(close(number_of(value_at(paced, 0.5, 0.0, &model)), 20.0));

    let path = drawing::new_path();
    drawing::path_move(path, Point { x: 0.0, y: 0.0 });
    drawing::path_line(path, Point { x: 100.0, y: 0.0 });
    drawing::path_line(path, Point { x: 100.0, y: 100.0 });
    let along = anim_with_key_path(class, 0, string::make("position"));
    anim_set_path(along, 0, path);
    anim_set_duration(along, 0, 100.0);
    anim_set_rotation_mode(along, 0, string::make("auto"));
    add(layer, along, string::make("along"));
    let begin = number(
        layer_animation_for_key(layer, 0, string::make("along")),
        "beginTime",
        0.0,
    );
    let quarter = presented_at(layer, model, begin + 25.0);
    assert!(
        close(quarter.position.x, 50.0) && close(quarter.position.y, 0.0),
        "{quarter:?}"
    );
    let late = presented_at(layer, model, begin + 75.0);
    assert!(
        close(late.position.x, 100.0) && close(late.position.y, 50.0),
        "{late:?}"
    );
    assert!(
        close(scale_and_turn(late.transform).2, std::f64::consts::FRAC_PI_2),
        "turned down the path"
    );
    layer_remove_all_animations(layer, 0);
}

/// A 3D turn past a quarter (a card flipped about `y`) rotates about `y` the whole way:
/// halfway to 170 degrees is 85 degrees about `y`.
#[own_test]
fn transforms_turn_in_3d() {
    // CATransform3DMakeRotation(170°, 0, 1, 0).
    let (sine, cosine) = 170f64.to_radians().sin_cos();
    let mut flip = IDENTITY_3D;
    (flip.0[0], flip.0[2], flip.0[8], flip.0[10]) = (cosine, -sine, sine, cosine);
    let Some(Value::Transform(half)) = Value::lerp(Value::Transform(IDENTITY_3D), Value::Transform(flip), 0.5) else {
        panic!()
    };
    assert!(
        close(half.0[0], 85f64.to_radians().cos())
            && close(half.0[1], 0.0)
            && close(half.0[2], -(85f64.to_radians().sin())),
        "{half:?}"
    );
}

/// Compiled programs finalize at commit and evaluate cleanly at arbitrary timestamps.
///
/// A slide added without a `beginTime` starts at its commit, a `fromValue`-only animation interpolates
/// toward the model value supplied to `present`, and past the end both revert to the model.
#[own_test]
fn programs_are_finished_at_the_commit_and_shown_at_any_moment() {
    let _still = run_loop::hold_media_time();
    setup();
    run_loop::as_main(|| {
        let layer = runtime::send(
            runtime::send(runtime::class_named("CALayer"), "alloc", &[]),
            "init",
            &[],
        );
        let linear = function_with_name(runtime::class_named("CAMediaTimingFunction"), 0, string::make("linear"));
        let slide = basic(
            "position.x",
            collections::number_float(0.0),
            collections::number_float(100.0),
        );
        anim_set_duration(slide, 0, 0.25);
        anim_set_timing(slide, 0, linear);
        add(layer, slide, string::make("slide"));
        let fade = basic("opacity", collections::number_float(0.0), 0);
        anim_set_duration(fade, 0, 0.25);
        anim_set_timing(fade, 0, linear);
        add(layer, fade, string::make("fade"));
        let asked = number(
            layer_animation_for_key(layer, 0, string::make("slide")),
            "beginTime",
            0.0,
        );
        commit_at(Some(layer), layers::global_time(layer, asked + 0.15).unwrap());
        let list = programs(layer);
        let refresh = 1.0 / 120.0;
        let sample_time = asked + 0.15 + 0.37 * refresh;
        let model = Shown::new(0.6, Point { x: 7.0, y: 0.0 }, IDENTITY_3D, None);
        let shown = present(&list, model, sample_time, true);
        assert!(
            close(shown.position.x, 100.0 * 0.37 * refresh / 0.25),
            "from the commit: {}",
            shown.position.x
        );
        assert!(
            close(shown.opacity, 0.6 * 0.37 * refresh / 0.25),
            "to the model's opacity: {}",
            shown.opacity
        );
        let end = present(&list, model, asked + 0.15 + 0.25 + 0.37 * refresh, true);
        assert_eq!((end.position.x, end.opacity), (7.0, 0.6), "past the end: the model");
        layer_remove_all_animations(layer, 0);
    });
}

/// Screen presentation drops `removedOnCompletion` programs immediately at their end.
///
/// The app copy keeps a forwards fill until ticked; non-removed programs hold only when filled
/// forwards; backwards fill holds during a delay; autoreversing repeats return smoothly.
#[own_test]
fn programs_end_as_the_render_server_ends_them() {
    let refresh = 1.0 / 120.0;
    let fade = |removed: bool, forwards: bool, backwards: bool| {
        let timing = Timing {
            begin: 10.0,
            duration: 0.25,
            forwards,
            backwards,
            ..Default::default()
        };
        let property = Property {
            key: "opacity".into(),
            from: Some(Value::Number(0.0)),
            to: Some(Value::Number(1.0)),
            ..Default::default()
        };
        Arc::new(Program {
            timing,
            removed,
            curve: None,
            kind: ProgramKind::Property(property),
            committed: None,
        })
    };
    let model = Shown::new(0.2, Point::default(), IDENTITY_3D, None);
    let at = |program: Arc<Program>, time: f64, screen: bool| present(&[program], model, time, screen).opacity;
    let after = 10.25 + 0.37 * refresh;
    assert_eq!(
        at(fade(true, true, false), after, true),
        0.2,
        "removed at its end on the screen"
    );
    assert_eq!(at(fade(true, true, false), 10.25, true), 0.2, "from its very end");
    assert_eq!(
        at(fade(true, true, false), after, false),
        1.0,
        "the app's copy until its tick"
    );
    assert_eq!(
        at(fade(false, true, false), after, true),
        1.0,
        "kept and filled: its end"
    );
    assert_eq!(
        at(fade(false, false, false), after, true),
        0.2,
        "kept, not filled: the model"
    );
    assert_eq!(
        at(fade(true, false, true), 10.0 - 0.37 * refresh, true),
        0.0,
        "filled backwards before it begins"
    );
    assert_eq!(
        at(fade(true, false, false), 10.0 - 0.37 * refresh, true),
        0.2,
        "not begun: the model"
    );
    assert!(
        close(
            at(fade(true, false, false), 10.0 + 0.37 * refresh, true),
            0.37 * refresh / 0.25
        ),
        "just begun"
    );
    let mut back = fade(true, false, false);
    Arc::make_mut(&mut back).timing = Timing {
        autoreverses: true,
        repeat_count: 1.0,
        ..back.timing
    };
    assert!(
        close(
            at(back.clone(), 10.25 + 0.37 * refresh, true),
            1.0 - 0.37 * refresh / 0.25
        ),
        "on its way back"
    );
    assert_eq!(at(back, 10.5, true), 0.2, "back and done");
}

/// Child animations inside a `CAAnimationGroup` end on the group's clock and follow fill modes.
///
/// A 1 s linear group holds a 0.5 s slide (`x: 0 -> 100`, no fill) and a 0.25 s fade (`0 -> 1`,
/// forwards fill, removed on completion): the fade holds until the group ends, when the screen drops
/// the entire group.
#[own_test]
fn group_animations_end_inside_their_group_as_apple_shows_them() {
    setup();
    run_loop::as_main(|| {
        let layer = runtime::send(
            runtime::send(runtime::class_named("CALayer"), "alloc", &[]),
            "init",
            &[],
        );
        let linear = function_with_name(runtime::class_named("CAMediaTimingFunction"), 0, string::make("linear"));
        let slide = basic(
            "position.x",
            collections::number_float(0.0),
            collections::number_float(100.0),
        );
        anim_set_duration(slide, 0, 0.5);
        anim_set_timing(slide, 0, linear);
        let fade = basic(
            "opacity",
            collections::number_float(0.0),
            collections::number_float(1.0),
        );
        anim_set_duration(fade, 0, 0.25);
        anim_set_timing(fade, 0, linear);
        anim_set_fill_mode(fade, 0, string::make("forwards"));
        let group = runtime::send(runtime::class_named("CAAnimationGroup"), "animation", &[]);
        runtime::send(group, "setAnimations:", &[collections::array_from(&[slide, fade])]);
        anim_set_duration(group, 0, 1.0);
        anim_set_timing(group, 0, linear);
        let begin = layers::local_time(layer, run_loop::media_time()) + 10.0;
        anim_set_begin(group, 0, begin);
        add(layer, group, string::make("group"));
        let model = Shown::new(0.6, Point { x: 7.0, y: 0.0 }, IDENTITY_3D, None);
        let refresh = 1.0 / 120.0;
        let both = |local: f64| {
            let now = layers::global_time(layer, local).unwrap();
            let (app, screen) = (
                presented_at(layer, model, now),
                present(&programs(layer), model, local, true),
            );
            assert_eq!(
                (app.position.x, app.opacity),
                (screen.position.x, screen.opacity),
                "app and screen agree at {}",
                local - begin
            );
            (app.position.x, app.opacity)
        };
        let (x, opacity) = both(begin + 0.2 + 0.37 * refresh);
        assert!(
            close(x, 40.0 + 100.0 * 0.37 * refresh / 0.5) && close(opacity, 0.8 + 0.37 * refresh / 0.25),
            "running: {x} {opacity}"
        );
        for offset in [0.6, 0.999] {
            let (x, opacity) = both(begin + offset);
            assert!(
                x == 7.0 && close(opacity, 1.0),
                "at {offset}: the slide is over (no fill), the fade holds its end to the group's end: {x} {opacity}"
            );
        }
        assert_eq!(
            present(&programs(layer), model, begin + 1.0, true).opacity,
            0.6,
            "the group goes at its end on the screen"
        );
        layer_remove_all_animations(layer, 0);
    });
}
