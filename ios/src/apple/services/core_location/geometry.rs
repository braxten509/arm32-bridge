//! Distances and directions on the flattened ball Apple measures on (WGS 84).
//!
//! Used by `super::places` (`distanceFromLocation:`), `super::regions` and `super::tracking` (distance filters,
//! regions, visits). Uses `super::Coordinate`.
//!
//! Main parts, in order: the ball, `meters_nearby`, `meters_apart`, and `holds`.

use super::Coordinate;

/// Longest distance from the middle of the Earth, and how flat it is.
const EQUATOR_RADIUS_METERS: f64 = 6_378_137.0;
const FLATNESS: f64 = 1.0 / 298.257_223_563;
/// Places whose latitudes and longitudes both differ by less than this are measured as if the ground were
/// flat. Apple's answers put the edge between 2 and 3 degrees; nothing nearer is measured.
const MOST_FLAT_DEGREES: f64 = 2.5;
/// The flat ground is measured this far north of the first place, as Apple's answers come out.
const FLAT_SCALE_NORTH_DEGREES: f64 = 0.0005;
/// Exactly opposite places are measured with the second this far north, as Apple's answers come out.
const OPPOSITE_NUDGE_DEGREES: f64 = 0.0001;
/// How near to none the sine of the arc between opposite places is.
const OPPOSITE_SINE: f64 = 1e-12;
const MOST_DISTANCE_STEPS: usize = 100;
const MOST_LATITUDE: f64 = 90.0;

/// The distance to a place so many degrees north and east of one at `latitude`, taking the ground as flat.
fn meters_nearby(latitude: f64, north: f64, east: f64) -> f64 {
    let (sine, cosine) = (latitude + FLAT_SCALE_NORTH_DEGREES).to_radians().sin_cos();
    let squareness = FLATNESS * (2.0 - FLATNESS);
    let share = 1.0 - squareness * sine * sine;
    let north_radius = EQUATOR_RADIUS_METERS * (1.0 - squareness) / share.powf(1.5);
    let east_radius = EQUATOR_RADIUS_METERS / share.sqrt();
    (north_radius * north.to_radians()).hypot(east_radius * cosine * east.to_radians())
}

/// The distance over the ground between two places, found step by step (Vincenty's way).
///
/// Places nearly, but not exactly, opposite each other end a little less exact.
///
/// As Apple's, a latitude off the Earth makes it none, and longitudes go round.
pub(super) fn meters_apart(first: Coordinate, second: Coordinate) -> f64 {
    if first.latitude.abs() > MOST_LATITUDE || second.latitude.abs() > MOST_LATITUDE {
        return 0.0;
    }
    let reduced = |latitude: f64| ((1.0 - FLATNESS) * latitude.to_radians().tan()).atan();
    let ((sine_one, cosine_one), (sine_two, cosine_two)) =
        (reduced(first.latitude).sin_cos(), reduced(second.latitude).sin_cos());
    let around = (second.longitude - first.longitude + 180.0).rem_euclid(360.0) - 180.0;
    let north = second.latitude - first.latitude;
    if around.abs().max(north.abs()) < MOST_FLAT_DEGREES {
        return meters_nearby(first.latitude, north, around);
    }
    let around = around.to_radians();
    let mut turned = around;
    let mut meters = 0.0;
    for _ in 0..MOST_DISTANCE_STEPS {
        let (sine_turn, cosine_turn) = turned.sin_cos();
        let across = cosine_two * sine_turn;
        let along = cosine_one * sine_two - sine_one * cosine_two * cosine_turn;
        let sine_arc = across.hypot(along);
        let cosine_arc = sine_one * sine_two + cosine_one * cosine_two * cosine_turn;
        if sine_arc < OPPOSITE_SINE {
            // The same place, or the one exactly opposite, from where every way round is as short.
            if cosine_arc > 0.0 {
                return 0.0;
            }
            let north = second.latitude + OPPOSITE_NUDGE_DEGREES;
            let nudged = Coordinate {
                latitude: if north > MOST_LATITUDE {
                    second.latitude - OPPOSITE_NUDGE_DEGREES
                } else {
                    north
                },
                longitude: second.longitude,
            };
            return meters_apart(first, nudged);
        }
        let arc = sine_arc.atan2(cosine_arc);
        let sine_course = cosine_one * across / sine_arc;
        let course = 1.0 - sine_course * sine_course;
        let middle = if course > 1e-12 {
            cosine_arc - 2.0 * sine_one * sine_two / course
        } else {
            0.0
        };
        let spread = 2.0 * middle * middle - 1.0;
        let square = course * EQUATOR_RADIUS_METERS.powi(2) / (EQUATOR_RADIUS_METERS * (1.0 - FLATNESS)).powi(2);
        let square = square - course;
        let stretch = 1.0 + square / 16384.0 * (4096.0 + square * (-768.0 + square * (320.0 - 175.0 * square)));
        let bend = square / 1024.0 * (256.0 + square * (-128.0 + square * (74.0 - 47.0 * square)));
        let last = bend / 6.0 * middle * (4.0 * sine_arc * sine_arc - 3.0) * (4.0 * middle * middle - 3.0);
        let less = bend * sine_arc * (middle + bend / 4.0 * (cosine_arc * spread - last));
        meters = EQUATOR_RADIUS_METERS * (1.0 - FLATNESS) * stretch * (arc - less);
        let part = FLATNESS / 16.0 * course * (4.0 + FLATNESS * (4.0 - 3.0 * course));
        let more = arc + part * sine_arc * (middle + part * cosine_arc * spread);
        let next = around + (1.0 - part) * FLATNESS * sine_course * more;
        if (next - turned).abs() < 1e-9 {
            break;
        }
        turned = next;
    }
    meters
}

/// Whether a circle holds a place.
pub(super) fn holds(center: Coordinate, radius: f64, at: Coordinate) -> bool {
    radius >= 0.0 && meters_apart(center, at) <= radius
}
