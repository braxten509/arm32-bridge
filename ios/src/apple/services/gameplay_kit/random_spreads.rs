//! `GKRandomDistribution`: dice, bell curves and shuffled bags over a random source.
//!
//! Used by `super::register`. Uses `super::random_sources` and `crate::apple::shared`.
//!
//! The source may be the game's own object: numbers are asked for by message.
//!
//! Main parts, in order: `register`, making them, drawing numbers, the bell curve, and the shuffled bag.

use super::random_sources::shared;
use super::{allocated, handed_over, kept, PerObject, INSTANCE_SIZE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use rustc_hash::FxHashMap;

const SOURCE: &str = "gkSource";
const LOWEST: &str = "gkLowest";
const HIGHEST: &str = "gkHighest";
const MEAN: &str = "gkMean";
const DEVIATION: &str = "gkDeviation";
/// How many deviations of a bell curve lie between its middle and either end.
const DEVIATIONS_TO_END: f32 = 3.0;
/// Draws before a number that must fit is taken as near as possible.
const MOST_DRAWS: usize = 64;

/// The numbers not yet taken out of a shuffled bag.
#[derive(Default)]
struct Bag {
    left: u64,
    /// The place in the bag to the number lying there, where that isn't the number of the place itself.
    moved: FxHashMap<u64, u64>,
}

static BAGS: PerObject<Bag> = PerObject::new();

pub(super) fn register() {
    let spread = define_class("GKRandomDistribution", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(spread, &[runtime::protocol_named("GKRandom")]);
    class_methods(
        spread,
        &[
            ("distributionWithLowestValue:highestValue:", make as usize),
            ("distributionForDieWithSideCount:", make_die as usize),
            ("d6", make_six as usize),
            ("d20", make_twenty as usize),
        ],
    );
    methods(
        spread,
        &[
            ("init", init as usize),
            (
                "initWithRandomSource:lowestValue:highestValue:",
                init_with_source as usize,
            ),
            ("lowestValue", lowest_value as usize),
            ("highestValue", highest_value as usize),
            ("numberOfPossibleOutcomes", outcomes as usize),
            ("nextInt", next_int as usize),
            ("nextIntWithUpperBound:", next_below as usize),
            ("nextUniform", next_uniform as usize),
            ("nextBool", next_bool as usize),
        ],
    );
    let bell = define_class("GKGaussianDistribution", "GKRandomDistribution", INSTANCE_SIZE);
    methods(
        bell,
        &[
            (
                "initWithRandomSource:lowestValue:highestValue:",
                bell_with_ends as usize,
            ),
            ("initWithRandomSource:mean:deviation:", bell_with_mean as usize),
            ("mean", mean as usize),
            ("deviation", deviation as usize),
            ("nextInt", bell_next as usize),
        ],
    );
    let shuffled = define_class("GKShuffledDistribution", "GKRandomDistribution", INSTANCE_SIZE);
    methods(shuffled, &[("nextInt", bag_next as usize)]);
    runtime::on_object_finished(|object| {
        BAGS.forget(object);
    });
}

fn made(class: Class, lowest: isize, highest: isize) -> Id {
    let arguments = [shared(), lowest as usize, highest as usize];
    let initializer = "initWithRandomSource:lowestValue:highestValue:";
    handed_over(runtime::send(allocated(class), initializer, &arguments))
}

extern "C" fn make(class: Class, _: Sel, lowest: isize, highest: isize) -> Id {
    made(class, lowest, highest)
}

extern "C" fn make_die(class: Class, _: Sel, sides: isize) -> Id {
    made(class, 1, sides)
}

extern "C" fn make_six(class: Class, _: Sel) -> Id {
    made(class, 1, 6)
}

extern "C" fn make_twenty(class: Class, _: Sel) -> Id {
    made(class, 1, 20)
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    let initializer = "initWithRandomSource:lowestValue:highestValue:";
    runtime::send(this, initializer, &[shared(), 0, i32::MAX as usize])
}

extern "C" fn init_with_source(this: Id, _: Sel, source: Id, lowest: isize, highest: isize) -> Id {
    set_ends(this, source, lowest, highest);
    this
}

fn set_ends(this: Id, source: Id, lowest: isize, highest: isize) {
    property_set_object(this, SOURCE, source);
    property_set(this, LOWEST, lowest as u64);
    property_set(this, HIGHEST, highest.max(lowest) as u64);
}

/// The lowest and the highest number that can come up.
fn ends(this: Id) -> (isize, isize) {
    let read = |key| property_get(this, key).unwrap_or(0) as isize;
    (read(LOWEST), read(HIGHEST))
}

fn count(this: Id) -> usize {
    let (lowest, highest) = ends(this);
    (highest.wrapping_sub(lowest) as usize).saturating_add(1)
}

/// A number from 0 up to but not `bound`, from the source.
fn draw_below(this: Id, bound: usize) -> usize {
    runtime::send(kept(this, SOURCE), "nextIntWithUpperBound:", &[bound])
}

extern "C" fn lowest_value(this: Id, _: Sel) -> isize {
    ends(this).0
}

extern "C" fn highest_value(this: Id, _: Sel) -> isize {
    ends(this).1
}

extern "C" fn outcomes(this: Id, _: Sel) -> usize {
    count(this)
}

extern "C" fn next_int(this: Id, _: Sel) -> isize {
    ends(this).0.wrapping_add(draw_below(this, count(this)) as isize)
}

/// The next number of this spread, whatever kind it is.
fn next(this: Id) -> isize {
    runtime::send(this, "nextInt", &[]) as isize
}

extern "C" fn next_below(this: Id, _: Sel, bound: usize) -> usize {
    let limit = bound.min(isize::MAX as usize) as isize;
    let (lowest, highest) = ends(this);
    let (least, most) = (lowest.max(0), highest.min(limit - 1));
    if most < least {
        return 0;
    }
    let fits = |number: &isize| (least..=most).contains(number);
    // Where hardly any number of the spread fits, one of those that do is taken instead.
    let drawn = (0..MOST_DRAWS).map(|_| next(this)).find(fits);
    drawn.unwrap_or_else(|| least + draw_below(this, (most - least) as usize + 1) as isize) as usize
}

/// From lowest divided by highest up to 1.
extern "C" fn next_uniform(this: Id, _: Sel) -> f32 {
    let highest = ends(this).1;
    let number = next(this);
    if highest == 0 {
        0.0
    } else {
        number as f32 / highest as f32
    }
}

extern "C" fn next_bool(this: Id, _: Sel) -> bool {
    draw_below(this, 2) == 1
}

extern "C" fn bell_with_ends(this: Id, _: Sel, source: Id, lowest: isize, highest: isize) -> Id {
    set_ends(this, source, lowest, highest);
    set_curve(
        this,
        (lowest as f32 + highest as f32) / 2.0,
        (highest as f32 - lowest as f32) / (2.0 * DEVIATIONS_TO_END),
    );
    this
}

extern "C" fn bell_with_mean(this: Id, _: Sel, source: Id, mean: f32, deviation: f32) -> Id {
    let reach = DEVIATIONS_TO_END * deviation.abs();
    set_ends(this, source, (mean - reach) as isize, (mean + reach) as isize);
    set_curve(this, mean, deviation.abs());
    this
}

fn set_curve(this: Id, mean: f32, deviation: f32) {
    property_set(this, MEAN, mean.to_bits() as u64);
    property_set(this, DEVIATION, deviation.to_bits() as u64);
}

fn curve_number(this: Id, key: &'static str) -> f32 {
    f32::from_bits(property_get(this, key).unwrap_or(0) as u32)
}

extern "C" fn mean(this: Id, _: Sel) -> f32 {
    curve_number(this, MEAN)
}

extern "C" fn deviation(this: Id, _: Sel) -> f32 {
    curve_number(this, DEVIATION)
}

/// A number near the middle more often than near the ends (Box and Muller's way).
extern "C" fn bell_next(this: Id, _: Sel) -> isize {
    let (lowest, highest) = ends(this);
    let (mean, deviation) = (curve_number(this, MEAN) as f64, curve_number(this, DEVIATION) as f64);
    let fraction = || (draw_below(this, u32::MAX as usize) as f64 + 1.0) / (u32::MAX as f64 + 1.0);
    for _ in 0..MOST_DRAWS {
        let distance = (-2.0 * fraction().ln()).sqrt();
        let number = mean + deviation * distance * (std::f64::consts::TAU * fraction()).cos();
        let number = number.round() as isize;
        if (lowest..=highest).contains(&number) {
            return number;
        }
    }
    (mean.round() as isize).clamp(lowest, highest)
}

/// Each number comes up once before any comes again.
extern "C" fn bag_next(this: Id, _: Sel) -> isize {
    let all = count(this) as u64;
    let left = BAGS.with(this, |bag| {
        if bag.left == 0 || bag.left > all {
            bag.left = all;
            bag.moved.clear();
        }
        bag.left
    });
    let place = draw_below(this, left as usize) as u64;
    let number = BAGS.with(this, |bag| {
        let last = left - 1;
        let at_last = bag.moved.remove(&last).unwrap_or(last);
        bag.left = last;
        if place >= last {
            at_last
        } else {
            bag.moved.insert(place, at_last).unwrap_or(place)
        }
    });
    ends(this).0.wrapping_add(number as isize)
}
