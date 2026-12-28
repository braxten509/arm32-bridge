//! Unit tests for phone-evaluated live animation scenes (`pictures::live`).
//!
//! Run under `cargo test` for `crate::apple::graphics::pictures`. Uses `super::{cache, live,
//! resolve, snapshot, test_support, types, walk}`, `crate::apple::core_data::{collections,
//! run_loop, string}`, `crate::apple::graphics::{animation, drawing, geometry}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: still GL view eligibility test, file-pinning lifetime and release tests,
//! cross-thread frame serialization parity test, and still one-picture layer caching test.

use std::sync::Arc;

use super::cache::Classes;
use super::live;
use super::resolve::{compose_groups, resolve, COLOR_PREFIX};
use super::snapshot::snapshot;
use super::test_support::{at, new_layer, new_view, rect, send_struct, setup, view, FAR_AHEAD, TEXT_FILES};
use super::types::{with_phone_anim, with_sampling, LiveAnim, Node, Picture, Sampling};
use super::walk::{flatten, flatten_at};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::animation::{self, Program, ProgramKind, Property, Timing, Value};
use crate::apple::graphics::drawing::{self, pin_count};
use crate::apple::graphics::geometry::{Point, IDENTITY_3D};
use crate::apple_objects::runtime::{self, Id};

/// A still GL view under animated pictures is allowed in a live scene.
///
/// While the GL view and its ancestors stay still, the phone keeps showing its frames underneath
/// the live scene; moving or fading the GL view (or an ancestor) forces baked frames instead.
#[own_test]
fn still_gl_view_can_be_under_live_scene() {
    setup();
    let _files = TEXT_FILES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let program = |key: &str, from: f64, to: f64| {
        Arc::new(Program {
            timing: Timing {
                begin: 10.0,
                duration: 1.0,
                ..Default::default()
            },
            removed: true,
            curve: None,
            kind: ProgramKind::Property(Property {
                key: key.into(),
                from: Some(Value::Number(from)),
                to: Some(Value::Number(to)),
                ..Default::default()
            }),
            committed: None,
        })
    };
    let red = [1.0, 0.0, 0.0, 1.0];
    let live = |key: &str, from: f64, to: f64, middle: (f64, f64), size: f64| {
        Some(Arc::new(LiveAnim {
            programs: vec![program(key, from, to)],
            model: animation::Shown::new(
                1.0,
                Point {
                    x: middle.0,
                    y: middle.1,
                },
                IDENTITY_3D,
                Some(red),
            ),
            time: (1.0, 0.0),
            bounds: rect(0.0, 0.0, size, size),
            anchor: Point { x: 0.5, y: 0.5 },
        }))
    };
    let card = || {
        Arc::new(Node {
            background: Some(red),
            live: live("position.x", 100.0, 200.0, (100.0, 100.0), 100.0),
            ..view(rect(50.0, 50.0, 100.0, 100.0), None, Vec::new())
        })
    };
    let gl = |live: Option<Arc<LiveAnim>>, children: Vec<Arc<Node>>| {
        Arc::new(Node {
            gl: true,
            gl_layer: 0x51,
            live,
            ..view(rect(0.0, 0.0, 300.0, 300.0), None, children)
        })
    };
    let still = live::Scene::build(&[gl(None, vec![card()])]).expect("a still GL view under a live scene");
    let picture = still
        .pictures_at(10.5)
        .into_iter()
        .find(|picture| picture.path.starts_with(COLOR_PREFIX))
        .expect("the card");
    assert!((picture.place.tx - 100.0).abs() < 1e-9, "by hand: {}", picture.place.tx);
    assert!(
        live::Scene::build(&[gl(live("opacity", 1.0, 0.0, (150.0, 150.0), 300.0), vec![card()])]).is_err(),
        "a fading GL view"
    );
    let parent = Arc::new(Node {
        live: live("position.x", 150.0, 250.0, (150.0, 150.0), 300.0),
        ..view(rect(0.0, 0.0, 300.0, 300.0), None, vec![gl(None, Vec::new())])
    });
    assert!(
        live::Scene::build(&[parent]).is_err(),
        "a GL view inside a moving layer"
    );
}

/// A scene holds each file from when it is made (before `keep`), so a
/// still layer made later can't push an earlier file out of a cache
/// meanwhile. One let go, or one whose build fails partway, holds none.
#[own_test]
fn scene_holds_its_files_from_when_they_are_made() {
    setup();
    let _files = TEXT_FILES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (back, red, faded) = (
        [0.13, 0.27, 0.41, 1.0],
        [0.91, 0.07, 0.03, 1.0],
        [0.05, 0.61, 0.17, 1.0],
    );
    let card = Arc::new(Node {
        background: Some(red),
        live: Some(Arc::new(LiveAnim {
            programs: vec![Arc::new(Program {
                timing: Timing {
                    begin: 10.0,
                    duration: 1.0,
                    ..Default::default()
                },
                removed: true,
                curve: None,
                kind: ProgramKind::Property(Property {
                    key: "position.x".into(),
                    from: Some(Value::Number(100.0)),
                    to: Some(Value::Number(200.0)),
                    ..Default::default()
                }),
                committed: None,
            })],
            model: animation::Shown::new(1.0, Point { x: 100.0, y: 100.0 }, IDENTITY_3D, Some(red)),
            time: (1.0, 0.0),
            bounds: rect(0.0, 0.0, 100.0, 100.0),
            anchor: Point { x: 0.5, y: 0.5 },
        })),
        ..view(rect(50.0, 50.0, 100.0, 100.0), None, Vec::new())
    });
    let screen = |children: Vec<Arc<Node>>| {
        vec![Arc::new(Node {
            background: Some(back),
            ..view(rect(0.0, 0.0, 300.0, 300.0), None, children)
        })]
    };
    let scene = live::Scene::build(&screen(vec![card.clone()])).expect("a scene");
    assert!(
        !scene.files.is_empty() && scene.files.iter().all(|file| pin_count(file) == 1),
        "held before keep: {:?}",
        scene.files.iter().map(|file| pin_count(file)).collect::<Vec<_>>()
    );
    let files = scene.files.clone();
    drop(scene);
    assert!(files.iter().all(|file| pin_count(file) == 0), "let go with the scene");
    // One still layer in two places: refused after the others' files are made.
    let still = Arc::new(Node {
        rasterized: true,
        alpha: 0.5,
        background: Some(faded),
        ..view(rect(200.0, 200.0, 20.0, 20.0), None, Vec::new())
    });
    assert!(
        live::Scene::build(&screen(vec![card, still.clone(), still])).is_err(),
        "in two places"
    );
    assert!(
        files.iter().all(|file| pin_count(file) == 0),
        "a failed build holds nothing"
    );
}

/// A scene's frames and files last while the phone holds it (shown or on
/// its way), however many come after it, until it lets go; a cache letting
/// one of its files go leaves it until then. Without a screen that says
/// what it put up (a PC run), the last `MOST_SCENES` are kept.
#[own_test]
fn live_scenes_last_until_phone_lets_them_go() {
    setup();
    let _files = TEXT_FILES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    with_phone_anim(true, || {
        let window = new_view("UIWindow", rect(0.0, 0.0, 300.0, 300.0));
        let label = new_view("UILabel", rect(50.0, 50.0, 100.0, 30.0));
        runtime::send(
            label,
            "setText:",
            &[string::make(&format!("held by scenes {}", std::process::id()))],
        );
        runtime::send(window, "addSubview:", &[label]);
        let layer = runtime::send(label, "layer", &[]);
        let begin = run_loop::media_time() + FAR_AHEAD;
        let slide = runtime::send(
            runtime::class_named("CABasicAnimation"),
            "animationWithKeyPath:",
            &[string::make("position.x")],
        );
        runtime::send(slide, "setFromValue:", &[collections::number_float(100.0)]);
        runtime::send(slide, "setToValue:", &[collections::number_float(200.0)]);
        send_struct(slide, "setDuration:", 0.25f64);
        send_struct(slide, "setBeginTime:", begin);
        runtime::send(layer, "addAnimation:forKey:", &[slide, string::make("slide")]);
        let nodes = with_sampling(
            Sampling {
                start: begin,
                step: 1.0 / 120.0,
                count: 1,
            },
            || vec![snapshot(window, &Classes::find(), 0)],
        );
        let scene = || live::Scene::build(&nodes).expect("a scene");
        let file = scene().files.first().cloned().expect("the label's file");
        let held: Vec<u64> = (0..live::MOST_SCENES + 2)
            .map(|i| {
                let number = live::keep(scene(), false);
                live::sent(number, Some(1000 + i as u64));
                number
            })
            .collect();
        let mut out = Vec::new();
        assert!(
            held.iter()
                .all(|&scene_id| live::frame(scene_id, begin + 0.1, &mut out)),
            "all held"
        );
        drawing::remove_picture_file(&file);
        for &scene_id in &held[..held.len() - 1] {
            live::release(scene_id);
        }
        assert!(
            !live::frame(held[0], begin + 0.1, &mut out) && live::frame(held[held.len() - 1], begin + 0.1, &mut out),
            "only the one still held"
        );
        assert!(std::path::Path::new(&file).exists(), "its file stays while held");
        live::release(held[held.len() - 1]);
        assert!(!std::path::Path::new(&file).exists(), "and goes once let go");
        let unsent = live::keep(scene(), false);
        live::sent(unsent, None);
        assert!(!live::frame(unsent, begin + 0.1, &mut out), "not sent: gone");
        let capped: Vec<u64> = (0..live::MOST_SCENES + 2).map(|_| live::keep(scene(), true)).collect();
        let kept: Vec<bool> = capped
            .iter()
            .map(|&scene_id| live::frame(scene_id, begin + 0.1, &mut out))
            .collect();
        assert_eq!(
            kept.iter().filter(|&&is_kept| is_kept).count(),
            live::MOST_SCENES,
            "a PC run keeps the last few: {kept:?}"
        );
        assert!(!kept[0] && !kept[1] && kept[2]);
        capped.iter().for_each(|&scene_id| live::release(scene_id));
        runtime::send(layer, "removeAllAnimations", &[]);
    });
}

/// `IOS_PHONE_ANIM=1`: a scene shows a sliding, fading card at any moment
/// where the game thread's own list puts it then: at the list's frame
/// times and 0.37 of a refresh past one; and it does so on another
/// thread while this one holds the runtime (it asks no object).
#[own_test]
fn live_scenes_show_any_moment_where_list_would() {
    setup();
    let _files = TEXT_FILES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    with_phone_anim(true, || {
        let window = new_view("UIWindow", rect(0.0, 0.0, 300.0, 300.0));
        let card = new_view("UIView", rect(50.0, 50.0, 100.0, 100.0));
        runtime::send(
            card,
            "setBackgroundColor:",
            &[runtime::send(runtime::class_named("UIColor"), "redColor", &[])],
        );
        runtime::send(window, "addSubview:", &[card]);
        let layer = runtime::send(card, "layer", &[]);
        let begin = run_loop::media_time() + FAR_AHEAD;
        let linear = runtime::send(
            runtime::class_named("CAMediaTimingFunction"),
            "functionWithName:",
            &[string::make("linear")],
        );
        for (key, from, to) in [("position.x", 100.0, 200.0), ("opacity", 1.0, 0.2)] {
            let animation = runtime::send(
                runtime::class_named("CABasicAnimation"),
                "animationWithKeyPath:",
                &[string::make(key)],
            );
            runtime::send(animation, "setFromValue:", &[collections::number_float(from)]);
            runtime::send(animation, "setToValue:", &[collections::number_float(to)]);
            runtime::send(animation, "setTimingFunction:", &[linear]);
            send_struct(animation, "setDuration:", 0.25f64);
            send_struct(animation, "setBeginTime:", begin);
            runtime::send(layer, "addAnimation:forKey:", &[animation, string::make(key)]);
        }
        let refresh = 1.0 / 120.0;
        let listed = |start: f64, count: usize| {
            with_sampling(
                Sampling {
                    start,
                    step: refresh,
                    count,
                },
                || vec![snapshot(window, &Classes::find(), 0)],
            )
        };
        let nodes = listed(begin + 0.05, 4);
        let scene = live::Scene::build(&nodes).expect("a scene");
        let look = |pictures: &[Picture]| {
            pictures
                .iter()
                .map(|picture| {
                    (
                        picture.path.clone(),
                        at(picture, 0.0, 0.0),
                        (picture.alpha * 1000.0).round(),
                    )
                })
                .collect::<Vec<_>>()
        };
        for frame_index in 0..4 {
            assert_eq!(
                look(&scene.pictures_at(begin + 0.05 + frame_index as f64 * refresh)),
                look(&flatten_at(&nodes[0], frame_index)),
                "frame {frame_index}"
            );
        }
        let between = begin + 0.05 + 0.37 * refresh;
        let there = look(&flatten(&listed(between, 1)[0]));
        assert_eq!(look(&scene.pictures_at(between)), there, "between frames");
        assert!(
            there[0].1 .0 > 50.0 && there[0].2 < 1000.0,
            "it has moved and faded: {there:?}"
        );
        // Worked out by hand, not by the evaluator: fraction of the way through,
        // the left edge is at 50 + 100 * fraction and the alpha 1 - 0.8 * fraction.
        let fraction = (0.05 + 0.37 * refresh) / 0.25;
        let picture = scene.pictures_at(between).remove(0);
        assert!(
            (picture.place.tx - (50.0 + 100.0 * fraction)).abs() < 1e-6
                && (picture.alpha - (1.0 - 0.8 * fraction)).abs() < 1e-6,
            "by hand: {} {}",
            picture.place.tx,
            picture.alpha
        );
        let ended = scene.pictures_at(begin + 0.25).remove(0);
        assert_eq!(
            (ended.place.tx, ended.alpha),
            (50.0, 1.0),
            "from its very end, removed: the model"
        );
        // From another thread, while this one holds the runtime.
        let scene = Arc::new(scene);
        let (tell, told) = std::sync::mpsc::channel();
        let held = runtime::lock();
        let other = scene.clone();
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let _ = tell.send(other.frame_bytes(between, &mut out).map(|_| out));
        });
        let bytes = told
            .recv_timeout(crate::apple::shared::test_gate::HANG_LIMIT)
            .expect("drawn without the runtime")
            .expect("a frame");
        drop(held);
        let number = |at: usize| i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!(
            (number(0), number(4), number(8)),
            (1, 1, 1),
            "one picture, still moving"
        );
        let x = f32::from_le_bytes(bytes[28 + 6 + 16..28 + 6 + 20].try_into().unwrap());
        assert_eq!(x.round() as f64, there[0].1 .0, "its place");
        assert!(!scene.files[number(29) as usize].is_empty(), "its file");
        assert!(!scene.moving(begin + 0.3), "done after its end");
        runtime::send(layer, "removeAllAnimations", &[]);
    });
}

/// A still one-picture layer can stay inside a live scene while nothing inside it moves.
///
/// Here a rasterized, faded layer is rendered once during `Scene::build` and reused at `(200, 200)`
/// with opacity `0.5`. Animating either the layer itself or a child inside it rejects the live
/// scene with a descriptive reason naming the layer class.
#[own_test]
fn still_one_picture_layer_can_be_in_live_scene() {
    setup();
    let _files = TEXT_FILES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    with_phone_anim(true, || {
        let rgba = drawing::make_color;
        let window = new_view("UIWindow", rect(0.0, 0.0, 300.0, 300.0));
        let group = new_layer("CALayer", rect(200.0, 200.0, 60.0, 60.0));
        runtime::send(group, "setShouldRasterize:", &[1]);
        send_struct(group, "setOpacity:", 0.5f32);
        let mut parts = Vec::new();
        for (color, frame) in [
            ([0.0, 1.0, 0.0, 1.0], rect(0.0, 0.0, 40.0, 40.0)),
            ([0.0, 0.0, 1.0, 1.0], rect(20.0, 20.0, 40.0, 40.0)),
        ] {
            let part = new_layer("CALayer", frame);
            runtime::send(part, "setBackgroundColor:", &[rgba(color)]);
            runtime::send(group, "addSublayer:", &[part]);
            parts.push(part);
        }
        runtime::send(runtime::send(window, "layer", &[]), "addSublayer:", &[group]);
        let card = new_view("UIView", rect(50.0, 50.0, 40.0, 40.0));
        runtime::send(
            card,
            "setBackgroundColor:",
            &[runtime::send(runtime::class_named("UIColor"), "redColor", &[])],
        );
        runtime::send(window, "addSubview:", &[card]);
        let begin = run_loop::media_time() + FAR_AHEAD;
        let linear = runtime::send(
            runtime::class_named("CAMediaTimingFunction"),
            "functionWithName:",
            &[string::make("linear")],
        );
        let slide = |layer: Id, key: &str, from: f64, to: f64| {
            let animation = runtime::send(
                runtime::class_named("CABasicAnimation"),
                "animationWithKeyPath:",
                &[string::make(key)],
            );
            runtime::send(animation, "setFromValue:", &[collections::number_float(from)]);
            runtime::send(animation, "setToValue:", &[collections::number_float(to)]);
            runtime::send(animation, "setTimingFunction:", &[linear]);
            send_struct(animation, "setDuration:", 0.25f64);
            send_struct(animation, "setBeginTime:", begin);
            runtime::send(layer, "addAnimation:forKey:", &[animation, string::make(key)]);
        };
        slide(runtime::send(card, "layer", &[]), "position.x", 70.0, 170.0);
        let refresh = 1.0 / 120.0;
        let listed = || {
            with_sampling(
                Sampling {
                    start: begin + 0.05,
                    step: refresh,
                    count: 4,
                },
                || vec![snapshot(window, &Classes::find(), 0)],
            )
        };
        let nodes = listed();
        let scene = live::Scene::build(&nodes).expect("a still rasterized layer in a live scene");
        let faded = |pictures: Vec<Picture>| {
            pictures
                .into_iter()
                .filter(|picture| picture.alpha < 1.0)
                .collect::<Vec<_>>()
        };
        let own = faded(compose_groups(resolve(flatten_at(&nodes[0], 0))));
        assert_eq!(own.len(), 1, "the list draws it as one: {own:?}");
        for time in [begin + 0.05, begin + 0.2] {
            let shown = faded(scene.pictures_at(time));
            assert_eq!(shown.len(), 1, "one picture at {time}: {shown:?}");
            assert!(
                (shown[0].alpha - 0.5).abs() < 1e-9 && (shown[0].place.tx, shown[0].place.ty) == (200.0, 200.0),
                "by hand: {:?}",
                shown[0]
            );
            assert_eq!(shown[0].path, own[0].path, "the list's own picture");
        }
        let card_x = |time: f64| {
            scene
                .pictures_at(time)
                .into_iter()
                .find(|picture| picture.alpha >= 1.0)
                .expect("the card")
                .place
                .tx
        };
        assert!(
            (card_x(begin + 0.05) - 70.0).abs() < 1e-6 && (card_x(begin + 0.2) - 130.0).abs() < 1e-6,
            "by hand: 50 + 100 * fraction"
        );
        let mut bytes = Vec::new();
        scene.frame_bytes(begin + 0.1, &mut bytes).expect("a frame");
        assert_eq!(
            i32::from_le_bytes(bytes[4..8].try_into().unwrap()),
            2,
            "the card and the one picture"
        );
        // Baked, and named: one that moves, and one holding an animation.
        let why = || {
            live::Scene::build(&listed())
                .err()
                .map(|why| why.to_string())
                .unwrap_or_default()
        };
        slide(group, "position.x", 230.0, 260.0);
        let moving = why();
        runtime::send(group, "removeAllAnimations", &[]);
        slide(parts[0], "opacity", 1.0, 0.5);
        let holding = why();
        runtime::send(parts[0], "removeAllAnimations", &[]);
        runtime::send(runtime::send(card, "layer", &[]), "removeAllAnimations", &[]);
        assert_eq!(moving, "a layer drawn as one picture that moves: CALayer (rasterized)");
        assert_eq!(
            holding,
            "a layer drawn as one picture with an animation inside: CALayer (rasterized)"
        );
    });
}
