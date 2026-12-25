//! The arithmetic of GameplayKit's noise: smooth chance over space, and ways to change it.
//!
//! Used by `super::noise` and `super::noise_maps`. Uses nothing of ours.
//!
//! The shapes follow Ken Perlin's and Steven Worley's published methods. Each seed gives its own
//! landscape, but not the very one an iPhone draws.
//!
//! Main parts, in order: `Recipe`, layers of smooth noise, cells, `Recipe::value`, and small helpers.

use std::sync::Arc;

/// A place in the noise's space.
pub(super) type Spot = [f64; 3];

/// The numbers of a noise with layers.
#[derive(Clone, Copy, Debug)]
pub(super) struct Layers {
    pub(super) frequency: f64,
    pub(super) count: isize,
    /// How strong each layer is next to the one before.
    pub(super) persistence: f64,
    /// How much finer each layer is than the one before.
    pub(super) lacunarity: f64,
    pub(super) seed: i32,
}

/// How to work out a noise's value.
#[derive(Clone, Debug)]
pub(super) enum Recipe {
    Constant(f64),
    Perlin(Layers),
    Billow(Layers),
    Ridged(Layers),
    Cells {
        frequency: f64,
        displacement: f64,
        with_distance: bool,
        seed: i32,
    },
    Cylinders(f64),
    Spheres(f64),
    Checkerboard(f64),
    Absolute(Arc<Recipe>),
    Clamped(Arc<Recipe>, f64, f64),
    Power(Arc<Recipe>, f64),
    Inverted(Arc<Recipe>),
    /// Between the given values a smooth curve, or terraces.
    Curve(Arc<Recipe>, Vec<(f64, f64)>),
    Terraces(Arc<Recipe>, Vec<f64>, bool),
    PowerOf(Arc<Recipe>, Arc<Recipe>),
    Sum(Arc<Recipe>, Arc<Recipe>),
    Product(Arc<Recipe>, Arc<Recipe>),
    Least(Arc<Recipe>, Arc<Recipe>),
    Greatest(Arc<Recipe>, Arc<Recipe>),
    Displaced(Arc<Recipe>, [Arc<Recipe>; 3]),
    Turbulent(Arc<Recipe>, Layers, f64),
    Moved(Arc<Recipe>, Spot),
    Scaled(Arc<Recipe>, Spot),
    /// Turned by a matrix, given by rows.
    Turned(Arc<Recipe>, [Spot; 3]),
    /// One of several, chosen by another noise: the borders between them, and how far each blends.
    Selected {
        parts: Vec<Arc<Recipe>>,
        choice: Arc<Recipe>,
        borders: Vec<f64>,
        blends: Vec<f64>,
    },
}

/// A number from -1 to 1 that only depends on the corner and the seed.
fn corner_number(corner: [i64; 3], seed: i32, which: u64) -> f64 {
    let mut mixed = (seed as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ which.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    for number in corner {
        mixed = (mixed ^ number as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed ^= mixed >> 29;
        mixed = mixed.wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^= mixed >> 32;
    }
    mixed as f64 / u64::MAX as f64 * 2.0 - 1.0
}

fn blend(first: f64, second: f64, part: f64) -> f64 {
    first + (second - first) * part
}

/// Starts and ends without a kink.
fn eased(part: f64) -> f64 {
    part * part * part * (part * (part * 6.0 - 15.0) + 10.0)
}

/// Smooth noise from about -1 to 1, 0 at each whole corner.
fn smooth(spot: Spot, seed: i32) -> f64 {
    let low = spot.map(|number| number.floor());
    let inside: Spot = std::array::from_fn(|axis| spot[axis] - low[axis]);
    let slope = |step: [i64; 3]| {
        let corner = std::array::from_fn(|axis| low[axis] as i64 + step[axis]);
        // One of the twelve directions to a cube's edges, as in Perlin's improved noise.
        let choice = ((corner_number(corner, seed, 0) + 1.0) * 6.0) as usize % 12;
        let away: Spot = std::array::from_fn(|axis| inside[axis] - step[axis] as f64);
        let (first, second) = match choice / 4 {
            0 => (away[0], away[1]),
            1 => (away[0], away[2]),
            _ => (away[1], away[2]),
        };
        let first = if choice & 1 == 0 { first } else { -first };
        let second = if choice & 2 == 0 { second } else { -second };
        first + second
    };
    let part = inside.map(eased);
    let along = |up: i64, deep: i64| blend(slope([0, up, deep]), slope([1, up, deep]), part[0]);
    let side = |deep: i64| blend(along(0, deep), along(1, deep), part[1]);
    blend(side(0), side(1), part[2])
}

impl Layers {
    /// Adds the layers up, each `shaped` before.
    fn sum(&self, spot: Spot, shaped: impl Fn(f64) -> f64) -> f64 {
        let (mut frequency, mut strength, mut total) = (self.frequency, 1.0, 0.0);
        for layer in 0..self.count.clamp(1, 30) {
            let place = spot.map(|number| number * frequency);
            total += shaped(smooth(place, self.seed.wrapping_add(layer as i32))) * strength;
            frequency *= self.lacunarity;
            strength *= self.persistence;
        }
        total
    }

    /// Sharp ridges: each layer is strong only where the one before was high.
    fn ridges(&self, spot: Spot) -> f64 {
        const GAIN: f64 = 2.0;
        let (mut frequency, mut weight, mut total, mut share) = (self.frequency, 1.0, 0.0, 1.0);
        for layer in 0..self.count.clamp(1, 30) {
            let place = spot.map(|number| number * frequency);
            let ridge = 1.0 - smooth(place, self.seed.wrapping_add(layer as i32)).abs();
            let height = ridge * ridge * weight;
            weight = (height * GAIN).clamp(0.0, 1.0);
            total += height * share;
            frequency *= self.lacunarity;
            share /= self.lacunarity.max(1.0);
        }
        total * 1.25 - 1.0
    }
}

/// A value for each cell around scattered points, and if asked the distance to the nearest point.
fn cells(spot: Spot, displacement: f64, with_distance: bool, seed: i32) -> f64 {
    let low = spot.map(|number| number.floor() as i64);
    let mut nearest = (f64::INFINITY, [0i64; 3]);
    for step in 0..125 {
        let step = [step % 5 - 2, step / 5 % 5 - 2, step / 25 - 2];
        let cell: [i64; 3] = std::array::from_fn(|axis| low[axis] + step[axis]);
        let squares = (0..3).map(|axis| {
            let point = cell[axis] as f64 + (corner_number(cell, seed, axis as u64 + 1) + 1.0) / 2.0;
            (point - spot[axis]).powi(2)
        });
        let distance: f64 = squares.sum();
        if distance < nearest.0 {
            nearest = (distance, cell);
        }
    }
    let height = displacement * corner_number(nearest.1, seed, 4);
    if with_distance {
        nearest.0.sqrt() * 3f64.sqrt() - 1.0 + height
    } else {
        height
    }
}

/// 1 on every whole distance, -1 halfway between.
fn rings(distance: f64) -> f64 {
    let inside = distance - distance.floor();
    1.0 - inside.min(1.0 - inside) * 4.0
}

/// A smooth curve through `points`, straight on beyond both ends.
fn on_curve(points: &[(f64, f64)], value: f64) -> f64 {
    let Some(after) = points.iter().position(|point| point.0 > value) else {
        return points.last().map_or(value, |point| point.1);
    };
    if after == 0 {
        return points[0].1;
    }
    let at = |index: usize| points[index.min(points.len() - 1)].1;
    let (before, first) = (at(after.saturating_sub(2)), at(after - 1));
    let (second, beyond) = (at(after), at(after + 1));
    let part = (value - points[after - 1].0) / (points[after].0 - points[after - 1].0);
    // The cubic through the two points that knows the two beside them.
    let cube = (beyond - second) - (before - first);
    let square = (before - first) - cube;
    ((cube * part + square) * part + (second - before)) * part + first
}

/// Flat near each peak and steep before the next one.
fn on_terraces(peaks: &[f64], inverted: bool, value: f64) -> f64 {
    let Some(after) = peaks.iter().position(|&peak| peak > value) else {
        return peaks.last().copied().unwrap_or(value);
    };
    if after == 0 {
        return peaks[0];
    }
    let (low, high) = (peaks[after - 1], peaks[after]);
    let part = (value - low) / (high - low);
    if inverted {
        blend(high, low, (1.0 - part) * (1.0 - part))
    } else {
        blend(low, high, part * part)
    }
}

impl Recipe {
    /// The noise's value at `spot`.
    pub(super) fn value(&self, spot: Spot) -> f64 {
        match self {
            Recipe::Constant(value) => *value,
            Recipe::Perlin(layers) => layers.sum(spot, |value| value),
            Recipe::Billow(layers) => layers.sum(spot, |value| value.abs() * 2.0 - 1.0) + 0.5,
            Recipe::Ridged(layers) => layers.ridges(spot),
            Recipe::Cells {
                frequency,
                displacement,
                with_distance,
                seed,
            } => cells(
                spot.map(|number| number * frequency),
                *displacement,
                *with_distance,
                *seed,
            ),
            Recipe::Cylinders(frequency) => rings(spot[0].hypot(spot[2]) * frequency),
            Recipe::Spheres(frequency) => rings(spot[0].hypot(spot[1]).hypot(spot[2]) * frequency),
            Recipe::Checkerboard(size) => {
                let squares = spot.map(|number| (number / size.max(f64::MIN_POSITIVE)).floor() as i64);
                if squares.iter().fold(0, |sum, square| sum ^ (square & 1)) == 0 {
                    1.0
                } else {
                    -1.0
                }
            }
            Recipe::Absolute(inner) => inner.value(spot).abs(),
            Recipe::Clamped(inner, low, high) => inner.value(spot).max(*low).min(*high),
            Recipe::Power(inner, power) => signed_power(inner.value(spot), *power),
            Recipe::Inverted(inner) => -inner.value(spot),
            Recipe::Curve(inner, points) => on_curve(points, inner.value(spot)),
            Recipe::Terraces(inner, peaks, inverted) => on_terraces(peaks, *inverted, inner.value(spot)),
            Recipe::PowerOf(inner, power) => signed_power(inner.value(spot), power.value(spot)),
            Recipe::Sum(first, second) => first.value(spot) + second.value(spot),
            Recipe::Product(first, second) => first.value(spot) * second.value(spot),
            Recipe::Least(first, second) => first.value(spot).min(second.value(spot)),
            Recipe::Greatest(first, second) => first.value(spot).max(second.value(spot)),
            Recipe::Displaced(inner, by) => inner.value(std::array::from_fn(|axis| spot[axis] + by[axis].value(spot))),
            Recipe::Turbulent(inner, layers, power) => inner.value(std::array::from_fn(|axis| {
                let own = Layers {
                    seed: layers.seed.wrapping_add(axis as i32),
                    ..*layers
                };
                spot[axis] + own.sum(spot, |value| value) * power
            })),
            Recipe::Moved(inner, by) => inner.value(std::array::from_fn(|axis| spot[axis] + by[axis])),
            Recipe::Scaled(inner, by) => inner.value(std::array::from_fn(|axis| spot[axis] * by[axis])),
            Recipe::Turned(inner, rows) => {
                inner.value(rows.map(|row| row[0] * spot[0] + row[1] * spot[1] + row[2] * spot[2]))
            }
            Recipe::Selected {
                parts,
                choice,
                borders,
                blends,
            } => selected(parts, borders, blends, choice.value(spot), spot),
        }
    }
}

/// A power that keeps the sign, so that every value has one.
fn signed_power(value: f64, power: f64) -> f64 {
    value.abs().powf(power).copysign(value)
}

/// The part `chosen` falls into, mixed with its neighbor near their border.
fn selected(parts: &[Arc<Recipe>], borders: &[f64], blends: &[f64], chosen: f64, spot: Spot) -> f64 {
    let Some(last) = parts.len().checked_sub(1) else {
        return 0.0;
    };
    let index = borders.iter().filter(|&&border| chosen >= border).count().min(last);
    for border in [index.wrapping_sub(1), index] {
        let (Some(&at), Some(&reach)) = (borders.get(border), blends.get(border)) else {
            continue;
        };
        if border < last && reach > 0.0 && (chosen - at).abs() < reach {
            let part = eased((chosen - at + reach) / (2.0 * reach));
            return blend(parts[border].value(spot), parts[border + 1].value(spot), part);
        }
    }
    parts[index].value(spot)
}
