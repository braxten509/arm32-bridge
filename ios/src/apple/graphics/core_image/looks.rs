//! Core Image color filters whose numbers were fitted to Apple's results, and whole-color blends.
//!
//! These are the photo looks, curves, vibrance, light and shadow.
//!
//! Used by `super::more_filters` and `super::kernels`. Uses `super::{effect, raster, recipe}`.
//! The photo looks are close, not exact: each is a curved mix of red, green and blue.
//!
//! Main parts, in order: the looks' numbers, `Recolor` with its `apply`, `Recolored`, the
//! spline of a tone curve, and `whole_color` blends.

use std::sync::Arc;

use super::effect::{painted, Effect};
use super::raster::{to_encoded, to_linear, Area, Raster};
use super::recipe::Recipe;
use crate::apple::graphics::geometry::Rect;

/// For red, green and blue: a constant, then the shares of red, green, blue, their squares,
/// red x green, red x blue and green x blue.
type Look = [[f32; 10]; 3];

const MONO: Look = [
    [-0.012, 0.269, 0.677, 0.076, 0.238, 0.287, 0.148, -0.417, -0.052, -0.187],
    [-0.012, 0.269, 0.677, 0.076, 0.238, 0.287, 0.148, -0.417, -0.052, -0.187],
    [-0.012, 0.269, 0.677, 0.076, 0.238, 0.287, 0.148, -0.417, -0.052, -0.187],
];
const NOIR: Look = [
    [-0.043, 0.426, 0.011, 0.279, 0.087, 0.048, -0.626, 0.098, 0.626, 0.159],
    [-0.043, 0.426, 0.011, 0.279, 0.087, 0.048, -0.626, 0.098, 0.626, 0.159],
    [-0.043, 0.426, 0.011, 0.279, 0.087, 0.048, -0.626, 0.098, 0.626, 0.159],
];
const CHROME: Look = [
    [-0.079, 1.451, -0.22, 0.298, 0.168, 0.564, 0.144, -0.855, -0.602, 0.08],
    [
        -0.092, 0.017, 1.522, -0.006, 0.127, -0.414, 0.263, -0.147, 0.032, -0.271,
    ],
    [
        -0.073, -0.12, -0.025, 1.689, -0.07, 0.563, -0.363, -0.002, 0.212, -0.818,
    ],
];
const FADE: Look = [
    [-0.139, 0.895, 0.793, -0.145, 0.162, 0.224, -0.033, -0.958, 0.16, 0.06],
    [-0.076, 0.002, 1.151, 0.168, 0.022, -0.18, 0.016, -0.001, -0.015, -0.096],
    [-0.112, 0.051, 0.67, 0.723, 0.042, 0.088, 0.053, -0.05, -0.035, -0.436],
];
const INSTANT: Look = [
    [
        0.055, 0.826, 0.623, 0.241, -0.042, 0.019, -0.029, -0.508, -0.126, -0.135,
    ],
    [0.07, 0.15, 0.88, 0.23, 0.094, -0.03, -0.042, -0.21, -0.003, -0.182],
    [0.218, 0.127, 0.0, 0.729, -0.031, 0.388, -0.198, 0.008, -0.044, -0.23],
];
const PROCESS: Look = [
    [-0.65, 1.668, 0.293, 0.235, 0.354, 0.719, 0.13, -1.214, -0.341, -0.072],
    [0.005, 0.134, 1.07, 0.016, 0.071, 0.057, 0.068, -0.295, -0.025, -0.098],
    [0.153, 0.056, 0.176, 0.678, 0.037, 0.088, 0.068, -0.021, -0.1, -0.316],
];
const TRANSFER: Look = [
    [-0.074, 1.478, 0.082, 0.116, -0.501, 0.039, 0.02, -0.046, -0.061, -0.054],
    [
        -0.002, 0.057, 1.097, 0.074, -0.004, -0.263, 0.094, 0.115, -0.011, -0.182,
    ],
    [-0.009, 0.18, 0.034, 0.758, -0.145, -0.004, -0.068, 0.058, 0.185, -0.065],
];
/// Gray of the tonal look: at these brightnesses it shows those.
const TONAL: [(f32, f32); 10] = [
    (0.0, 0.094),
    (0.078, 0.165),
    (0.188, 0.278),
    (0.314, 0.412),
    (0.439, 0.549),
    (0.565, 0.671),
    (0.69, 0.769),
    (0.816, 0.851),
    (0.91, 0.894),
    (1.0, 0.922),
];
/// How bright red, green and blue look, for the tonal look and the whole-color blends.
const BRIGHTNESS: [f32; 3] = [0.3, 0.59, 0.11];

/// A color filter that changes each pixel on its own, by fitted numbers.
pub(super) enum Recolor {
    Photo(&'static Look),
    Tonal,
    Vibrance(f32),
    /// Heights of a curve at five even steps, with its bends there.
    Curve {
        heights: [f32; 5],
        bends: [f32; 5],
    },
    /// Four numbers per part: a constant and the shares of its powers.
    Powers([[f32; 4]; 4]),
    /// Per part: shares of red, green, blue, their squares, the three products, a constant.
    Crossed([[f32; 10]; 3]),
    AtLeast(f32),
    /// How much is added to the dark, and how much of the light is kept.
    ShadowAndLight {
        shadow: f32,
        light: f32,
    },
}

/// The photo look a filter's name ends in.
pub(super) fn photo_look(name: &str) -> Option<Recolor> {
    Some(match name {
        "Mono" => Recolor::Photo(&MONO),
        "Noir" => Recolor::Photo(&NOIR),
        "Tonal" => Recolor::Tonal,
        "Chrome" => Recolor::Photo(&CHROME),
        "Fade" => Recolor::Photo(&FADE),
        "Instant" => Recolor::Photo(&INSTANT),
        "Process" => Recolor::Photo(&PROCESS),
        "Transfer" => Recolor::Photo(&TRANSFER),
        _ => return None,
    })
}

fn weighed(weights: [f32; 3], color: [f32; 3]) -> f32 {
    weights.iter().zip(color).map(|(weight, part)| weight * part).sum()
}

fn most(color: [f32; 3]) -> f32 {
    color[0].max(color[1]).max(color[2])
}

fn least(color: [f32; 3]) -> f32 {
    color[0].min(color[1]).min(color[2])
}

/// The three parts, their squares and their products.
fn products([red, green, blue]: [f32; 3]) -> [f32; 9] {
    [
        red,
        green,
        blue,
        red * red,
        green * green,
        blue * blue,
        red * green,
        red * blue,
        green * blue,
    ]
}

impl Recolor {
    /// The new color; `linear` when the parts are light and not sRGB numbers.
    fn apply(&self, color: [f32; 3], linear: bool) -> [f32; 3] {
        // The photo looks and the like always work on sRGB numbers.
        let encoded = |change: &dyn Fn([f32; 3]) -> [f32; 3]| {
            if linear {
                change(color.map(to_encoded)).map(|part| to_linear(part.clamp(0.0, 1.0)))
            } else {
                change(color)
            }
        };
        match self {
            Recolor::Photo(look) => encoded(&|color| {
                let all = products(color);
                look.map(|row| row[0] + row[1..].iter().zip(all).map(|(share, part)| share * part).sum::<f32>())
            }),
            Recolor::Tonal => encoded(&|color| {
                let bright = weighed(BRIGHTNESS, color).clamp(0.0, 1.0);
                let after = TONAL
                    .partition_point(|(from, _)| *from < bright)
                    .clamp(1, TONAL.len() - 1);
                let (low, high) = (TONAL[after - 1], TONAL[after]);
                [low.1 + (high.1 - low.1) * (bright - low.0) / (high.0 - low.0); 3]
            }),
            Recolor::Vibrance(amount) => {
                let middle = color.iter().sum::<f32>() / 3.0;
                let high = most(color);
                let low = least(color);
                let share = if *amount < 0.0 {
                    1.0 + amount * 0.85
                } else {
                    // Strong saturation is left alone; moderate colors are boosted most.
                    let saturation = if high > 1e-6 { (high - low) / high } else { 1.0 };
                    let room = (1.0 - saturation).clamp(0.0, 1.0);
                    1.0 + (1.6 * amount - 0.55 * amount * amount) * room
                };
                color.map(|part| middle + (part - middle) * share)
            }
            Recolor::Curve { heights, bends } => {
                color.map(|part| to_linear(on_curve(heights, bends, to_encoded(part.clamp(0.0, 1.0))).clamp(0.0, 1.0)))
            }
            Recolor::Powers(rows) => std::array::from_fn(|i| powers(rows[i], color[i])),
            Recolor::Crossed(rows) => {
                let all = products(color);
                rows.map(|row| row.iter().zip(all).map(|(share, part)| share * part).sum::<f32>() + row[9])
            }
            Recolor::AtLeast(edge) => color.map(|part| f32::from(u8::from(part >= *edge))),
            Recolor::ShadowAndLight { shadow, light } => {
                let bright = most(color).clamp(0.0, 1.0);
                if bright <= 0.0 {
                    return color;
                }
                let lift = if *shadow > 0.0 { *shadow } else { shadow * 0.45 };
                let dark = 2.4 * lift * bright * (1.0 - bright).powi(2);
                let bent = (1.0 - light) * 0.35 * bright * bright * (1.0 - bright * 0.6);
                let share = ((bright + dark - bent) / bright).max(0.0);
                color.map(|part| part * share)
            }
        }
    }
}

fn powers(row: [f32; 4], part: f32) -> f32 {
    row[0] + part * (row[1] + part * (row[2] + part * row[3]))
}

/// A picture with every pixel's color changed.
pub(super) struct Recolored {
    pub(super) input: Arc<Recipe>,
    pub(super) how: Recolor,
}

impl Effect for Recolored {
    fn extent(&self) -> Rect {
        self.input.extent()
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let source = self.input.render(area, linear)?;
        painted(area, self.extent(), |x, y| {
            let [red, green, blue, alpha] = source.get(x, y);
            if alpha <= 0.0 {
                return [0.0; 4];
            }
            let own = [red / alpha, green / alpha, blue / alpha];
            let after = match &self.how {
                Recolor::Powers(rows) => powers(rows[3], alpha).clamp(0.0, 1.0),
                _ => alpha,
            };
            let color = self.how.apply(own, linear).map(|part| part.clamp(0.0, 1.0) * after);
            [color[0], color[1], color[2], after]
        })
    }
}

/// The smooth curve through five heights at 0, 1/4, 1/2, 3/4 and 1, straight at its ends.
pub(super) fn smooth_curve(heights: [f32; 5]) -> Recolor {
    // How much the curve bends at each point: the usual three equations, solved by hand.
    let jump = |i: usize| (heights[i - 1] - 2.0 * heights[i] + heights[i + 1]) * 96.0;
    let (first, second, third) = (jump(1), jump(2), jump(3));
    let middle = (4.0 * second - first - third) / 14.0;
    let bends = [0.0, (first - middle) / 4.0, middle, (third - middle) / 4.0, 0.0];
    Recolor::Curve { heights, bends }
}

fn on_curve(heights: &[f32; 5], bends: &[f32; 5], place: f32) -> f32 {
    let step = ((place * 4.0) as usize).min(3);
    let after = place * 4.0 - step as f32;
    let before = 1.0 - after;
    // The steps are a quarter wide, so a bend counts a sixteenth over six.
    let bent = |bend: f32, share: f32| bend * (share * share * share - share) / 96.0;
    heights[step] * before + heights[step + 1] * after + bent(bends[step], before) + bent(bends[step + 1], after)
}

/// Which of its three properties a blend takes from the front color.
#[derive(Clone, Copy)]
pub(super) enum Taken {
    Hue,
    Saturation,
    Color,
    Brightness,
}

/// Blends two whole colors after the formulas of the PDF standard.
pub(super) fn whole_color(taken: Taken, front: [f32; 3], back: [f32; 3]) -> [f32; 3] {
    let bright = |color| weighed(BRIGHTNESS, color);
    let strength = |color| most(color) - least(color);
    match taken {
        Taken::Hue => as_bright(as_strong(front, strength(back)), bright(back)),
        Taken::Saturation => as_bright(as_strong(back, strength(front)), bright(back)),
        Taken::Color => as_bright(front, bright(back)),
        Taken::Brightness => as_bright(back, bright(front)),
    }
}

fn as_strong(color: [f32; 3], strength: f32) -> [f32; 3] {
    let (low, high) = (least(color), most(color));
    if high <= low {
        return [0.0; 3];
    }
    color.map(|part| (part - low) * strength / (high - low))
}

fn as_bright(color: [f32; 3], bright: f32) -> [f32; 3] {
    let more = bright - weighed(BRIGHTNESS, color);
    let mut color = color.map(|part| part + more);
    let (low, high) = (least(color), most(color));
    if low < 0.0 {
        color = color.map(|part| bright + (part - bright) * bright / (bright - low));
    }
    if high > 1.0 {
        color = color.map(|part| bright + (part - bright) * (1.0 - bright) / (high - bright));
    }
    color
}
