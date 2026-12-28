//! Unit tests for frame scheduling, tick guards, GL commit synchronization, and encoding.
//!
//! Run under `cargo test` for `crate::apple::graphics::pictures`. Uses `super::{cache, encode,
//! schedule, snapshot, test_support, tick, types, verify}`, `crate::apple::core_data::{collections,
//! run_loop, string}`, `crate::apple::graphics::geometry`, `crate::apple_objects::runtime`, and
//! `crate::loader::report`.
//!
//! Main parts, in order: card-box and sampling-plan tests, tick-guard and pacing tests, GL commit
//! and presentation-ack tests, draw-settled/PC-dump/float-encoding tests, and skip/verify tests.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::cache::Classes;
use super::encode::{card_lines, encode_lines, save_list_in};
use super::schedule::{
    announce_drawn, gap_for, gl_layers, list_until, on_next_draw, put_up_in, sampling_plan, send_list, GlCommit,
    LiveUp, Sent, FIRST_AHEAD, MAX_AHEAD_FRAMES,
};
use super::snapshot::snapshot;
use super::test_support::{commit_build, new_layer, new_view, rect, send_struct, setup, view};
use super::tick::{animating_on_screen, coming_frames, tick_may_skip, TickGuard};
use super::types::{phone_anim_setting, with_sampling, Node, Picture, Sampling};
use super::verify::shows_differently;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::geometry::Transform;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::report::LineWatch;

/// The seam gauge's card box goes with the frame it belongs to: the
/// first frame's after the list's first line, each later one's after its `@`.
#[own_test]
fn each_frames_card_box_follows_its_own_frame_line() {
    let text = "960\t540\t100\n!\tgl\t1\nA\n@\t200\nB\n@\t300\nC\n";
    let boxes = [Some(rect(1.0, 2.0, 3.0, 4.0)), None, Some(rect(5.0, 6.0, 7.0, 8.0))];
    let lines: Vec<String> = card_lines(text, &boxes).lines().map(str::to_string).collect();
    let after = |line: &str| lines[lines.iter().position(|entry| entry == line).expect(line) + 1].clone();
    assert_eq!(after("960\t540\t100"), "!\tcard\t1.000\t4.000\t2.000\t6.000");
    assert_eq!(after("@\t200"), "!\tcard\tnone");
    assert_eq!(after("@\t300"), "!\tcard\t5.000\t12.000\t6.000\t14.000");
    assert_eq!(lines.iter().filter(|entry| entry.starts_with("!\tcard")).count(), 3);
}

/// Animations beginning this tick go out in a short list first: a chained
/// animation (a card turned edge-on, then to its face in the first one's
/// completion) shows its first frames as soon as a short list can be made
/// and read; the full one follows a tick later.
#[own_test]
fn animations_beginning_now_go_out_in_short_list_first() {
    let refresh = 1.0 / 120.0;
    let (step, count) = sampling_plan(0.0, 0.25, refresh, None, true);
    let reach = (count - 1) as f64 * step;
    assert!(
        reach >= FIRST_AHEAD - 1e-9 && reach < FIRST_AHEAD + refresh,
        "covers FIRST_AHEAD only: {reach}"
    );
    let (step, count) = sampling_plan(0.0, 0.25, refresh, None, false);
    assert!(
        (count - 1) as f64 * step >= 0.25 - 1e-9,
        "the next tick's list reaches the end"
    );
    let short = Sent {
        frames: (0..count.min(13)).map(|i| (i as f64 * step, String::new())).collect(),
    };
    let until = list_until(
        Sampling {
            start: 0.0,
            step,
            count,
        },
        None,
    );
    assert!(
        !short.holds(0.0, "", until),
        "the short list isn't kept as the full one"
    );
    let (_, sleeping) = sampling_plan(0.0, 3.0, refresh, Some(1.5), true);
    assert!(sleeping as f64 * refresh >= 1.5, "a sleep is still covered");
}

/// The phone's coming frames reach through a sleep on the main thread
/// (Apple's render server keeps animating while the app's thread sleeps),
/// at most `MAX_AHEAD_FRAMES` of them.
#[own_test]
fn coming_frames_reach_through_sleep_on_main_thread() {
    let refresh = 1.0 / 120.0;
    let plain = sampling_plan(0.0, 3.0, refresh, None, false);
    assert!(
        plain.1 as f64 * plain.0 >= 0.29 && plain.1 as f64 * plain.0 < 0.4,
        "a busy thread is covered for AHEAD: {plain:?}"
    );
    let sleeping = sampling_plan(0.0, 3.0, refresh, Some(1.5), false);
    assert!(
        sleeping.1 as f64 * sleeping.0 >= 1.5,
        "a sleeping main thread is covered through its sleep: {sleeping:?}"
    );
    let long = sampling_plan(0.0, 30.0, refresh, Some(10.0), false);
    assert!(
        long.1 <= MAX_AHEAD_FRAMES,
        "a long sleep keeps the lists bounded: {long:?}"
    );
    assert!(long.1 as f64 * long.0 >= 9.9, "still through the sleep: {long:?}");
}

/// A list already sent is reused only if it reaches the next tick; for a
/// sleep it must reach through the whole sleep, not the 0.15 s a normal
/// tick needs.
#[own_test]
fn sent_list_stopping_short_of_sleep_is_made_again() {
    // A sleep to 20 s makes sampling_now plan frames out to 20 s.
    let sampling = Sampling {
        start: 10.0,
        step: 0.1,
        count: 101,
    };
    let short = Sent {
        frames: vec![(10.0, "same".to_string()), (10.30, "same".to_string())],
    };
    assert!(
        short.holds(sampling.start, "same", list_until(sampling, None)),
        "covers the next 0.15 s"
    );
    assert!(
        !short.holds(sampling.start, "same", list_until(sampling, Some(20.0))),
        "a list to 10.30 s doesn't cover a sleep to 20 s"
    );
    let long = Sent {
        frames: vec![(10.0, "same".to_string()), (20.01, "same".to_string())],
    };
    assert!(
        long.holds(sampling.start, "same", list_until(sampling, Some(20.0))),
        "one that reaches it is reused"
    );
}

/// A tick that starts while one runs on the same thread (a `-drawRect:`
/// that sleeps calls the sleep hook, which ticks) runs nothing: the outer
/// tick holds the picture locks.
#[own_test]
fn tick_inside_tick_runs_nothing() {
    let first = TickGuard::enter().expect("a first tick runs");
    assert!(TickGuard::enter().is_none(), "a nested tick is refused");
    drop(first);
    assert!(TickGuard::enter().is_some(), "the next tick runs again");
}

/// A GL layer added to the window is in the list that puts it on the
/// screen: its frames may show from when that list goes (an iPhone shows
/// a `CAEAGLLayer`'s frames from the commit that adds it, `eagl::present`).
#[own_test]
fn list_tells_which_gl_layers_it_puts_on_screen() {
    setup();
    let window = new_view("UIWindow", rect(0.0, 0.0, 320.0, 480.0));
    let gl = runtime::send(runtime::class_named("CAEAGLLayer"), "layer", &[]);
    send_struct(gl, "setFrame:", rect(0.0, 0.0, 320.0, 480.0));
    runtime::send(runtime::send(window, "layer", &[]), "addSublayer:", &[gl]);
    let nodes = vec![commit_build(window, None)];
    assert_eq!(gl_layers(&nodes), vec![gl], "the GL layer is in the list");
    let empty = new_view("UIWindow", rect(0.0, 0.0, 320.0, 480.0));
    assert!(
        gl_layers(&[commit_build(empty, None)]).is_empty(),
        "no GL layer, none listed"
    );
}

/// The next tick comes a refresh after a change not yet committed (or while
/// things move), every 50 ms while something on the screen changes by itself
/// or animates, and else only every quarter second.
#[own_test]
fn next_tick_comes_with_change_not_clock() {
    let refresh = 1.0 / 120.0;
    assert_eq!(
        gap_for(true, false, false, refresh),
        refresh,
        "a change waits at most a refresh"
    );
    assert_eq!(
        gap_for(false, true, false, refresh),
        refresh,
        "moving keeps the screen's pace"
    );
    assert_eq!(gap_for(true, false, true, refresh), refresh);
    assert_eq!(
        gap_for(false, false, true, refresh),
        0.05,
        "a caret or a picker keeps its 50 ms"
    );
    assert_eq!(
        gap_for(false, false, false, refresh),
        0.25,
        "a still screen waits a quarter second"
    );
}

/// On the phone a list is up only once its new pictures are decoded:
/// its GL layers count from the phone's word that it put the list up
/// (or a newer one), else from a quarter second after it went.
#[own_test]
fn gl_layers_count_from_when_phone_puts_their_list_up() {
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let mut gl = GlCommit::default();
    let (hall, garden) = (vec![0x10], vec![0x20]);
    assert!(
        gl.list(hall.clone(), Some(1), false, at(0)),
        "without the phone's word, at once"
    );
    assert_eq!(gl.on, Some(hall.clone()));
    assert!(
        !gl.list(garden.clone(), Some(2), true, at(10)),
        "the garden waits for its list to be up"
    );
    assert!(
        !gl.list(garden.clone(), None, true, at(20)),
        "a tick with nothing new still waits"
    );
    assert_eq!(gl.on, Some(hall.clone()), "the hall's frames show meanwhile");
    assert!(gl.shown(2, at(25)), "the phone put the garden's list up");
    assert_eq!(gl.on, Some(garden.clone()));
    gl.list(hall.clone(), Some(3), true, at(30));
    gl.list(garden.clone(), Some(4), true, at(40));
    assert!(
        !gl.shown(1, at(45)) && gl.on == Some(garden.clone()),
        "an older list's word changes nothing"
    );
    gl.shown(4, at(46));
    assert!(
        gl.on == Some(garden.clone()) && gl.waiting.is_empty(),
        "a newer list up puts the older ones by (the hall of list 3 never shows)"
    );
    gl.list(hall.clone(), Some(5), true, at(50));
    assert!(!gl.list(hall.clone(), None, true, at(290)) && gl.on == Some(garden.clone()));
    assert!(
        gl.list(hall.clone(), None, true, at(310)),
        "no word after a quarter second: it counts as up"
    );
    assert_eq!(gl.on, Some(hall));
}

/// A newly added GL layer waits for its list to settle on screen before presenting.
///
/// The phone's word arrives when it hands a list to the screen, which may present a refresh or
/// two later; holding the previous layers briefly prevents the new layer from flashing under old
/// UI pictures.
#[own_test]
fn new_gl_layer_waits_for_its_list_to_reach_screen() {
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let mut gl = GlCommit::default();
    gl.list(vec![0x10], Some(1), true, at(0));
    gl.shown(1, at(5));
    assert_eq!(gl.holds(0x10, at(5)), Some(true), "the first list shows at once");
    gl.list(vec![0x20], Some(2), true, at(200));
    gl.shown(2, at(210));
    assert_eq!(
        gl.holds(0x20, at(211)),
        Some(false),
        "the garden waits for its list to reach the screen"
    );
    assert_eq!(gl.holds(0x10, at(211)), Some(true), "the hall's frames show meanwhile");
    assert_eq!(gl.holds(0x20, at(300)), Some(true));
    assert_eq!(gl.holds(0x10, at(300)), Some(false));
}

/// The phone's word that a list is up may come back before sending it
/// returns (another thread): the list is waiting by then, so the word
/// finds it, its GL layers show and a live scene counts as up.
#[own_test]
fn list_waits_for_its_word_before_it_goes() {
    let (gl, up) = (Mutex::new(GlCommit::default()), Mutex::new(LiveUp::default()));
    let now = Instant::now();
    gl.lock().unwrap().list(vec![0x10], Some(1), true, now);
    assert!(put_up_in(&gl, &up, 1, now), "the hall");
    send_list(&gl, &up, vec![0x20], 2, true, true, now, || {
        put_up_in(&gl, &up, 2, now);
    });
    let gl = gl.lock().unwrap();
    assert!(
        gl.waiting.is_empty() && gl.on == Some(vec![0x20]),
        "the garden's word found it: {:?} {:?}",
        gl.waiting.len(),
        gl.on
    );
    assert!(up.lock().unwrap().up(), "the live list counts as up");
}

/// Queued `on_next_draw` lines log once the screen has changed and then settled.
#[own_test]
fn line_waiting_for_next_draw_comes_once_screen_has_changed_and_settled() {
    let mut watch = LineWatch::now();
    let seen = |watch: &mut LineWatch| watch.wait_for("draw test: the screen after a tap", Duration::ZERO);
    on_next_draw("draw test: the screen after a tap".to_string());
    announce_drawn(false);
    assert!(!seen(&mut watch), "nothing new was drawn yet");
    announce_drawn(true);
    assert!(!seen(&mut watch), "still drawing (a table's rows come one draw later)");
    announce_drawn(true);
    announce_drawn(false);
    assert!(
        seen(&mut watch),
        "logged once a check finds nothing new after the change"
    );
    announce_drawn(true);
    announce_drawn(false);
    assert!(
        !watch.wait_for("draw test: the screen after a tap", Duration::ZERO),
        "logged once"
    );
}

/// PC runs without a phone screen keep each list numbered in the frames folder.
#[own_test]
fn lists_are_kept_in_frames_folder_on_pc() {
    let folder = std::env::temp_dir().join(format!("gamebridge-pictures-{}", std::process::id()));
    let folder_text = folder.to_string_lossy().into_owned();
    save_list_in(&folder_text, "480\t320\n");
    save_list_in(&folder_text, "480\t320\nsecond\n");
    let mut names: Vec<String> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names.len(), 2);
    assert!(
        names[0].starts_with("pictures-") && names[0].ends_with(".txt"),
        "{names:?}"
    );
    assert_eq!(
        std::fs::read_to_string(folder.join(&names[1])).unwrap(),
        "480\t320\nsecond\n"
    );
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Animations run on the phone unless `IOS_PHONE_ANIM=0` turns that off
/// (as on an iPhone, where the render server plays them).
#[own_test]
fn animations_run_on_phone_unless_turned_off() {
    assert!(phone_anim_setting(None), "on without the switch");
    assert!(phone_anim_setting(Some("1")), "on with it on");
    assert!(!phone_anim_setting(Some("0")), "off with IOS_PHONE_ANIM=0");
}

/// The list's numbers: whole numbers plainly, others to six decimals
/// (a millionth of a point, far under a pixel) with trailing zeros cut,
/// so the phone reads the same places. A list goes out each refresh while
/// a finger scrolls, so writing them must be quick.
#[own_test]
fn list_numbers_are_short() {
    let picture = Picture {
        path: "/p.png".into(),
        place: Transform {
            a: 1.0,
            b: -0.0,
            c: 1.0 / 3.0,
            d: 0.5,
            tx: -12.0,
            ty: 1234567.25,
        },
        area: (100.0, 2.0 / 3.0),
        alpha: 0.1,
        mode: 2,
        size: (1e-9, -0.0000004),
        text: None,
        clip: rect(0.0, 0.0, 568.0, 320.0),
        group: None,
        corner: None,
        perspective: None,
    };
    let mut text = String::new();
    encode_lines(&mut text, &[picture]);
    assert_eq!(
        text,
        "1\t0\t0.333333\t0.5\t-12\t1234567.25\t100\t0.666667\t0.1\t2\t0\t0\t0\t0\t568\t320\t/p.png\n"
    );
}

/// While the list up is a live scene, running animations alone don't make
/// the game thread list the screen again (the phone works out the frames);
/// a change still does, and without a scene animations do, as before.
#[own_test]
fn running_animations_skip_rebuild_only_under_live_scene() {
    assert!(tick_may_skip(false, false, true, true), "animating under a scene");
    assert!(!tick_may_skip(false, false, true, false), "animating, baked list");
    assert!(!tick_may_skip(true, false, true, true), "a change");
    assert!(
        !tick_may_skip(false, true, false, true),
        "a view that changes by itself"
    );
    assert!(tick_may_skip(false, false, false, false), "nothing new");
}

/// Only an animation on a layer the screen holds (deep inside, or a
/// mask's) keeps the tick from skipping: one left running on a layer off
/// the screen (a view taken out of its window, still animating) can't
/// change what shows, and putting that layer back marks a change.
#[own_test]
fn only_animations_on_screen_keep_tick_from_skipping() {
    let layered = |layer: Id, children: Vec<Arc<Node>>| {
        Arc::new(Node {
            layer,
            ..view(rect(0.0, 0.0, 10.0, 10.0), None, children)
        })
    };
    let mask = Arc::new(Node {
        layer: 0x30,
        mask: Some(layered(0x40, Vec::new())),
        ..view(rect(0.0, 0.0, 10.0, 10.0), None, Vec::new())
    });
    let screen = [layered(0x10, vec![layered(0x20, vec![mask])])];
    assert!(!animating_on_screen(&screen, &[]), "nothing runs");
    assert!(!animating_on_screen(&screen, &[0x99]), "runs off the screen");
    assert!(animating_on_screen(&screen, &[0x99, 0x10]), "on the window's layer");
    assert!(animating_on_screen(&screen, &[0x30]), "deep inside");
    assert!(animating_on_screen(&screen, &[0x40]), "on a mask");
}

/// Coming frames are produced only while a layer inside the built tree animates.
///
/// Off-screen animations would only repeat identical frames, whereas a layer moved onto screen
/// this turn or scheduled to start later enables coming frames immediately.
#[own_test]
fn coming_frames_only_while_layer_in_tree_animates() {
    setup();
    let window = new_view("UIWindow", rect(0.0, 0.0, 200.0, 200.0));
    let loose = new_layer("CALayer", rect(0.0, 0.0, 10.0, 10.0));
    let slide = |layer: Id, begin: f64| {
        let slide = runtime::send(
            runtime::class_named("CABasicAnimation"),
            "animationWithKeyPath:",
            &[string::make("position.x")],
        );
        runtime::send(slide, "setFromValue:", &[collections::number_float(5.0)]);
        runtime::send(slide, "setToValue:", &[collections::number_float(105.0)]);
        send_struct(slide, "setDuration:", 10.0f64);
        send_struct(slide, "setBeginTime:", begin);
        runtime::send(layer, "addAnimation:forKey:", &[slide, 0]);
    };
    let now = run_loop::media_time();
    slide(loose, now);
    let sampling = Sampling {
        start: now,
        step: 1.0 / 120.0,
        count: 10,
    };
    let built = || vec![with_sampling(sampling, || snapshot(window, &Classes::find(), 0))];
    assert!(
        coming_frames(&built(), Some(sampling)).is_none(),
        "it runs off the screen"
    );
    assert!(coming_frames(&built(), None).is_none(), "none asked for");
    runtime::send(runtime::send(window, "layer", &[]), "addSublayer:", &[loose]);
    assert_eq!(
        coming_frames(&built(), Some(sampling)).map(|plan| plan.count),
        Some(10),
        "put on the screen this turn"
    );
    runtime::send(loose, "removeFromSuperlayer", &[]);
    assert!(coming_frames(&built(), Some(sampling)).is_none(), "taken off again");
    let later = new_layer("CALayer", rect(0.0, 0.0, 10.0, 10.0));
    runtime::send(runtime::send(window, "layer", &[]), "addSublayer:", &[later]);
    slide(later, now + 5.0);
    assert!(
        coming_frames(&built(), Some(sampling)).is_some(),
        "on the screen, beginning later"
    );
    for layer in [loose, later] {
        runtime::send(layer, "removeAllAnimations", &[]);
    }
}

/// `IOS_PICTURES_VERIFY=1` judges a skipped tick by what the phone would
/// show: a kept list whose coming frames start earlier (the same
/// pictures, the window only shifted) is no missed change; a frame that
/// differs at any of the new list's times is one, as is a changed mark.
#[own_test]
fn kept_list_is_judged_by_what_phone_would_show() {
    let list = |start: u64, bodies: &[&str], gl: &str| {
        let mut text = format!("557\t320\t{start}\n!\tgl\t{gl}\n{}\n", bodies[0]);
        for (frame_index, body) in bodies.iter().enumerate().skip(1) {
            text += &format!("@\t{}\n{body}\n", start + frame_index as u64 * 100);
        }
        text + "!\tclock\tpresent\n"
    };
    let old = list(1000, &["a", "a", "a", "a"], "1");
    assert!(
        !shows_differently(&old, &list(1150, &["a", "a", "a", "a"], "1")),
        "only shifted"
    );
    assert!(!shows_differently(&old, &old), "the same list");
    assert!(
        shows_differently(&old, &list(1150, &["a", "a", "b", "a"], "1")),
        "a frame differs"
    );
    assert!(
        shows_differently(&old, &list(1150, &["a", "a", "a", "a"], "off")),
        "the GL mark changed"
    );
    let moving = list(1000, &["a", "b", "c", "d"], "1");
    assert!(
        !shows_differently(&moving, &list(1100, &["b", "c", "d", "d"], "1")),
        "the same frames at the same times"
    );
    assert!(
        shows_differently(&moving, &list(1100, &["a", "b", "c", "d"], "1")),
        "the same frames at other times"
    );
}

/// Running animations skip the rebuild only once the phone says the live
/// list is up: until then the list it shows may be an older baked one,
/// whose frames run out.
#[own_test]
fn skipping_waits_for_phone_to_put_live_list_up() {
    let mut list = LiveUp::default();
    list.sent(5, true);
    assert!(!list.up(), "sent, not up yet");
    list.put_up(4);
    assert!(!list.up(), "an older list went up");
    list.put_up(5);
    assert!(list.up(), "up");
    list.sent(6, false);
    list.put_up(6);
    assert!(!list.up(), "a baked list since");
}
