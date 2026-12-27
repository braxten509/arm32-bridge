//! Two scripted fingers that go apart or together, for runs on a PC.
//!
//! Used by `super::test_taps` for a step like `pinch x,y 40>160`. Uses `super::{delivery, moves, objects,
//! samples}`,
//! `core_data::run_loop` and `graphics::{geometry, pictures}`.
//!
//! Main parts, in order: how the fingers move, and `send_pinch`.

use std::time::Duration;

use super::delivery::deliver_now;
use super::moves::deliver_moves;
use super::objects::{now, Phase};
use super::samples::{Move, Sample};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::Point;
use crate::apple::graphics::pictures;

const STEPS: usize = 12;
const STEP_MILLIS: u64 = 25;

/// Puts two fingers side by side around `middle`, `from` points apart, moves them to `to` and lifts them.
pub(super) fn send_pinch(middle: Point, (from, to): (f64, f64), fingers: [i32; 2], drawn: String) {
    crate::log!("test pinch at {:.0},{:.0} from {from} to {to}", middle.x, middle.y);
    let place = move |side: f64, apart: f64| Point {
        x: middle.x + side * apart / 2.0,
        y: middle.y,
    };
    let send = move |phase: Phase, apart: f64| {
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            let places = fingers.into_iter().zip([place(-1.0, apart), place(1.0, apart)]);
            if phase != Phase::Moved {
                places.for_each(|(finger, point)| deliver_now(finger, phase, point));
                return;
            }
            let moves = places.map(|(finger, point)| Move {
                finger,
                sample: Sample { point, stamp: now() },
                history: Vec::new(),
            });
            deliver_moves(moves.collect());
        })));
    };
    std::thread::spawn(move || {
        send(Phase::Began, from);
        for step in 1..=STEPS {
            std::thread::sleep(Duration::from_millis(STEP_MILLIS));
            send(Phase::Moved, from + (to - from) * step as f64 / STEPS as f64);
        }
        std::thread::sleep(Duration::from_millis(STEP_MILLIS));
        send(Phase::Ended, to);
        run_loop::post(run_loop::Work::Native(Box::new(move || pictures::on_next_draw(drawn))));
    });
}
