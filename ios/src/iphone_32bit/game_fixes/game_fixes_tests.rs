//! Unit tests for the 32-bit per-game fixes (`dungeon_plunder`, `spellcraft_screens`, `spellcraft_render`).
//!
//! Covers paid shop item filtering, Dungeon Plunder tile-walk carry-over at 120 Hz, Thumb-2
//! `BL`/`BLX` encoding and decoding, between-step animation motion detection (`HalfSteps`), and
//! fixed 60 Hz step accumulation (`Steps`).
//!
//! Uses `super::spellcraft_screens::without_paid` and `super::{thumb_call, thumb_call_target,
//! walk_on, HalfSteps, Steps, TileMove}`.
//!
//! Main parts, in order: the mock `Move` implementation of `TileMove`, the five unit tests, and
//! the `run_ticks` helper.

use std::cell::Cell;
use std::rc::Rc;

use super::spellcraft_screens::without_paid;
use super::{thumb_call, thumb_call_target, walk_on, HalfSteps, Steps, TileMove};

/// Mock cocos2d `CCMoveTo` matching Dungeon Plunder's `-[CCActionInterval step:]` behavior.
struct Move {
    duration: f32,
    elapsed: f32,
    first_tick: bool,
    from: f32,
    to: f32,
    at: Rc<Cell<f32>>,
}

impl TileMove for Move {
    fn step(&mut self, delta_seconds: f32) -> Result<(), String> {
        if std::mem::replace(&mut self.first_tick, false) {
            self.elapsed = 0.0;
        } else {
            self.elapsed += delta_seconds;
        }
        let progress = (self.elapsed / self.duration.max(f32::EPSILON)).clamp(0.0, 1.0);
        self.at.set(self.from + (self.to - self.from) * progress);
        Ok(())
    }

    fn elapsed(&self) -> Result<f32, String> {
        Ok(self.elapsed)
    }

    fn duration(&self) -> Result<f32, String> {
        Ok(self.duration)
    }

    fn is_done(&self) -> Result<bool, String> {
        Ok(self.elapsed >= self.duration)
    }
}

/// Verifies paid shop items are dropped in order and clean lists return `None`.
#[own_test]
fn real_money_items_leave_the_shop_list() {
    let paid = |item: u32| Ok(item.is_multiple_of(10));
    assert_eq!(without_paid(&[1, 20, 3, 40], paid), Ok(Some(vec![1, 3])));
    assert_eq!(without_paid(&[1, 3], paid), Ok(None));
}

/// Verifies Dungeon Plunder's 120 Hz tile walk moves smoothly at 5 tiles/s with no stalled frame.
///
/// Simulates up to 0.8 ms frame-delivery jitter while stepping `CCMoveTo` actions and chaining
/// each 0.2 s tile through [`walk_on`].
#[own_test]
fn dungeon_plunder_walks_on_without_still_frame_per_tile() {
    let at = Rc::new(Cell::new(0.0f32));
    let (mut current, mut last): (Option<Move>, Option<Move>) = (None, None);
    let mut tile = 0.0f32;
    let mut places = Vec::new();
    let (mut seed, mut called) = (7u32, 0.0f64);
    for frame in 0..=480 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let late = f64::from(seed >> 8) / f64::from(1u32 << 24) * 0.0008;
        let now = f64::from(frame) / 120.0 + late;
        let delta_seconds = (now - std::mem::replace(&mut called, now)) as f32;
        if let Some(active_move) = current.as_mut() {
            active_move.step(delta_seconds).unwrap();
            if active_move.is_done().unwrap() {
                last = current.take();
            }
        }
        if current.is_none() {
            tile += 1.0;
            let mut next = Move {
                duration: 0.2,
                elapsed: 0.0,
                first_tick: true,
                from: at.get(),
                to: tile,
                at: at.clone(),
            };
            walk_on(&mut next, last.as_ref()).unwrap();
            current = Some(next);
        }
        places.push(at.get());
    }
    // From the second tile on (the walk's very start may stand still once).
    let steps: Vec<f32> = places.windows(2).skip(30).map(|pair| pair[1] - pair[0]).collect();
    let (low, high) = steps.iter().fold((f32::MAX, 0.0f32), |(min_step, max_step), &step| {
        (min_step.min(step), max_step.max(step))
    });
    assert!(
        low > 0.03 && high < 0.06,
        "every frame moves about 1/24 of a tile: {low}..{high}"
    );
    let tiles_per_second = (places[480] - places[120]) / 3.0;
    assert!(
        (tiles_per_second - 5.0).abs() < 0.05,
        "0.2 s a tile: {tiles_per_second} tiles a second"
    );
}

#[own_test]
fn thumb_calls_read_and_write_like_the_listing() {
    // The game's own call at 0xbe81e: bl 0xca12c (nodeTransform).
    assert_eq!(
        thumb_call_target(0xfc85f00bu32.to_le_bytes(), 0xbe81e),
        Some((0xca12c, false))
    );
    assert_eq!(thumb_call(0xbe81e, 0xca12c, false), 0xfc85f00bu32.to_le_bytes());
    // To an ARM stub, backwards, from a 2-aligned place: BLX.
    let blx = thumb_call(0xbe81e, 0x10_0a8, true);
    assert_eq!(thumb_call_target(blx, 0xbe81e), Some((0x10_0a8, true)));
    assert_eq!(
        thumb_call_target([0, 0xbf, 0, 0xbf], 0x100),
        None,
        "two nops are no call"
    );
}

#[own_test]
fn only_moving_animations_are_drawn_ahead() {
    let mut half = HalfSteps::default();
    half.begin(1, 0.0);
    assert_eq!(
        (half.ahead(0xa, 10), half.ahead(0xb, 3)),
        (0.0, 0.0),
        "first seen: not known to move"
    );
    half.begin(0, 0.5);
    assert_eq!(half.ahead(0xa, 10), 0.0);
    half.begin(1, 0.0);
    assert_eq!(
        (half.ahead(0xa, 11), half.ahead(0xb, 3)),
        (0.0, 0.0),
        "a step drawn on time"
    );
    half.begin(0, 0.5);
    assert_eq!(
        (half.ahead(0xa, 11), half.ahead(0xb, 3)),
        (0.5, 0.0),
        "the moving one half a step ahead, the still one not"
    );
    half.begin(2, 0.25);
    assert_eq!(half.ahead(0xa, 13), 0.25, "two steps at once");
    half.end();
    assert_eq!(
        half.ahead(0xa, 13),
        0.0,
        "drawn outside the render loop (AEGLAnimationView): as it is"
    );
}

#[own_test]
fn spellcraft_keeps_sixty_steps_per_second_at_any_tick_rate() {
    let mut steps = Steps::default();
    let made = run_ticks(&mut steps, 10.0, 1.0 / 120.0, 241);
    assert_eq!(made[0], 1, "the first tick makes one step, as the game's loop");
    assert_eq!(made[1..].iter().sum::<u32>(), 120, "two seconds at 120 Hz: 120 steps");
    assert!(
        made[1..].iter().all(|&count| count <= 1),
        "never two steps in one 120 Hz tick: {made:?}"
    );
    let mut steps = Steps::default();
    let made = run_ticks(&mut steps, 10.0, 1.0 / 60.0, 121);
    assert_eq!(made[1..].iter().sum::<u32>(), 120, "at 60 Hz the same");
    // Uneven ticks still add up.
    let mut steps = Steps::default();
    let times = [0.0, 0.010, 0.013, 0.031, 0.040, 0.058, 0.0666667];
    let made: u32 = times.iter().map(|offset| steps.tick(5.0 + offset)).sum::<u32>() - 1;
    assert_eq!(made, 4, "{times:?}");
    // A half-second stall: one step, no catching up after.
    let stalled_steps = steps.tick(5.6);
    assert_eq!((stalled_steps, steps.tick(5.6 + 1.0 / 60.0)), (1, 1));
}

fn run_ticks(steps: &mut Steps, from: f64, every: f64, ticks: usize) -> Vec<u32> {
    (0..ticks).map(|i| steps.tick(from + i as f64 * every)).collect()
}
