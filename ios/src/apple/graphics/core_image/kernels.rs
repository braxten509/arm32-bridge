//! The per-pixel math of Core Image's color filters and compositing modes.
//!
//! Used by `super::recipe` to render and by `super::filter_list` to describe filters. Uses
//! `super::raster` for the sRGB transfer functions. Values are in the context's working space.
//!
//! Main parts, in order: luminance weights, `Kernel` (one input) with its `apply`, and `Blend`
//! (two inputs) with its `mix`.

use std::sync::Arc;

use super::looks::{whole_color, Taken};
use super::raster::{to_encoded, to_linear};
use crate::apple::graphics::drawing::Space;

/// Rec. 709 luminance weights.
const LUMINANCE: [f32; 3] = [0.2125, 0.7154, 0.0721];
/// Per-channel tone powers for `CISepiaTone`.
const SEPIA_POWERS: [f32; 3] = [0.783, 1.103, 2.02];

/// A color filter: changes each pixel on its own.
pub(super) enum Kernel {
    Controls {
        saturation: f32,
        brightness: f32,
        contrast: f32,
    },
    Exposure(f32),
    Gamma(f32),
    Hue(f32),
    /// Red, green, blue and alpha rows of the matrix, then the bias.
    Matrix([[f32; 4]; 5]),
    Invert,
    Monochrome {
        color: [f32; 3],
        intensity: f32,
    },
    Sepia(f32),
    FalseColor([f32; 4], [f32; 4]),
    Clamp([f32; 4], [f32; 4]),
    Posterize(f32),
    MaskToAlpha,
    MaximumComponent,
    MinimumComponent,
    Encode,
    Decode,
    Cube {
        side: usize,
        /// `side` cubed premultiplied RGBA entries, red changing fastest.
        table: Arc<Vec<f32>>,
        /// Color space the cube is indexed in, or `None` for the context's working space.
        space: Option<Space>,
        /// Whether values outside `0..=1` extrapolate linearly instead of clamping.
        extrapolate: bool,
    },
}

/// Converts a straight working-space RGB triple into `space`'s coordinates.
pub(super) fn working_to_space(color: [f32; 3], linear: bool, space: Space) -> [f32; 3] {
    let srgb = if linear { color.map(to_encoded) } else { color };
    match space {
        Space::Rgb | Space::None | Space::Indexed(_) => srgb,
        Space::Gray => {
            let luma = srgb[0] * LUMINANCE[0] + srgb[1] * LUMINANCE[1] + srgb[2] * LUMINANCE[2];
            [luma; 3]
        }
        Space::Managed(model) => {
            let encoded = model.encode_srgb(srgb.map(f64::from));
            if model.components() == 1 {
                [encoded[0] as f32; 3]
            } else {
                [encoded[0] as f32, encoded[1] as f32, encoded[2] as f32]
            }
        }
    }
}

/// Converts a straight RGB triple in `space` back into the working space.
pub(super) fn space_to_working(color: [f32; 3], linear: bool, space: Space) -> [f32; 3] {
    let srgb = match space {
        Space::Rgb | Space::None | Space::Indexed(_) | Space::Gray => color,
        Space::Managed(model) => {
            let decoded = model.to_srgb(&color.map(f64::from));
            [decoded[0] as f32, decoded[1] as f32, decoded[2] as f32]
        }
    };
    if linear {
        srgb.map(to_linear)
    } else {
        srgb
    }
}

impl Kernel {
    /// The filtered premultiplied pixel.
    pub(super) fn apply(&self, pixel: [f32; 4], linear: bool) -> [f32; 4] {
        let alpha = pixel[3];
        let straight = if alpha > 0.0 {
            [pixel[0] / alpha, pixel[1] / alpha, pixel[2] / alpha]
        } else {
            [0.0; 3]
        };
        let [red, green, blue] = straight;
        let luma = red * LUMINANCE[0] + green * LUMINANCE[1] + blue * LUMINANCE[2];
        let (color, alpha) = match self {
            Kernel::Controls {
                saturation,
                brightness,
                contrast,
            } => (
                straight.map(|channel| (luma + (channel - luma) * saturation + brightness - 0.5) * contrast + 0.5),
                alpha,
            ),
            Kernel::Exposure(stops) => (straight.map(|channel| channel * 2f32.powf(*stops)), alpha),
            Kernel::Gamma(power) => (straight.map(|channel| channel.max(0.0).powf(*power)), alpha),
            Kernel::Hue(angle) => (turn_hue(straight, *angle), alpha),
            Kernel::Matrix(rows) => {
                let all = [red, green, blue, alpha];
                let product: [f32; 4] = std::array::from_fn(|row| {
                    rows[row]
                        .iter()
                        .zip(all)
                        .map(|(weight, value)| weight * value)
                        .sum::<f32>()
                        + rows[4][row]
                });
                ([product[0], product[1], product[2]], product[3])
            }
            Kernel::Invert => (straight.map(|channel| 1.0 - channel), alpha),
            Kernel::Monochrome { color, intensity } => {
                let tinted = color.map(|channel| overlay(channel, luma));
                (
                    std::array::from_fn(|i| straight[i] + (tinted[i] - straight[i]) * intensity),
                    alpha,
                )
            }
            Kernel::Sepia(intensity) => (
                std::array::from_fn(|i| {
                    let brown = luma.max(0.0).powf(SEPIA_POWERS[i]);
                    straight[i] + (brown - straight[i]) * intensity
                }),
                alpha,
            ),
            Kernel::FalseColor(dark, light) => (
                std::array::from_fn(|i| dark[i] + (light[i] - dark[i]) * luma),
                alpha * (dark[3] + (light[3] - dark[3]) * luma),
            ),
            Kernel::Clamp(low, high) => (
                std::array::from_fn(|i| straight[i].max(low[i]).min(high[i])),
                alpha.max(low[3]).min(high[3]),
            ),
            Kernel::Posterize(levels) => {
                let steps = (levels - 1.0).max(1.0);
                (straight.map(|channel| (channel * steps).round() / steps), alpha)
            }
            Kernel::MaskToAlpha => ([1.0; 3], green * alpha),
            Kernel::MaximumComponent => ([red.max(green).max(blue); 3], alpha),
            Kernel::MinimumComponent => ([red.min(green).min(blue); 3], alpha),
            Kernel::Encode => (straight.map(to_encoded), alpha),
            Kernel::Decode => (straight.map(to_linear), alpha),
            Kernel::Cube {
                side,
                table,
                space,
                extrapolate,
            } => {
                let at = match space {
                    Some(target_space) => working_to_space(straight, linear, *target_space),
                    None => straight,
                };
                let found = cube_entry(table, *side, at, *extrapolate);
                let found_alpha = found[3].clamp(0.0, 1.0);
                let mut color = [found[0], found[1], found[2]];
                if found_alpha > 0.0 {
                    color = color.map(|channel| channel / found_alpha);
                }
                if let Some(target_space) = space {
                    color = space_to_working(color, linear, *target_space);
                }
                let out_alpha = (alpha * found_alpha).clamp(0.0, 1.0);
                if *extrapolate {
                    return [
                        color[0] * out_alpha,
                        color[1] * out_alpha,
                        color[2] * out_alpha,
                        out_alpha,
                    ];
                }
                (color, out_alpha)
            }
        };
        let alpha = alpha.clamp(0.0, 1.0);
        [
            color[0].clamp(0.0, 1.0) * alpha,
            color[1].clamp(0.0, 1.0) * alpha,
            color[2].clamp(0.0, 1.0) * alpha,
            alpha,
        ]
    }
}

/// How a front image is put over a back image.
#[derive(Clone, Copy)]
pub(super) enum Blend {
    SourceOver,
    SourceAtop,
    SourceIn,
    SourceOut,
    MultiplyParts,
    Addition,
    Maximum,
    Minimum,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    Difference,
    ColorBurn,
    ColorDodge,
    SoftLight,
    HardLight,
    Exclusion,
    LinearDodge,
    LinearBurn,
    PinLight,
    Subtract,
    Divide,
    LinearLight,
    VividLight,
    /// A property of the front color as a whole.
    Whole(Taken),
}

impl Blend {
    /// Composites premultiplied `front` with premultiplied `back`.
    pub(super) fn mix(self, front: [f32; 4], back: [f32; 4]) -> [f32; 4] {
        let (front_alpha, back_alpha) = (front[3], back[3]);
        let each = |pair: &dyn Fn(f32, f32) -> f32| -> [f32; 4] { std::array::from_fn(|i| pair(front[i], back[i])) };
        // The blend modes: each side shows where the other is not, the formula where both are.
        let blended = |formula: &dyn Fn(f32, f32) -> f32| -> [f32; 4] {
            let mut out: [f32; 4] = std::array::from_fn(|i| {
                let source = if front_alpha > 0.0 { front[i] / front_alpha } else { 0.0 };
                let below = if back_alpha > 0.0 { back[i] / back_alpha } else { 0.0 };
                (1.0 - back_alpha) * front[i]
                    + (1.0 - front_alpha) * back[i]
                    + front_alpha * back_alpha * formula(source, below)
            });
            out[3] = front_alpha + back_alpha - front_alpha * back_alpha;
            out
        };
        match self {
            Blend::SourceOver => each(&|source, below| source + below * (1.0 - front_alpha)),
            Blend::SourceAtop => each(&|source, below| source * back_alpha + below * (1.0 - front_alpha)),
            Blend::SourceIn => each(&|source, _| source * back_alpha),
            Blend::SourceOut => each(&|source, _| source * (1.0 - back_alpha)),
            Blend::MultiplyParts => each(&|source, below| source * below),
            Blend::Addition => each(&|source, below| (source + below).min(1.0)),
            Blend::Maximum => each(&f32::max),
            Blend::Minimum => each(&f32::min),
            Blend::Multiply => blended(&|source, below| source * below),
            Blend::Screen => blended(&|source, below| source + below - source * below),
            Blend::Overlay => blended(&overlay),
            Blend::Darken => blended(&f32::min),
            Blend::Lighten => blended(&f32::max),
            Blend::Difference => blended(&|source, below| (source - below).abs()),
            Blend::ColorBurn => blended(&burn),
            Blend::ColorDodge => blended(&dodge),
            Blend::SoftLight => blended(&soft_light),
            Blend::HardLight => blended(&|source, below| overlay(below, source)),
            Blend::Exclusion => blended(&|source, below| source + below - 2.0 * source * below),
            Blend::LinearDodge => blended(&|source, below| (source + below).min(1.0)),
            Blend::LinearBurn => blended(&|source, below| (source + below - 1.0).max(0.0)),
            Blend::PinLight => blended(&|source, below| {
                if source <= 0.5 {
                    below.min(2.0 * source)
                } else {
                    below.max(2.0 * source - 1.0)
                }
            }),
            Blend::Subtract => blended(&|source, below| (below - source).max(0.0)),
            Blend::Divide => blended(&|source, below| (below / source.max(1.0e-6)).min(1.0)),
            Blend::LinearLight => blended(&|source, below| (below + 2.0 * source - 1.0).clamp(0.0, 1.0)),
            Blend::VividLight => blended(&|source, below| {
                if source <= 0.5 {
                    burn(2.0 * source, below)
                } else {
                    dodge(2.0 * source - 1.0, below)
                }
            }),
            Blend::Whole(taken) => {
                let straight = |pixel: [f32; 4]| {
                    let alpha = if pixel[3] > 0.0 { pixel[3] } else { 1.0 };
                    [pixel[0] / alpha, pixel[1] / alpha, pixel[2] / alpha]
                };
                let color = whole_color(taken, straight(front), straight(back));
                let alpha = front_alpha + back_alpha - front_alpha * back_alpha;
                std::array::from_fn(|i| {
                    if i == 3 {
                        return alpha;
                    }
                    (1.0 - back_alpha) * front[i]
                        + (1.0 - front_alpha) * back[i]
                        + front_alpha * back_alpha * color[i].clamp(0.0, 1.0)
                })
            }
        }
    }
}

/// Overlay of `source` on `below`: multiply in the dark half, screen in the light half.
fn overlay(source: f32, below: f32) -> f32 {
    if below <= 0.5 {
        2.0 * source * below
    } else {
        1.0 - 2.0 * (1.0 - source) * (1.0 - below)
    }
}

/// Darkens `below` the more, the darker `source` is.
fn burn(source: f32, below: f32) -> f32 {
    if below >= 1.0 {
        1.0
    } else if source <= 0.0 {
        0.0
    } else {
        1.0 - ((1.0 - below) / source).min(1.0)
    }
}

/// Lightens `below` the more, the lighter `source` is.
fn dodge(source: f32, below: f32) -> f32 {
    if below <= 0.0 {
        0.0
    } else if source >= 1.0 {
        1.0
    } else {
        (below / (1.0 - source)).min(1.0)
    }
}

/// The PDF standard's soft light.
fn soft_light(source: f32, below: f32) -> f32 {
    if source <= 0.5 {
        return below - (1.0 - 2.0 * source) * below * (1.0 - below);
    }
    let lifted = if below <= 0.25 {
        ((16.0 * below - 12.0) * below + 4.0) * below
    } else {
        below.sqrt()
    };
    below + (2.0 * source - 1.0) * (lifted - below)
}

/// Rotates hue around the gray axis, keeping luminance.
fn turn_hue([red, green, blue]: [f32; 3], angle: f32) -> [f32; 3] {
    let (sine, cosine) = angle.sin_cos();
    let rows = [
        [
            0.213 + cosine * 0.787 - sine * 0.213,
            0.715 - cosine * 0.715 - sine * 0.715,
            0.072 - cosine * 0.072 + sine * 0.928,
        ],
        [
            0.213 - cosine * 0.213 + sine * 0.143,
            0.715 + cosine * 0.285 + sine * 0.140,
            0.072 - cosine * 0.072 - sine * 0.283,
        ],
        [
            0.213 - cosine * 0.213 - sine * 0.787,
            0.715 - cosine * 0.715 + sine * 0.715,
            0.072 + cosine * 0.928 + sine * 0.072,
        ],
    ];
    rows.map(|row| row[0] * red + row[1] * green + row[2] * blue)
}

/// The color cube's RGBA value for a color, interpolated (or extrapolated) from its eight neighbours.
fn cube_entry(table: &[f32], side: usize, color: [f32; 3], extrapolate: bool) -> [f32; 4] {
    let max_cell = (side - 2) as isize;
    let position = color.map(|channel| {
        let clamped = if extrapolate { channel } else { channel.clamp(0.0, 1.0) };
        clamped * (side - 1) as f32
    });
    let low = position.map(|at| (at.floor() as isize).clamp(0, max_cell) as usize);
    let part: [f32; 3] = std::array::from_fn(|i| position[i] - low[i] as f32);
    let mut out = [0.0; 4];
    for corner in 0..8 {
        let step: [usize; 3] = std::array::from_fn(|i| (corner >> i) & 1);
        let weight: f32 = (0..3)
            .map(|i| if step[i] == 1 { part[i] } else { 1.0 - part[i] })
            .product();
        let index = (((low[2] + step[2]) * side + low[1] + step[1]) * side + low[0] + step[0]) * 4;
        for (sum, value) in out.iter_mut().zip(&table[index..index + 4]) {
            *sum += value * weight;
        }
    }
    out
}
