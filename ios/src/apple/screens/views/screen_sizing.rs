//! Pure `Info.plist` screen-size, launch-screen, and starting-orientation rules for `UIScreen`.
//!
//! Used by `super::screen`, `super::screen_tests`, and `super::controller_tests`.
//! Uses `crate::apple::core_data::plist` and `crate::apple::core_data::system_version`.
//!
//! Main parts, in order: screen and orientation constants, `Interface` and `Geometry` types,
//! public orientation/geometry/sizing functions, and private launch-screen and SDK helpers.

use super::helper_direction::FIRST_SDK_WITH_MASKS;
use crate::apple::core_data::plist;
use crate::apple::core_data::system_version::{plist_text, sdk_major};

/// Scale reported when a screen fills the real display (matching an iPhone 5s).
pub(super) const DEFAULT_DISPLAY_SCALE: f64 = 2.0;
pub(super) const DEFAULT_SCREEN_WIDTH: f64 = 568.0;
pub(super) const DEFAULT_SCREEN_HEIGHT: f64 = 320.0;

pub(super) const ORIENTATION_PORTRAIT: isize = 1;
pub(super) const ORIENTATION_PORTRAIT_UPSIDE_DOWN: isize = 2;
pub(super) const ORIENTATION_LANDSCAPE_RIGHT: isize = 3;
pub(super) const ORIENTATION_LANDSCAPE_LEFT: isize = 4;

const RETINA_3X_SCALE: f64 = 3.0;
const CLASSIC_SCREEN_WIDTH: f64 = 480.0;
const CLASSIC_SCREEN_HEIGHT: f64 = 320.0;
const SPELLCRAFT_SCREEN_WIDTH: f64 = 557.0;
const PLUS_LONG_SIDE: f64 = 736.0;
const X_LONG_SIDE: f64 = 812.0;
const ASPECT_MATCH_TOLERANCE: f64 = 1e-9;
const ASPECT_FIT_TOLERANCE: f64 = 0.001;
const LEGACY_SDK_MAX_MAJOR: u32 = 7;
/// Apps built with the iOS 26 SDK or later are no longer letterboxed for new screen sizes.
const FULL_SCREEN_SDK_MIN_MAJOR: u32 = 26;

/// Interface orientation and supported-orientations bitmask derived from `Info.plist`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Interface {
    pub(super) orientation: isize,
    pub(super) mask: usize,
}

/// A game's screen shapes and orientation, decided from its `Info.plist` and display.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Geometry {
    /// What the game draws and touches: the screen in the interface's orientation.
    pub(super) oriented: (f64, f64, f64),
    /// What `UIScreen` reports; old iPhones always gave portrait even in landscape games.
    pub(super) reported: (f64, f64, f64),
    pub(super) legacy: bool,
    pub(super) interface: Interface,
    /// Whether the app may start and rotate across upright and sideways shapes.
    pub(super) cross_shape: bool,
}

pub(super) fn legacy_screen(info: Option<&plist::Value>) -> bool {
    app_sdk_major(info, None).is_some_and(|major| major <= LEGACY_SDK_MAX_MAJOR)
}

/// Returns the starting orientation and allowed bitmask from `Info.plist` with no device hint.
///
/// Reads `UISupportedInterfaceOrientations~iphone`, then the plain key, then `~ipad` (for iPad-only
/// games), then `UIInterfaceOrientation`. Like iOS, an app that declares none starts upright.
#[cfg(feature = "own_tests")]
pub(super) fn interface(info: Option<&plist::Value>) -> Interface {
    interface_for(info, None).0
}

/// Chooses the starting orientation, allowed bitmask, and cross-shape flag from `Info.plist`.
///
/// Only iOS 6+ apps without `UIInterfaceOrientation` that declare both upright and sideways start
/// in `held` (or upright first) and rotate across shapes; all others keep list-order startup.
pub(super) fn interface_for(info: Option<&plist::Value>, held: Option<isize>) -> (Interface, bool) {
    const PORTRAIT: Interface = Interface {
        orientation: ORIENTATION_PORTRAIT,
        mask: 1 << ORIENTATION_PORTRAIT,
    };
    let orientation_number = |name: &str| match name {
        "UIInterfaceOrientationPortrait" => Some(ORIENTATION_PORTRAIT),
        "UIInterfaceOrientationPortraitUpsideDown" => Some(ORIENTATION_PORTRAIT_UPSIDE_DOWN),
        "UIInterfaceOrientationLandscapeRight" => Some(ORIENTATION_LANDSCAPE_RIGHT),
        "UIInterfaceOrientationLandscapeLeft" => Some(ORIENTATION_LANDSCAPE_LEFT),
        _ => None,
    };
    // The first list naming a real orientation wins; empty or unknown-only lists are skipped.
    let mut orientations: Vec<isize> = [
        "UISupportedInterfaceOrientations~iphone",
        "UISupportedInterfaceOrientations",
        "UISupportedInterfaceOrientations~ipad",
    ]
    .into_iter()
    .map(|key| match info.and_then(|value| value.get(key)) {
        Some(plist::Value::Array(values)) => values
            .iter()
            .filter_map(|value| match value {
                plist::Value::String(name) => orientation_number(name),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    })
    .find(|list: &Vec<isize>| !list.is_empty())
    .unwrap_or_default();
    let has_initial_key = info.is_some_and(|value| value.get("UIInterfaceOrientation").is_some());
    let initial = plist_text(info, "UIInterfaceOrientation").and_then(orientation_number);
    if orientations.is_empty() {
        orientations.extend(initial);
    }
    if orientations.is_empty() {
        return (PORTRAIT, false);
    }
    let mask = orientations
        .iter()
        .fold(0, |mask, orientation| mask | (1 << orientation));
    let has_upright = orientations
        .iter()
        .any(|&way| matches!(way, ORIENTATION_PORTRAIT | ORIENTATION_PORTRAIT_UPSIDE_DOWN));
    let has_sideways = orientations
        .iter()
        .any(|&way| matches!(way, ORIENTATION_LANDSCAPE_RIGHT | ORIENTATION_LANDSCAPE_LEFT));
    let modern_sdk = app_sdk_major(info, None).is_none_or(|sdk| sdk >= FIRST_SDK_WITH_MASKS);
    let cross_shape = has_upright && has_sideways && !has_initial_key && modern_sdk;
    let orientation = if cross_shape {
        held.filter(|way| orientations.contains(way)).unwrap_or_else(|| {
            if orientations.contains(&ORIENTATION_PORTRAIT) {
                ORIENTATION_PORTRAIT
            } else {
                ORIENTATION_PORTRAIT_UPSIDE_DOWN
            }
        })
    } else {
        initial
            .filter(|way| orientations.contains(way))
            .unwrap_or(orientations[0])
    };
    (Interface { orientation, mask }, cross_shape)
}

/// Turns the told screen size to the app's starting orientation (upright apps get it tall).
#[cfg(feature = "own_tests")]
pub(super) fn oriented_screen(screen: (f64, f64, f64), info: Option<&plist::Value>) -> (f64, f64, f64) {
    oriented_screen_for(screen, interface(info).orientation)
}

pub(super) fn reported_screen(screen: (f64, f64, f64), info: Option<&plist::Value>) -> (f64, f64, f64) {
    if legacy_screen(info) {
        (screen.0.min(screen.1), screen.0.max(screen.1), screen.2)
    } else {
        screen
    }
}

pub(super) fn screen_pixel_size(screen: (f64, f64, f64)) -> (f64, f64) {
    (screen.0.min(screen.1) * screen.2, screen.0.max(screen.1) * screen.2)
}

#[cfg(feature = "own_tests")]
pub(super) fn geometry_for(screen: (f64, f64, f64), info: Option<&plist::Value>) -> Geometry {
    geometry_for_held(screen, info, None)
}

pub(super) fn geometry_for_held(screen: (f64, f64, f64), info: Option<&plist::Value>, held: Option<isize>) -> Geometry {
    let (interface, cross_shape) = interface_for(info, held);
    let oriented = oriented_screen_for(screen, interface.orientation);
    let legacy = legacy_screen(info);
    Geometry {
        oriented,
        reported: reported_screen(oriented, info),
        legacy,
        interface,
        cross_shape,
    }
}

/// Computes the screen points and scale an app is told it has on `display` (plist SDK only).
#[cfg(feature = "own_tests")]
pub(super) fn told_screen(
    display: (f64, f64),
    info: Option<&plist::Value>,
    files: &[String],
    unreal: bool,
) -> (f64, f64, f64) {
    told_screen_for(display, info, files, unreal, None)
}

/// Computes the screen points and scale an app is told it has on `display`.
///
/// Apps with a launch screen, a launch storyboard, an iOS 26+ SDK (binary first, plist fallback),
/// or Unreal's `CookedIPhone/` fill the display at its pixels. Older apps without those get the
/// screen of a real iPhone matching their launch-image aspect ratio.
pub(super) fn told_screen_for(
    display: (f64, f64),
    info: Option<&plist::Value>,
    files: &[String],
    unreal: bool,
    binary_sdk: Option<u32>,
) -> (f64, f64, f64) {
    let aspect = app_aspect_for(display, info, files, binary_sdk);
    if fills_any_screen(info, binary_sdk) || unreal {
        let (w, h) = fit_points(display, aspect);
        return (w, h, DEFAULT_DISPLAY_SCALE);
    }
    let (long, short) = launch_sizes(info, files)
        .into_iter()
        .filter(|&(long, short)| (long / short - aspect).abs() < ASPECT_MATCH_TOLERANCE)
        .fold((CLASSIC_SCREEN_WIDTH, CLASSIC_SCREEN_HEIGHT), |best, size| {
            if size.0 > best.0 {
                size
            } else {
                best
            }
        });
    // The Plus and X iPhones (736 and 812 points long) are 3x screens.
    let scale = if long == PLUS_LONG_SIDE || long == X_LONG_SIDE {
        RETINA_3X_SCALE
    } else {
        DEFAULT_DISPLAY_SCALE
    };
    let long = narrower(plist_text(info, "CFBundleIdentifier"))
        .filter(|_| long == DEFAULT_SCREEN_WIDTH)
        .unwrap_or(long);
    (long, short, scale)
}

/// Computes the widest landscape aspect ratio this app declared it can fill (plist SDK only).
#[cfg(feature = "own_tests")]
pub(super) fn app_aspect(display: (f64, f64), info: Option<&plist::Value>, files: &[String]) -> f64 {
    app_aspect_for(display, info, files, None)
}

/// Computes the widest landscape aspect ratio this app declared it can fill.
///
/// Apps declaring a launch screen/storyboard or built with the iOS 26+ SDK fill any screen;
/// otherwise they receive the tallest iPhone launch image they ship, or a 3:2 classic screen.
pub(super) fn app_aspect_for(
    display: (f64, f64),
    info: Option<&plist::Value>,
    files: &[String],
    binary_sdk: Option<u32>,
) -> f64 {
    let display_aspect = display.0.max(display.1) / display.0.min(display.1);
    if fills_any_screen(info, binary_sdk) {
        return display_aspect;
    }
    let shapes: Vec<f64> = launch_sizes(info, files)
        .into_iter()
        .map(|(long, short)| long / short)
        .collect();
    // The widest one that fits; on a squarer display, the narrowest one
    // (fitted by width, bars above and below).
    let fits = shapes
        .iter()
        .copied()
        .filter(|&shape| shape <= display_aspect + ASPECT_FIT_TOLERANCE)
        .fold(0.0, f64::max);
    if fits > 0.0 {
        fits
    } else {
        shapes.into_iter().fold(f64::INFINITY, f64::min)
    }
}

/// Returns the largest size of `aspect` fitting `display`, in points at `DEFAULT_DISPLAY_SCALE`.
pub(super) fn fit_points(display: (f64, f64), aspect: f64) -> (f64, f64) {
    let (long, short) = (
        display.0.max(display.1) / DEFAULT_DISPLAY_SCALE,
        display.0.min(display.1) / DEFAULT_DISPLAY_SCALE,
    );
    if long / short >= aspect {
        ((short * aspect).floor(), short.floor())
    } else {
        (long.floor(), (long / aspect).floor())
    }
}

/// Returns a narrower width for 568-point apps whose own art ends short of the screen edges.
fn narrower(bundle: Option<&str>) -> Option<f64> {
    match bundle? {
        "com.appyentertainment.spellcraft" => Some(SPELLCRAFT_SCREEN_WIDTH),
        _ => None,
    }
}

fn app_sdk_major(info: Option<&plist::Value>, binary_sdk: Option<u32>) -> Option<u32> {
    binary_sdk
        .or_else(|| plist_text(info, "DTSDKName").and_then(sdk_major))
        .or_else(|| plist_text(info, "DTPlatformVersion").and_then(sdk_major))
}

fn oriented_screen_for(screen: (f64, f64, f64), orientation: isize) -> (f64, f64, f64) {
    let (long, short) = (screen.0.max(screen.1), screen.0.min(screen.1));
    match orientation {
        ORIENTATION_PORTRAIT | ORIENTATION_PORTRAIT_UPSIDE_DOWN => (short, long, screen.2),
        _ => (long, short, screen.2),
    }
}

/// Whether `info` declares full-screen sizing via launch-screen keys or a modern SDK (iOS 26+).
///
/// Checks `UILaunchStoryboardName` (non-empty string), `UILaunchStoryboards`, `UILaunchScreen`,
/// and `UILaunchScreens` (dictionaries, including empty `{}`), each with `~iphone`, plain, or `~ipad`.
fn fills_any_screen(info: Option<&plist::Value>, binary_sdk: Option<u32>) -> bool {
    let device_value = |keys: [&str; 3]| {
        let info = info?;
        keys.into_iter().find_map(|key| info.get(key))
    };
    let has_storyboard = matches!(
        device_value([
            "UILaunchStoryboardName~iphone",
            "UILaunchStoryboardName",
            "UILaunchStoryboardName~ipad",
        ]),
        Some(plist::Value::String(name)) if !name.trim().is_empty()
    );
    let has_launch_dict = [
        [
            "UILaunchStoryboards~iphone",
            "UILaunchStoryboards",
            "UILaunchStoryboards~ipad",
        ],
        ["UILaunchScreen~iphone", "UILaunchScreen", "UILaunchScreen~ipad"],
        ["UILaunchScreens~iphone", "UILaunchScreens", "UILaunchScreens~ipad"],
    ]
    .into_iter()
    .any(|keys| matches!(device_value(keys), Some(plist::Value::Dict(_))));
    has_storyboard
        || has_launch_dict
        || app_sdk_major(info, binary_sdk).is_some_and(|major| major >= FULL_SCREEN_SDK_MIN_MAJOR)
}

/// Lists the iPhone screen point sizes an old app ships launch images for, plus `480x320`.
fn launch_sizes(info: Option<&plist::Value>, files: &[String]) -> Vec<(f64, f64)> {
    use plist::Value;
    let mut sizes: Vec<(f64, f64)> = vec![(CLASSIC_SCREEN_WIDTH, CLASSIC_SCREEN_HEIGHT)];
    // Default-568h@2x.png style names: the long side in points, iPhones
    // with that height have these short sides.
    for name in files {
        let Some(rest) = name.strip_prefix("Default-") else {
            continue;
        };
        let digits: String = rest
            .chars()
            .take_while(|character| character.is_ascii_digit())
            .collect();
        if !rest[digits.len()..].starts_with('h') {
            continue;
        }
        let long: f64 = digits.parse().unwrap_or(0.0);
        let short = match long as u32 {
            568 => 320.0,
            667 | 812 => 375.0,
            736 | 896 => 414.0,
            _ => continue,
        };
        sizes.push((long, short));
    }
    // UILaunchImages: [{UILaunchImageSize: "{320, 568}", ...}, ...]
    for key in ["UILaunchImages", "UILaunchImages~iphone"] {
        let Some(Value::Array(images)) = info.and_then(|value| value.get(key)) else {
            continue;
        };
        for image in images {
            let Some(Value::String(size)) = image.get("UILaunchImageSize") else {
                continue;
            };
            let numbers: Vec<f64> = size
                .trim_matches(|character| character == '{' || character == '}')
                .split(',')
                .filter_map(|part| part.trim().parse().ok())
                .collect();
            if let [first, second] = numbers[..] {
                if first > 0.0 && second > 0.0 {
                    sizes.push((first.max(second), first.min(second)));
                }
            }
        }
    }
    sizes
}
