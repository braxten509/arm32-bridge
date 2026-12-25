//! Colors and fonts of the Mac, as Apple's editors put them into scene files, read as the iPhone's.
//!
//! Used by `super::register`. Uses `super::{saved_entries, unarchiver}` and `crate::apple::graphics::drawing` and
//! `crate::apple::screens::controls`.
//!
//! Main parts, in order: `register`, the makers, and the older scale of the Mac.

use super::saved_classes::make_saved;
use super::saved_entries::Saved;
use crate::apple::graphics::drawing::make_color;
use crate::apple::screens::controls;
use crate::apple_objects::runtime::Id;

/// How `NSColorSpace` calls the kinds of numbers: the Mac's older scale in colors and in grays, and a named color.
const OLDER_COLORS: i64 = 1;
const OLDER_GRAYS: i64 = 3;
const NAMED: i64 = 6;

pub(super) fn register() {
    make_saved(&["NSColor"], read_color);
    make_saved(&["NSFont"], read_font);
}

fn read_font(coder: Id) -> Id {
    const USUAL_SIZE: f64 = 12.0;
    let saved = Saved::of(coder);
    controls::font(
        &saved.text("NSName").unwrap_or_default(),
        saved.real("NSSize", USUAL_SIZE),
    )
}

fn read_color(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let space = saved.whole("NSColorSpace", 0);
    if space == NAMED {
        // The named color comes with the one that stands for it.
        return saved.object("NSColor");
    }
    let numbers = |entry| numbers_in(&saved.bytes(entry).unwrap_or_default());
    // The numbers of the color's own space are the ones UIKit takes; the others are in a scale the file names.
    let own = numbers("NSComponents");
    let parts = match own.is_empty() {
        false => own,
        true => {
            let mut parts = [numbers("NSRGB"), numbers("NSWhite")].concat();
            match parts[..] {
                [red, green, blue, ..] if space == OLDER_COLORS => {
                    parts[..3].copy_from_slice(&from_older_colors([red, green, blue]));
                }
                [white, ..] if space == OLDER_GRAYS => parts[0] = to_screen_scale(older_light(white)),
                _ => {}
            }
            parts
        }
    };
    make_color(match parts[..] {
        [red, green, blue, alpha, ..] => [red, green, blue, alpha],
        [red, green, blue] => [red, green, blue, 1.0],
        [white, alpha] => [white, white, white, alpha],
        [white] => [white, white, white, 1.0],
        [] => [0.0, 0.0, 0.0, 1.0],
    })
}

/// Numbers written as text with spaces between them.
fn numbers_in(bytes: &[u8]) -> Vec<f64> {
    String::from_utf8_lossy(bytes)
        .split(|letter: char| letter.is_whitespace() || letter == '\0')
        .filter_map(|part| part.parse().ok())
        .collect()
}

/// How much of the older red, green and blue is in each of the iPhone's.
///
/// Worked out from 23 sample colors that files hold in both ways; 22 others then come out the same to 0.0003.
const OLDER_MIX: [[f64; 3]; 3] = [
    [1.0252, -0.0266, 0.0013],
    [0.0195, 0.9480, 0.0326],
    [-0.0017, -0.0015, 1.0032],
];

/// The light of a part of a color in the Mac's older scale.
fn older_light(part: f64) -> f64 {
    part.max(0.0).powf(1.8)
}

fn from_older_colors(parts: [f64; 3]) -> [f64; 3] {
    let light = parts.map(older_light);
    OLDER_MIX.map(|mix| to_screen_scale(mix.iter().zip(light).map(|(share, light)| share * light).sum()))
}

/// An amount of light in the scale of the iPhone's colors.
pub(crate) fn to_screen_scale(light: f64) -> f64 {
    let light = light.clamp(0.0, 1.0);
    match light <= 0.003_130_8 {
        true => light * 12.92,
        false => 1.055 * light.powf(1.0 / 2.4) - 0.055,
    }
}
