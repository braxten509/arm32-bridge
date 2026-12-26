//! The warmth of light: what `CITemperatureAndTint` does to colors.
//!
//! Used by `super::more_filters`. Uses `super::kernels`. All from public formulas: Kim's curve for the color of a glowing
//! body, the tint of the DNG standard, and Bradford's way of seeing by another light. Apple's results are the same.
//!
//! Main parts, in order: the matrices, the color of light, and `warmer`.

use super::kernels::Kernel;

type Matrix = [[f64; 3]; 3];

/// From linear sRGB to CIE XYZ, and back.
const TO_XYZ: Matrix = [
    [0.4124, 0.3576, 0.1805],
    [0.2126, 0.7152, 0.0722],
    [0.0193, 0.1192, 0.9505],
];
const FROM_XYZ: Matrix = [
    [3.2406, -1.5372, -0.4986],
    [-0.9689, 1.8758, 0.0415],
    [0.0557, -0.2040, 1.0570],
];
/// From CIE XYZ to Bradford's sharpened eye, and back.
const TO_EYE: Matrix = [
    [0.8951, 0.2664, -0.1614],
    [-0.7502, 1.7135, 0.0367],
    [0.0389, -0.0685, 1.0296],
];
const FROM_EYE: Matrix = [
    [0.9869929, -0.1470543, 0.1599627],
    [0.4323053, 0.5183603, 0.0492912],
    [-0.0085287, 0.0400428, 0.9684867],
];
/// How much of the plane of colors one step of tint is.
const TINT: f64 = 1.0 / 3000.0;

fn product(one: &Matrix, other: &Matrix) -> Matrix {
    std::array::from_fn(|row| {
        std::array::from_fn(|column| (0..3).map(|step| one[row][step] * other[step][column]).sum())
    })
}

/// Where a glowing body of this temperature lies in the plane of colors (CIE 1960 u and v).
fn glowing(kelvin: f64) -> (f64, f64) {
    let part = 1000.0 / kelvin.clamp(1667.0, 25000.0);
    let powers =
        |[cube, square, plain, one]: [f64; 4], value: f64| ((cube * value + square) * value + plain) * value + one;
    let (x, curve) = if part >= 0.25 {
        let curve = [-0.954_947_6, -1.374_185_93, 2.091_370_15, -0.167_488_67];
        (powers([-0.266_123_9, -0.234_358_9, 0.877_695_6, 0.179_91], part), curve)
    } else {
        let curve = [3.081_758, -5.873_386_7, 3.751_129_97, -0.370_014_83];
        (powers([-3.025_846_9, 2.107_037_9, 0.222_634_7, 0.240_39], part), curve)
    };
    let y = powers(curve, x);
    let depth = 12.0 * y - 2.0 * x + 3.0;
    (4.0 * x / depth, 6.0 * y / depth)
}

/// Light of a temperature and a tint, as Bradford's eye sees it.
fn seen((kelvin, tint): (f64, f64)) -> [f64; 3] {
    let color = glowing(kelvin);
    let next = glowing(kelvin * 1.001);
    let way = (next.0 - color.0, next.1 - color.1);
    let long = way.0.hypot(way.1).max(1.0e-12);
    // Tint goes straight away from the curve.
    let tinted = (
        color.0 + way.1 / long * tint * TINT,
        color.1 - way.0 / long * tint * TINT,
    );
    let depth = 2.0 * tinted.0 - 8.0 * tinted.1 + 4.0;
    let (x, y) = (3.0 * tinted.0 / depth, 2.0 * tinted.1 / depth);
    let light = [x / y, 1.0, (1.0 - x - y) / y];
    TO_EYE.map(|row| row.iter().zip(light).map(|(share, part)| share * part).sum())
}

/// The change from light of one temperature and tint to another.
pub(super) fn warmer(from: (f64, f64), to: (f64, f64)) -> Kernel {
    let (old, new) = (seen(from), seen(to));
    let mut change = [[0.0; 3]; 3];
    for part in 0..3 {
        change[part][part] = new[part] / old[part];
    }
    let eye = product(&FROM_EYE, &product(&change, &TO_EYE));
    let whole = product(&FROM_XYZ, &product(&eye, &TO_XYZ));
    let mut rows = [[0.0; 4]; 5];
    for (row, from) in rows.iter_mut().zip(whole) {
        for (share, value) in row.iter_mut().zip(from) {
            *share = value as f32;
        }
    }
    rows[3][3] = 1.0;
    Kernel::Matrix(rows)
}
