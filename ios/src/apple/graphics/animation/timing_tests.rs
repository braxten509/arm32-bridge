//! Unit tests for `CAMediaTimingFunction` curves, `Timing` evaluation, animation clock lead, and commit clamping.
//!
//! Runs under `#[cfg(test)]` via `super`. Exercises `super::{curves, layer_bridge, objects, program,
//! running, timing, values}`, `super::super::geometry`, `crate::apple::core_data::{collections,
//! run_loop, string}`, `crate::apple_objects::runtime`, and `crate::loader::run::setup`.
//!
//! Main parts, in order: test helpers (`setup`, `close`, `basic`), curve and `Timing` unit tests,
//! animation clock lead and wake-rearming tests, and render-server commit-time clamping tests.

use std::cell::RefCell;
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use super::super::geometry::{Point, IDENTITY_3D};
use super::layer_bridge::{layer_animation_for_key, layer_remove_all_animations};
use super::objects::{anim_set_duration, anim_set_from, anim_set_to, anim_with_key_path, number};
use super::program::{present, Program, ProgramKind, Property};
use super::running::{add, arm, commit, rearm, tick_at};
use super::timing::{State, Timing};
use super::values::{Shown, Value};
use super::Curve;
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

/// Apple's named curves: ease-in-ease-out is symmetric and halfway at
/// half time; ease-in lags, ease-out leads; linear is a straight line.
#[test]
fn timing_curves_bend_like_apples() {
    let both = Curve::named("easeInEaseOut").unwrap();
    assert!(close(both.at(0.5), 0.5) && close(both.at(0.0), 0.0) && close(both.at(1.0), 1.0));
    assert!(close(both.at(0.25) + both.at(0.75), 1.0));
    assert!(Curve::named("easeIn").unwrap().at(0.5) < 0.4);
    assert!(Curve::named("easeOut").unwrap().at(0.5) > 0.6);
    assert!(close(Curve::LINEAR.at(0.3), 0.3));
}

/// `CAMediaTiming`: begin, speed, repeats, autoreverse, and fill modes
/// decide what shows when, matching Core Animation.
#[test]
fn timing_follows_begin_speed_repeats_and_fill() {
    let plain = Timing {
        begin: 10.0,
        duration: 2.0,
        ..Default::default()
    };
    assert_eq!(
        plain.state(9.0),
        State {
            started: false,
            ended: false,
            progress: None,
        }
    );
    assert_eq!(
        plain.state(11.0),
        State {
            started: true,
            ended: false,
            progress: Some(0.5),
        }
    );
    assert_eq!(
        plain.state(12.0),
        State {
            started: true,
            ended: true,
            progress: None,
        },
        "removed fill shows nothing after"
    );
    assert_eq!(plain.end(), 12.0);
    let held = Timing {
        forwards: true,
        backwards: true,
        ..plain
    };
    assert_eq!(held.state(13.0).progress, Some(1.0));
    assert_eq!(held.state(9.0).progress, Some(0.0));
    let fast = Timing { speed: 2.0, ..plain };
    assert_eq!((fast.state(10.5).progress, fast.end()), (Some(0.5), 11.0));
    let back = Timing {
        autoreverses: true,
        repeat_count: 2.0,
        forwards: true,
        ..plain
    };
    assert_eq!(back.end(), 18.0);
    assert_eq!(back.state(13.0).progress, Some(0.5), "on the way back");
    assert_eq!(back.state(14.5).progress, Some(0.25), "second lap");
    assert_eq!(back.state(20.0).progress, Some(0.0), "ends where it began");
    let forever = Timing {
        repeat_count: f32::INFINITY as f64,
        ..plain
    };
    assert!(forever.end().is_infinite() && !forever.state(1e6).ended);
    let half = Timing {
        repeat_count: 2.5,
        forwards: true,
        ..plain
    };
    assert_eq!(half.state(100.0).progress, Some(0.5));
}

/// `timeOffset` shifts where an animation starts, not when it ends
/// (Apple's `end = begin + active / speed`; the phase wraps).
#[test]
fn time_offset_shifts_the_phase_only() {
    let shifted = Timing {
        begin: 10.0,
        duration: 2.0,
        offset: 1.0,
        ..Default::default()
    };
    assert_eq!(shifted.end(), 12.0);
    assert_eq!(
        shifted.state(11.5),
        State {
            started: true,
            ended: false,
            progress: Some(0.25),
        }
    );
}

/// `IOS_ANIM_LEAD=1`: Core Animation's clock leads media time by the phone's present lead.
///
/// An animation added now begins at `media_time + lead`, shifts to `commit_time + lead` on commit,
/// and finishes `lead` seconds sooner in real time; with zero lead it matches media time.
#[test]
fn the_animation_clock_leads_by_the_phones_present_lead() {
    setup();
    // IOS_ANIM_LEAD_EXTRA_MS: a margin on the measured lead (0-20 ms), clamped to 100 ms total.
    assert!(
        close(run_loop::lead_with_extra(0.026, 0.0), 0.026) && close(run_loop::lead_with_extra(0.026, 8.0), 0.034),
        "the margin adds"
    );
    assert!(
        close(run_loop::lead_with_extra(0.026, 50.0), 0.046) && close(run_loop::lead_with_extra(0.095, 20.0), 0.1),
        "clamped: {}",
        run_loop::lead_with_extra(0.026, 50.0)
    );
    for lead in [0.0, 0.026] {
        // One main turn throughout: another test's run loop would tick this animation too, and
        // could remove it between a clock reading here and the look at it.
        run_loop::as_main(|| run_loop::with_animation_lead(lead, || check_animation_under_lead(lead)));
    }
}

fn check_animation_under_lead(lead: f64) {
    let layer = runtime::send(
        runtime::send(runtime::class_named("CALayer"), "alloc", &[]),
        "init",
        &[],
    );
    let fade = basic(
        "opacity",
        collections::number_float(0.0),
        collections::number_float(1.0),
    );
    anim_set_duration(fade, 0, 0.1);
    let before = run_loop::media_time();
    add(layer, fade, string::make("fade"));
    let added = run_loop::media_time();
    let copy = layer_animation_for_key(layer, 0, string::make("fade"));
    let begin = number(copy, "beginTime", 0.0);
    assert!(
        begin >= before + lead - 1e-9 && begin <= added + lead + 1e-9,
        "lead {lead}: added, begins {:.4} s after now",
        begin - before
    );
    // Busy for 20 ms more in the same turn: the animation begins at commit.
    std::thread::sleep(Duration::from_millis(20));
    let (before, _) = (run_loop::media_time(), commit());
    let after = run_loop::media_time();
    let begin = number(copy, "beginTime", 0.0);
    assert!(
        begin >= before + lead - 1e-9 && begin <= after + lead + 1e-9,
        "lead {lead}: committed, begins {:.4} s after now",
        begin - before
    );
    // Tick on the animation clock until removed: it must end `lead` sooner in real time.
    // Each tick's clock reading is fenced by media time read just before and after, so
    // the check holds however late the ticks run on a busy machine.
    let (expected_end, give_up) = (begin + 0.1 - lead, before + 0.4);
    let (mut last_kept, mut removed) = (f64::NEG_INFINITY, None);
    loop {
        let media_before = run_loop::media_time();
        let clock = run_loop::animation_time();
        let media_after = run_loop::media_time();
        tick_at(Some(layer), clock);
        if layer_animation_for_key(layer, 0, string::make("fade")) == 0 {
            removed = Some(media_after);
            break;
        }
        if media_before > give_up {
            break;
        }
        last_kept = media_before;
        std::thread::sleep(Duration::from_micros(500));
    }
    let removed = removed.unwrap_or_else(|| panic!("lead {lead}: never removed"));
    assert!(
        last_kept < expected_end + 1e-6 && removed >= expected_end - 1e-6,
        "lead {lead}: still shown {:.4} s and gone {:.4} s after its last frame",
        last_kept - expected_end,
        removed - expected_end
    );
    layer_remove_all_animations(layer, 0);
}

/// The render server never draws a time before the commit that began an animation.
///
/// For the p-x8a seam, the first half ends at `end_time`, the second commits at `end_time + 3.4 ms`,
/// and a frame sampled at `end_time + 1.8 ms` shows the second half's start rather than the model.
/// An animation with an explicit `beginTime` still shows the model before its begin time.
#[test]
fn screen_shows_nothing_from_before_commit() {
    let (end_time, begin_time) = (10.25, 10.25 + 0.0034);
    let turn = |begin: f64, from: f64, to: f64, committed: Option<f64>| {
        Arc::new(Program {
            timing: Timing {
                begin,
                duration: 0.25,
                ..Default::default()
            },
            removed: true,
            curve: None,
            kind: ProgramKind::Property(Property {
                key: "position.x".into(),
                from: Some(Value::Number(from)),
                to: Some(Value::Number(to)),
                ..Default::default()
            }),
            committed,
        })
    };
    let (first, second) = (
        turn(end_time - 0.25, 0.0, 100.0, Some(end_time - 0.25)),
        turn(begin_time, 100.0, 200.0, Some(begin_time)),
    );
    let model = Shown::new(1.0, Point { x: 200.0, y: 0.0 }, IDENTITY_3D, None);
    let at = |programs: &[Arc<Program>], time: f64| present(programs, model, time, true).position.x;
    assert_eq!(
        at(&[first.clone(), second], end_time + 0.0018),
        100.0,
        "the second half's start"
    );
    let given = turn(begin_time, 100.0, 200.0, None);
    assert_eq!(
        at(&[first.clone(), given.clone()], end_time + 0.0018),
        200.0,
        "a game's own beginTime: the model, as before"
    );
    assert!(
        close(at(&[first, given], begin_time + 0.125), 150.0),
        "from its begin, as before"
    );
}

/// When the clock lead grows by 10 ms after a wake is already armed, rearming schedules
/// the same animation timestamp 10 ms earlier in real time.
#[test]
fn lead_change_moves_the_wake_already_set() {
    let wake = Mutex::new(f64::INFINITY);
    let posted = RefCell::new(Vec::new());
    let (end, first_span) = run_loop::with_animation_lead(0.026, || {
        let end = run_loop::animation_time() + 0.1;
        let before = run_loop::media_time();
        arm(&wake, end, |delay, _| {
            posted.borrow_mut().push(run_loop::media_time() + delay)
        });
        (end, (run_loop::media_time() - before).max(0.0))
    });
    let second_span = run_loop::with_animation_lead(0.036, || {
        let before = run_loop::media_time();
        rearm(&wake, |delay, _| {
            posted.borrow_mut().push(run_loop::media_time() + delay)
        });
        (run_loop::media_time() - before).max(0.0)
    });
    let posted = posted.into_inner();
    assert_eq!(posted.len(), 2, "set again: {posted:?}");
    let first_offset = posted[0] - (end - 0.026);
    assert!(
        first_offset >= -0.002 && first_offset <= first_span + 0.002,
        "first for the old lead: {first_offset:.4} s off (span {first_span:.4} s)"
    );
    let second_offset = posted[1] - (end - 0.036);
    assert!(
        second_offset >= -0.002 && second_offset <= second_span + 0.002,
        "then for the new: {second_offset:.4} s off (span {second_span:.4} s)"
    );
    assert_eq!(*wake.lock().unwrap(), end, "for the same animation time");
}
