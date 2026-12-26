//! Whether a 3D scene reckons with light or with the plain numbers of colors.
//!
//! Used by `super::{camera_light, chip, material, scene, shading, skies, texture}`. Uses
//! `crate::apple::{core_data, graphics::core_image}`, `crate::apple_objects::runtime` and `crate::loader`.
//!
//! On Apple's system, games built with the SDK of iOS 10 or later get their colors turned into light first; what
//! comes out is turned back at the very end. A game can ask for the old way in its `Info.plist`.
//!
//! Main parts, in order: `is_linear`, `color_in_light` and `warmth_of`.

use std::sync::OnceLock;

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::core_image::to_linear;
use crate::apple::shared::counted;
use crate::apple_objects::runtime;
use crate::loader;
use crate::loader::linked_sdk::built_with_sdk_at_least;

/// The first iOS SDK whose games get light.
const FIRST_SDK: u32 = 10;
const OLD_WAY: &str = "SCNDisableLinearSpaceRendering";
/// Where Xcode writes the SDK of a game that has no 64-bit part to ask.
const BUILT_FOR: &str = "DTPlatformVersion";

/// Whether colors are turned into light before anything is worked out.
pub(super) fn is_linear() -> bool {
    static ANSWER: OnceLock<bool> = OnceLock::new();
    *ANSWER.get_or_init(|| {
        let bundle = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
        let entry = |key: &str| {
            let key = string::make(key);
            let value = runtime::send(bundle, "objectForInfoDictionaryKey:", &[key]);
            counted::release(key);
            value
        };
        let old_way = entry(OLD_WAY);
        if collections::is_number(old_way) && collections::number_as_f64(old_way) != 0.0 {
            return false;
        }
        if loader::try_loaded().is_some() {
            return built_with_sdk_at_least(FIRST_SDK);
        }
        let version = entry(BUILT_FOR);
        let major = if string::is_string(version) {
            string::get(version)
                .split('.')
                .next()
                .and_then(|major| major.parse().ok())
        } else {
            None
        };
        major.is_some_and(|major: u32| major >= FIRST_SDK)
    })
}

/// A game's color the way the scene reckons with it.
pub(super) fn color_in_light(color: [f32; 4]) -> [f32; 4] {
    if !is_linear() {
        return color;
    }
    let [red, green, blue, alpha] = color;
    [to_linear(red), to_linear(green), to_linear(blue), alpha]
}

/// Colors of light by its temperature, as Apple's own come out.
const WARMTHS: [(f32, [u8; 3]); 26] = [
    (0.0, [255, 0, 0]),
    (500.0, [255, 4, 0]),
    (1000.0, [255, 68, 0]),
    (1500.0, [255, 112, 0]),
    (2000.0, [255, 144, 27]),
    (2500.0, [255, 168, 72]),
    (3000.0, [255, 187, 109]),
    (3500.0, [255, 202, 140]),
    (4000.0, [255, 215, 167]),
    (4500.0, [255, 226, 189]),
    (5000.0, [255, 235, 209]),
    (5500.0, [255, 242, 226]),
    (6000.0, [255, 249, 241]),
    (6400.0, [255, 254, 252]),
    (6500.0, [255, 255, 255]),
    (6600.0, [252, 253, 255]),
    (7000.0, [242, 248, 255]),
    (7500.0, [231, 242, 255]),
    (8000.0, [222, 237, 255]),
    (9000.0, [209, 229, 255]),
    (10000.0, [200, 223, 255]),
    (12000.0, [187, 215, 255]),
    (15000.0, [175, 208, 255]),
    (20000.0, [165, 201, 255]),
    (30000.0, [155, 194, 255]),
    (40000.0, [151, 192, 255]),
];

/// The color of light at a temperature in kelvin; 6500 is white.
pub(super) fn warmth_of(kelvin: f32) -> [f32; 3] {
    let after = WARMTHS.partition_point(|(known, _)| *known < kelvin);
    let (from, to) = (WARMTHS[after.saturating_sub(1)], WARMTHS[after.min(WARMTHS.len() - 1)]);
    let share = if to.0 > from.0 {
        (kelvin - from.0) / (to.0 - from.0)
    } else {
        0.0
    };
    [0, 1, 2].map(|part| {
        let (one, other) = (f32::from(from.1[part]), f32::from(to.1[part]));
        (one + (other - one) * share) / 255.0
    })
}
