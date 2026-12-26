//! What a color is called, such as "dark red orange": `AXNameFromColor`.
//!
//! Used by `super::register`.
//! Uses `graphics::drawing` for a color's parts. The words and their limits follow Apple's answers for many colors.
//!
//! Main parts, in order: the hues, `name_of_color`, and how a name is put together.

use crate::apple::core_data::string;
use crate::apple::graphics::drawing::color_rgba;
use crate::apple_objects::runtime::Id;

/// Where each hue's name begins, in degrees.
const HUES: [(f64, &str); 17] = [
    (0.0, "red"),
    (12.5, "red orange"),
    (22.5, "orange"),
    (37.5, "yellow orange"),
    (47.5, "yellow"),
    (62.5, "yellow green"),
    (77.5, "green"),
    (142.5, "blue green"),
    (167.5, "cyan"),
    (192.5, "cyan blue"),
    (217.5, "blue"),
    (242.5, "purple"),
    (287.5, "magenta"),
    (322.5, "magenta pink"),
    (332.5, "pink"),
    (342.5, "pink red"),
    (352.5, "red"),
];
/// Less color than this is a gray.
const GRAY_BELOW: f64 = 0.1;
const DARK_BELOW: f64 = 0.35;
const LIGHT_ABOVE: f64 = 0.85;
/// Orange is called brown below this.
const BROWN_BELOW: f64 = 0.54;
/// Full colors brighter than this are vibrant.
const VIBRANT_ABOVE: f64 = 0.705;
const FULL_COLOR: f64 = 0.9;
/// Closer than this to black or white has no shade.
const NEARLY: f64 = 0.02;

pub(super) extern "C" fn name_of_color(color: Id) -> Id {
    match color_rgba(color) {
        Some(parts) => string::hand_out(&name_of(parts)),
        None => 0,
    }
}

fn name_of([red, green, blue, opacity]: [f64; 4]) -> String {
    if opacity <= 0.0 {
        return "transparent".to_string();
    }
    let [red, green, blue] = [red, green, blue].map(|part| part.clamp(0.0, 1.0));
    let most = red.max(green).max(blue);
    let spread = most - red.min(green).min(blue);
    let brightness = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
    if most <= NEARLY {
        return "black".to_string();
    }
    let fullness = spread / most;
    if fullness < GRAY_BELOW {
        return gray(brightness).to_string();
    }
    let hue = 60.0
        * if most == red {
            ((green - blue) / spread).rem_euclid(6.0)
        } else if most == green {
            (blue - red) / spread + 2.0
        } else {
            (red - green) / spread + 4.0
        };
    let name = HUES
        .iter()
        .rev()
        .find(|(start, _)| hue >= *start)
        .map_or("red", |(_, name)| name);
    let name = match name {
        "orange" if brightness < BROWN_BELOW => "brown",
        name => name,
    };
    let mut words = Vec::new();
    if brightness < DARK_BELOW {
        words.push("dark");
    } else if brightness > LIGHT_ABOVE {
        words.push("light");
    }
    if fullness > FULL_COLOR && brightness > VIBRANT_ABOVE {
        words.push("vibrant");
    }
    words.push(name);
    words.join(" ")
}

fn gray(brightness: f64) -> &'static str {
    match brightness {
        level if level >= 1.0 - NEARLY => "white",
        level if level < DARK_BELOW => "dark gray",
        level if level > LIGHT_ABOVE => "light gray",
        _ => "gray",
    }
}
