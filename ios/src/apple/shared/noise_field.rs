//! 3D rotating simplex noise shared by SpriteKit, SceneKit, and UIKit noise and turbulence fields.
//!
//! Used by `graphics::sprite_kit::physics_fields`, `graphics::scene_kit::force_fields`, and
//! `screens::dynamics::fields`. Uses only standard library math.
//!
//! Main parts, in order: simplex constants and lookup tables, `rotating_simplex_force`,
//! `plane_swirl_at`, and private helpers for smoothness frequency, corner ordering, hashing,
//! gradient rotation, and corner accumulation.

/// Skew and unskew factors for the 3D simplex grid (`1/3` and `1/6`).
const SKEW_FACTOR: f64 = 1.0 / 3.0;
const UNSKEW_FACTOR: f64 = 1.0 / 6.0;
/// Radial falloff limit squared for each simplex corner.
const FALLOFF_RADIUS_SQUARED: f64 = 0.6;
/// Derivative factor on the quartic radial kernel (`-2 * 4`).
const KERNEL_SLOPE_FACTOR: f64 = -8.0;
/// Squared amplitude scale (`28 * 28`) matching Apple's noise force strength.
const FORCE_SCALE: f64 = 784.0;
/// Smoothness-to-frequency rational constants (`(14 - 12 * s) / (1 + 12 * s)`).
const SMOOTHNESS_BASE: f64 = 14.0;
const SMOOTHNESS_SPAN: f64 = 12.0;
/// Component length (`sqrt(2 / 3)`) for cube-corner gradients scaled to `sqrt(2)`.
const CORNER_AXIS: f64 = 0.816_496_580_927_726;
/// Table wrap modulus and bit masks for lookup indexing.
const PERMUTATION_PERIOD: f64 = 256.0;
const PERMUTATION_MASK: usize = 255;
const GRADIENT_MASK: usize = 15;

/// Ken Perlin's published 256-entry permutation table.
const PERMUTATION: [u8; 256] = [
    151, 160, 137, 91, 90, 15, 131, 13, 201, 95, 96, 53, 194, 233, 7, 225, 140, 36, 103, 30, 69, 142, 8, 99, 37, 240,
    21, 10, 23, 190, 6, 148, 247, 120, 234, 75, 0, 26, 197, 62, 94, 252, 219, 203, 117, 35, 11, 32, 57, 177, 33, 88,
    237, 149, 56, 87, 174, 20, 125, 136, 171, 168, 68, 175, 74, 165, 71, 134, 139, 48, 27, 166, 77, 146, 158, 231, 83,
    111, 229, 122, 60, 211, 133, 230, 220, 105, 92, 41, 55, 46, 245, 40, 244, 102, 143, 54, 65, 25, 63, 161, 1, 216,
    80, 73, 209, 76, 132, 187, 208, 89, 18, 169, 200, 196, 135, 130, 116, 188, 159, 86, 164, 100, 109, 198, 173, 186,
    3, 64, 52, 217, 226, 250, 124, 123, 5, 202, 38, 147, 118, 126, 255, 82, 85, 212, 207, 206, 59, 227, 47, 16, 58, 17,
    182, 189, 28, 42, 223, 183, 170, 213, 119, 248, 152, 2, 44, 154, 163, 70, 221, 153, 101, 155, 167, 43, 172, 9, 129,
    22, 39, 253, 19, 98, 108, 110, 79, 113, 224, 232, 178, 185, 112, 104, 218, 246, 97, 228, 251, 34, 242, 193, 238,
    210, 144, 12, 191, 179, 162, 241, 81, 51, 145, 235, 249, 14, 239, 107, 49, 192, 214, 31, 181, 199, 106, 157, 184,
    84, 204, 176, 115, 121, 50, 45, 127, 4, 150, 254, 138, 236, 205, 93, 222, 114, 67, 29, 24, 72, 243, 141, 128, 195,
    78, 66, 215, 61, 156, 180,
];

/// Base 3D simplex gradients (`grad3u` of Stefan Gustavson's public-domain rotating simplex noise).
const BASE_GRADIENTS: [[f64; 3]; 16] = [
    [1.0, 0.0, 1.0],
    [0.0, 1.0, 1.0],
    [-1.0, 0.0, 1.0],
    [0.0, -1.0, 1.0],
    [1.0, 0.0, -1.0],
    [0.0, 1.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, -1.0, -1.0],
    [CORNER_AXIS, CORNER_AXIS, CORNER_AXIS],
    [-CORNER_AXIS, CORNER_AXIS, -CORNER_AXIS],
    [-CORNER_AXIS, -CORNER_AXIS, CORNER_AXIS],
    [CORNER_AXIS, -CORNER_AXIS, -CORNER_AXIS],
    [-CORNER_AXIS, CORNER_AXIS, CORNER_AXIS],
    [CORNER_AXIS, -CORNER_AXIS, CORNER_AXIS],
    [CORNER_AXIS, -CORNER_AXIS, -CORNER_AXIS],
    [-CORNER_AXIS, CORNER_AXIS, -CORNER_AXIS],
];

/// Orthogonal partner gradients (`grad3v`) that turn each base gradient as angle advances.
const TURN_GRADIENTS: [[f64; 3]; 16] = [
    [-CORNER_AXIS, CORNER_AXIS, CORNER_AXIS],
    [-CORNER_AXIS, -CORNER_AXIS, CORNER_AXIS],
    [CORNER_AXIS, -CORNER_AXIS, CORNER_AXIS],
    [CORNER_AXIS, CORNER_AXIS, CORNER_AXIS],
    [-CORNER_AXIS, -CORNER_AXIS, -CORNER_AXIS],
    [CORNER_AXIS, -CORNER_AXIS, -CORNER_AXIS],
    [CORNER_AXIS, CORNER_AXIS, -CORNER_AXIS],
    [-CORNER_AXIS, CORNER_AXIS, -CORNER_AXIS],
    [1.0, -1.0, 0.0],
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
];

/// Returns the 3D noise force vector at `point` (metres) for `smoothness` and rotation `angle`.
pub(crate) fn rotating_simplex_force(point: [f64; 3], smoothness: f64, angle: f64) -> [f64; 3] {
    if !point.into_iter().all(f64::is_finite) {
        return [0.0; 3];
    }
    let angle = if angle.is_finite() { angle } else { 0.0 };
    let frequency = frequency_for_smoothness(smoothness);
    let x = point[0] * frequency;
    let y = point[1] * frequency;
    let z = point[2] * frequency;
    if !(x.is_finite() && y.is_finite() && z.is_finite()) {
        return [0.0; 3];
    }

    let skew = (x + y + z) * SKEW_FACTOR;
    let (skew_x, skew_y, skew_z) = (x + skew, y + skew, z + skew);
    let (floor_x, floor_y, floor_z) = (skew_x.floor(), skew_y.floor(), skew_z.floor());
    let (fraction_x, fraction_y, fraction_z) = (skew_x - floor_x, skew_y - floor_y, skew_z - floor_z);
    let unskew = (fraction_x + fraction_y + fraction_z) * UNSKEW_FACTOR;
    let (origin_x, origin_y, origin_z) = (fraction_x - unskew, fraction_y - unskew, fraction_z - unskew);

    let cell_x = wrapped_cell(floor_x);
    let cell_y = wrapped_cell(floor_y);
    let cell_z = wrapped_cell(floor_z);
    let corners = simplex_corners(origin_x, origin_y, origin_z);
    let (sin_turn, cos_turn) = angle.sin_cos();

    let mut value = 0.0;
    let mut slope = [0.0; 3];
    for (index, (step_x, step_y, step_z)) in corners.into_iter().enumerate() {
        let shift = index as f64 * UNSKEW_FACTOR;
        let offset = [
            origin_x - step_x as f64 + shift,
            origin_y - step_y as f64 + shift,
            origin_z - step_z as f64 + shift,
        ];
        let gradient = rotated_gradient(
            gradient_index(cell_x + step_x, cell_y + step_y, cell_z + step_z),
            cos_turn,
            sin_turn,
        );
        let (part_value, part_slope) = corner_contribution(offset, gradient);
        value += part_value;
        slope[0] += part_slope[0];
        slope[1] += part_slope[1];
        slope[2] += part_slope[2];
    }

    let scaled = FORCE_SCALE * value;
    [scaled * slope[0], scaled * slope[1], scaled * slope[2]]
}

/// Returns the 2D noise force vector for SpriteKit and UIKit fields, shifting along `(1, 1, 1)` by `phase`.
pub(crate) fn plane_swirl_at(offset_x: f64, offset_y: f64, smoothness: f64, phase: f64) -> (f64, f64) {
    if !(offset_x.is_finite() && offset_y.is_finite()) {
        return (0.0, 0.0);
    }
    let phase = if phase.is_finite() { phase } else { 0.0 };
    let force = rotating_simplex_force([offset_x + phase, offset_y + phase, phase], smoothness, phase);
    (force[0], force[1])
}

/// Converts smoothness (clamped only at `0.0`) to simplex units per metre.
fn frequency_for_smoothness(smoothness: f64) -> f64 {
    let clamped = if smoothness.is_finite() {
        smoothness.max(0.0)
    } else {
        0.0
    };
    (SMOOTHNESS_BASE - SMOOTHNESS_SPAN * clamped) / (1.0 + SMOOTHNESS_SPAN * clamped)
}

/// Wraps an integer-valued float cell coordinate into `0..256` without integer overflow.
fn wrapped_cell(coordinate: f64) -> usize {
    (coordinate.rem_euclid(PERMUTATION_PERIOD) as usize) & PERMUTATION_MASK
}

/// Orders the four simplex corner offsets for a point inside the unit cube.
fn simplex_corners(x: f64, y: f64, z: f64) -> [(usize, usize, usize); 4] {
    let (first, second) = if x >= y {
        if y >= z {
            ((1, 0, 0), (1, 1, 0))
        } else if x >= z {
            ((1, 0, 0), (1, 0, 1))
        } else {
            ((0, 0, 1), (1, 0, 1))
        }
    } else if y < z {
        ((0, 0, 1), (0, 1, 1))
    } else if x < z {
        ((0, 1, 0), (0, 1, 1))
    } else {
        ((0, 1, 0), (1, 1, 0))
    };
    [(0, 0, 0), first, second, (1, 1, 1)]
}

/// Hashes a wrapped 3D simplex corner to an index in `0..16`.
fn gradient_index(cell_x: usize, cell_y: usize, cell_z: usize) -> usize {
    let hash_z = usize::from(PERMUTATION[cell_z & PERMUTATION_MASK]);
    let hash_y = usize::from(PERMUTATION[(cell_y + hash_z) & PERMUTATION_MASK]);
    usize::from(PERMUTATION[(cell_x + hash_y) & PERMUTATION_MASK]) & GRADIENT_MASK
}

/// Rotates a corner's base gradient toward its orthogonal partner by `(cos_turn, sin_turn)`.
fn rotated_gradient(index: usize, cos_turn: f64, sin_turn: f64) -> [f64; 3] {
    let base = BASE_GRADIENTS[index];
    let turn = TURN_GRADIENTS[index];
    [
        base[0] * cos_turn + turn[0] * sin_turn,
        base[1] * cos_turn + turn[1] * sin_turn,
        base[2] * cos_turn + turn[2] * sin_turn,
    ]
}

/// Computes one simplex corner's value and 3D gradient slopes.
fn corner_contribution(offset: [f64; 3], gradient: [f64; 3]) -> (f64, [f64; 3]) {
    let falloff = FALLOFF_RADIUS_SQUARED - offset[0] * offset[0] - offset[1] * offset[1] - offset[2] * offset[2];
    if falloff <= 0.0 {
        return (0.0, [0.0; 3]);
    }
    let falloff_squared = falloff * falloff;
    let falloff_cubed = falloff_squared * falloff;
    let falloff_fourth = falloff_squared * falloff_squared;
    let projection = gradient[0] * offset[0] + gradient[1] * offset[1] + gradient[2] * offset[2];
    let radial_slope = KERNEL_SLOPE_FACTOR * falloff_cubed * projection;
    (
        falloff_fourth * projection,
        [
            radial_slope * offset[0] + falloff_fourth * gradient[0],
            radial_slope * offset[1] + falloff_fourth * gradient[1],
            radial_slope * offset[2] + falloff_fourth * gradient[2],
        ],
    )
}
