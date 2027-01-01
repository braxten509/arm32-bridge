//! `UIScreen`, `UIScreenMode`, screen geometry, launch-image sizing, and legacy window turning.
//!
//! Used by `views::mod` (`register` and public re-exports), `views::device`, `views::hierarchy`,
//! `views::window`, `views::controller`, `views::presentation`, `graphics::drawing`,
//! `graphics::pictures`, `screens::{controls, storyboard, touch, typing}`, and `services::unavailable`.
//!
//! Uses `super::view`, `crate::apple::core_data::{collections, plist}`,
//! `crate::apple::graphics::geometry`, `crate::apple::shared::{object, properties, stubs}`,
//! `crate::apple_objects::runtime`, and `crate::loader`.
//!
//! Main parts, in order: screen constants and types, public screen-size and turning helpers,
//! internal geometry/orientation/launch-image helpers, Objective-C methods, and `register`.

use super::helper_direction::FIRST_SDK_WITH_MASKS;
use super::state::{send_rect, view_state};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::OnceLock;

use super::view::{send_point, send_transform};
use super::window::windows;
use crate::apple::core_data::system_version::{app_info, plist_text, sdk_major, sdk_of_app};
use crate::apple::core_data::{collections, plist};
use crate::apple::graphics::geometry::{self, Point, Rect, Size, Transform, IDENTITY};
use crate::apple::shared::asking::ask;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::define_property;
use crate::apple::shared::stubs::{ignore_object, return_nil};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::app_folder;

/// Scale reported when a screen fills the real display (matching an iPhone 5s).
const DEFAULT_DISPLAY_SCALE: f64 = 2.0;
const RETINA_3X_SCALE: f64 = 3.0;
const DEFAULT_SCREEN_WIDTH: f64 = 568.0;
const DEFAULT_SCREEN_HEIGHT: f64 = 320.0;
const CLASSIC_SCREEN_WIDTH: f64 = 480.0;
const CLASSIC_SCREEN_HEIGHT: f64 = 320.0;
const SPELLCRAFT_SCREEN_WIDTH: f64 = 557.0;
const PLUS_LONG_SIDE: f64 = 736.0;
const X_LONG_SIDE: f64 = 812.0;
const ASPECT_MATCH_TOLERANCE: f64 = 1e-9;
const ASPECT_FIT_TOLERANCE: f64 = 0.001;
/// The screens of iPhones and iPads, upright. A window of such a size is meant to fill the screen.
const WHOLE_SCREENS: [(f64, f64); 20] = [
    (320.0, 480.0),
    (320.0, 568.0),
    (375.0, 667.0),
    (375.0, 812.0),
    (390.0, 844.0),
    (393.0, 852.0),
    (402.0, 874.0),
    (414.0, 736.0),
    (414.0, 896.0),
    (420.0, 912.0),
    (428.0, 926.0),
    (430.0, 932.0),
    (440.0, 956.0),
    (744.0, 1133.0),
    (768.0, 1024.0),
    (810.0, 1080.0),
    (820.0, 1180.0),
    (834.0, 1112.0),
    (834.0, 1194.0),
    (1024.0, 1366.0),
];
const LEGACY_SDK_MAX_MAJOR: u32 = 7;
const OBJECT_INSTANCE_SIZE: usize = 8;

const ORIENTATION_PORTRAIT: isize = 1;
const ORIENTATION_PORTRAIT_UPSIDE_DOWN: isize = 2;
const ORIENTATION_LANDSCAPE_RIGHT: isize = 3;
const ORIENTATION_LANDSCAPE_LEFT: isize = 4;

static MAIN_SCREEN: OnceLock<Id> = OnceLock::new();
/// The way a program asked the interface to face since it started; 0 is the way it started.
static TURNED: AtomicIsize = AtomicIsize::new(0);
/// The way the phone was held as the game was started, a `UIInterfaceOrientation`; 0 until told.
static HELD_AT_START: AtomicIsize = AtomicIsize::new(0);
/// Whether the phone itself is in dark mode (used when `Info.plist` does not lock a look).
static SYSTEM_DARK: AtomicBool = AtomicBool::new(false);

/// Updates whether the phone itself is in dark mode, returning whether the value changed.
pub fn set_system_dark(dark: bool) -> bool {
    SYSTEM_DARK.swap(dark, Ordering::Relaxed) != dark
}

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
}

/// Returns the screen size in points and scale in the interface's orientation.
///
/// `IOS_SCREEN=568x320@2` sets the size outright (an old portrait app still gets turned
/// upright by the old-iPhone rule). Otherwise, when `IOS_DISPLAY` is set by the phone app,
/// the game gets the shape iOS would give it there at the display's pixels.
///
/// When neither environment variable is set, defaults to an iPhone 5s (`568x320` at `2x`).
pub fn screen_points() -> (f64, f64, f64) {
    current_geometry().oriented
}

/// Returns `UIScreen` bounds as the game reads them (portrait for an iOS 6 era app).
pub fn reported_screen_points() -> (f64, f64, f64) {
    current_geometry().reported
}

/// Returns the real display's size in pixels from `IOS_DISPLAY`, set by the phone app.
pub fn display() -> Option<(f64, f64)> {
    let text = std::env::var("IOS_DISPLAY").ok()?;
    let (width_text, height_text) = text.split_once('x')?;
    Some((
        width_text.trim().parse::<f64>().ok()?,
        height_text.trim().parse::<f64>().ok()?,
    ))
    .filter(|&(w, h)| w >= 1.0 && h >= 1.0)
}

/// Returns this app's window-to-screen rotation transform for legacy landscape apps.
pub fn window_turn() -> Option<Transform> {
    screen_turn(current_geometry())
}

/// Places a controller's view or alert straight inside `window` in the interface's orientation.
///
/// In a turned window (iOS 6 and older), sets landscape bounds centered in the window and
/// rotated back against the screen's turn so it appears upright on screen.
pub fn place_upright(window: Id, view: Id) {
    place_upright_in(current_geometry(), window, view);
}

/// Registers `UIScreen` and `UIScreenMode` with their Objective-C methods.
pub(super) fn register() {
    let screen = define_class("UIScreen", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        screen,
        &[("mainScreen", main_screen as usize), ("screens", screens as usize)],
    );
    methods(
        screen,
        &[
            ("bounds", screen_bounds_method as usize),
            ("applicationFrame", screen_bounds_method as usize),
            ("nativeBounds", screen_native_bounds as usize),
            ("scale", screen_scale as usize),
            ("nativeScale", screen_scale as usize),
            ("currentMode", screen_current_mode as usize),
            ("preferredMode", screen_current_mode as usize),
            ("availableModes", screen_available_modes as usize),
            // The only mode there is (availableModes) stays the current one.
            ("setCurrentMode:", ignore_object as usize),
            ("overscanCompensation", screen_overscan as usize),
            ("setOverscanCompensation:", screen_set_overscan as usize),
            ("mirroredScreen", return_nil as usize),
        ],
    );
    let mode = define_class("UIScreenMode", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        mode,
        &[
            ("size", screen_mode_size as usize),
            ("pixelAspectRatio", screen_scale_one as usize),
        ],
    );
}

/// Whether a program made for iOS 13 or newer should draw in the dark look right now.
pub(crate) fn wants_dark() -> bool {
    const FIRST_WITH_LOOKS: u32 = 13;
    if sdk_of_app().is_some_and(|major| major < FIRST_WITH_LOOKS) {
        return false;
    }
    match plist_text(app_info(), "UIUserInterfaceStyle") {
        Some("Dark") => true,
        Some("Light") => false,
        _ => SYSTEM_DARK.load(Ordering::Relaxed),
    }
}

pub(super) fn legacy_screen(info: Option<&plist::Value>) -> bool {
    plist_text(info, "DTSDKName")
        .and_then(sdk_major)
        .or_else(|| plist_text(info, "DTPlatformVersion").and_then(sdk_major))
        .is_some_and(|major| major <= LEGACY_SDK_MAX_MAJOR)
}

/// The interface orientation an app starts in and the ones it allows, from its Info.plist.
///
/// Reads `UISupportedInterfaceOrientations~iphone`, then the plain key, then `~ipad` (for iPad-only
/// games), then `UIInterfaceOrientation`. Like iOS, an app that declares none starts upright. The
/// same rules hold for old and new apps; being old only changes what `UIScreen` reports.
pub(super) fn interface(info: Option<&plist::Value>) -> Interface {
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
    let initial = plist_text(info, "UIInterfaceOrientation").and_then(orientation_number);
    if orientations.is_empty() {
        orientations.extend(initial);
    }
    if orientations.is_empty() {
        return PORTRAIT;
    }
    let mask = orientations
        .iter()
        .fold(0, |mask, orientation| mask | (1 << orientation));
    let orientation = initial
        .filter(|orientation| orientations.contains(orientation))
        .unwrap_or(orientations[0]);
    Interface { orientation, mask }
}

pub(super) fn current_interface() -> Interface {
    current_geometry().interface
}

/// The way the screen itself faces, whatever a game that turns its own pages is told (`helper_direction`).
pub(in crate::apple::screens) fn screen_direction() -> isize {
    current_interface().orientation
}

/// Turns the told screen size to the app's starting orientation (upright apps get it tall).
pub(super) fn oriented_screen(screen: (f64, f64, f64), info: Option<&plist::Value>) -> (f64, f64, f64) {
    let (long, short) = (screen.0.max(screen.1), screen.0.min(screen.1));
    match interface(info).orientation {
        ORIENTATION_PORTRAIT | ORIENTATION_PORTRAIT_UPSIDE_DOWN => (short, long, screen.2),
        _ => (long, short, screen.2),
    }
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

pub(super) fn geometry_for(screen: (f64, f64, f64), info: Option<&plist::Value>) -> Geometry {
    let oriented = oriented_screen(screen, info);
    let legacy = legacy_screen(info);
    Geometry {
        oriented,
        reported: reported_screen(oriented, info),
        legacy,
        interface: interface(info),
    }
}

pub(super) fn current_geometry() -> Geometry {
    static GEOMETRY: OnceLock<Geometry> = OnceLock::new();
    let start = *GEOMETRY.get_or_init(|| {
        let geometry = geometry_for(raw_screen_points(), app_info().or_else(no_game_info));
        face_as_held(geometry.interface);
        geometry
    });
    turned(start, TURNED.load(Ordering::Relaxed))
}

/// Keeps the way the phone is held as the game starts. Only the first word is that; false for any later one.
pub fn keeps_start_way(orientation: isize) -> bool {
    HELD_AT_START
        .compare_exchange(0, orientation, Ordering::Relaxed, Ordering::Relaxed)
        .is_ok()
}

/// A phone held the other way round at the start: the game faces that way from its first line, where its
/// plist allows. A game from before iOS 6 is asked way by way, which nothing can be before it runs.
fn face_as_held(start: Interface) {
    let held = HELD_AT_START.load(Ordering::Relaxed);
    let upright = |way| matches!(way, ORIENTATION_PORTRAIT | ORIENTATION_PORTRAIT_UPSIDE_DOWN);
    if held != start.orientation
        && (1..=4).contains(&held)
        && start.mask & (1 << held) != 0
        && upright(held) == upright(start.orientation)
        && sdk_of_app().is_none_or(|sdk| sdk >= FIRST_SDK_WITH_MASKS)
    {
        turn_interface(held);
    }
}

/// The same screen facing another way: turning between upright and sideways swaps its sides.
fn turned(start: Geometry, orientation: isize) -> Geometry {
    if orientation == 0 {
        return start;
    }
    let upright = |way| matches!(way, ORIENTATION_PORTRAIT | ORIENTATION_PORTRAIT_UPSIDE_DOWN);
    let mut now = start;
    now.interface.orientation = orientation;
    if upright(orientation) != upright(start.interface.orientation) {
        now.oriented = (start.oriented.1, start.oriented.0, start.oriented.2);
        if !start.legacy {
            now.reported = (start.reported.1, start.reported.0, start.reported.2);
        }
    }
    now
}

/// Makes the interface face another way from now on (`UIInterfaceOrientation` 1 to 4).
pub fn turn_interface(orientation: isize) {
    TURNED.store(orientation, Ordering::Relaxed);
}

/// What a game without an Info.plist says of its orientations: nothing, so iOS's own default (upright) applies.
///
/// The own tests run with no game loaded; they stand for a landscape game, as most of them were written for.
fn no_game_info() -> Option<&'static plist::Value> {
    static LANDSCAPE: OnceLock<plist::Value> = OnceLock::new();
    crate::own_tests::running().then(|| {
        LANDSCAPE.get_or_init(|| {
            plist::Value::Dict(vec![(
                "UISupportedInterfaceOrientations".into(),
                plist::Value::Array(vec![
                    plist::Value::String("UIInterfaceOrientationLandscapeRight".into()),
                    plist::Value::String("UIInterfaceOrientationLandscapeLeft".into()),
                ]),
            )])
        })
    })
}

/// Computes window-to-screen rotation for iOS 6 and older landscape apps.
///
/// Legacy landscape apps keep their window upright (portrait, matching `UIScreen` bounds) and
/// display it rotated to the interface orientation; newer and portrait apps return `None`.
pub(super) fn screen_turn(geometry: Geometry) -> Option<Transform> {
    let (wide, high, _) = geometry.oriented;
    if !geometry.legacy || wide <= high {
        return None;
    }
    Some(match geometry.interface.orientation {
        // Home button on the left: the window's top edge is the screen's right.
        ORIENTATION_LANDSCAPE_LEFT => Transform {
            a: 0.0,
            b: 1.0,
            c: -1.0,
            d: 0.0,
            tx: wide,
            ty: 0.0,
        },
        // On the right: its top edge is the screen's left.
        _ => Transform {
            a: 0.0,
            b: -1.0,
            c: 1.0,
            d: 0.0,
            tx: 0.0,
            ty: high,
        },
    })
}

/// Places `view` upright to fill the oriented screen inside `window`'s coordinate space.
///
/// The compositor and touch delivery always rotate legacy windows by `screen_turn(geometry)`,
/// so the center comes from inverting `turn` at the screen midpoint rather than reading
/// `window.frame.size` (which some legacy landscape apps size to landscape or 3.5-inch bounds).
pub(super) fn place_upright_in(geometry: Geometry, window: Id, view: Id) {
    let (wide, high, _) = geometry.oriented;
    let state = view_state(window);
    let Some(turn) = screen_turn(geometry) else {
        let own = state.frame.size;
        let size = if fills_screen(own, (wide, high)) {
            Size {
                width: wide,
                height: high,
            }
        } else {
            own
        };
        let origin = Point::default();
        send_rect(view, "setFrame:", Rect { origin, size });
        return;
    };
    let upright = geometry::invert(Transform {
        tx: 0.0,
        ty: 0.0,
        ..turn
    })
    .unwrap_or(IDENTITY);
    let back = geometry::invert(turn).unwrap_or(IDENTITY);
    let (center_x, center_y) = geometry::apply(back, wide / 2.0, high / 2.0);
    send_transform(view, "setTransform:", upright);
    send_rect(view, "setBounds:", Rect::new(0.0, 0.0, wide, high));
    send_point(
        view,
        "setCenter:",
        Point {
            x: center_x - state.frame.origin.x + state.bounds_origin.x,
            y: center_y - state.frame.origin.y + state.bounds_origin.y,
        },
    );
}

/// After a half turn of an old app's screen, turns what stood upright in its windows about the screen's middle.
///
/// The window itself stays glued to the phone, as on iOS (`screen_turn`), so its upright content turns by itself.
pub fn turn_upright_views() {
    let geometry = current_geometry();
    let Some(turn) = screen_turn(geometry) else {
        return;
    };
    let (wide, high, _) = geometry.oriented;
    let back = geometry::invert(turn).unwrap_or(IDENTITY);
    let (middle_x, middle_y) = geometry::apply(back, wide / 2.0, high / 2.0);
    for window in windows() {
        let own = view_state(window);
        let x = middle_x - own.frame.origin.x + own.bounds_origin.x;
        let y = middle_y - own.frame.origin.y + own.bounds_origin.y;
        for view in own.subviews.clone() {
            let now = view_state(view).transform;
            // What was upright under the old turn is turned exactly as the screen is now.
            if (now.a, now.b, now.c, now.d) != (turn.a, turn.b, turn.c, turn.d) {
                continue;
            }
            let center = ask::<Point>(view, "center");
            let half_turned = Transform {
                a: -now.a,
                b: -now.b,
                c: -now.c,
                d: -now.d,
                tx: -now.tx,
                ty: -now.ty,
            };
            send_transform(view, "setTransform:", half_turned);
            send_point(
                view,
                "setCenter:",
                Point {
                    x: 2.0 * x - center.x,
                    y: 2.0 * y - center.y,
                },
            );
        }
    }
}

/// Whether a window of `size` was made for the whole `screen`, or that of another device, whichever way round.
///
/// A small window over a game keeps its own size, and its controller's view has that size as well.
fn fills_screen(size: Size, screen: (f64, f64)) -> bool {
    let upright = (size.width.min(size.height), size.width.max(size.height));
    let screen = (screen.0.min(screen.1), screen.0.max(screen.1));
    upright.0 <= 0.0 || upright == screen || upright.1 > screen.1 || WHOLE_SCREENS.contains(&upright)
}

/// Computes the screen points and scale an app is told it has on `display`.
///
/// Apps with a launch storyboard or Unreal's `CookedIPhone/` fill the display at its pixels.
/// Other old apps get the screen of a real iPhone matching their launch-image aspect ratio,
/// because some games reject unrecognized dimensions.
pub(super) fn told_screen(
    display: (f64, f64),
    info: Option<&plist::Value>,
    files: &[String],
    unreal: bool,
) -> (f64, f64, f64) {
    let aspect = app_aspect(display, info, files);
    if has_storyboard(info) || unreal {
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

/// Computes the widest landscape aspect ratio this app declared it can fill.
///
/// Apps with a launch storyboard fill any screen; otherwise they receive the tallest iPhone
/// launch image they ship, or a 3:2 classic iPhone screen when none is declared.
pub(super) fn app_aspect(display: (f64, f64), info: Option<&plist::Value>, files: &[String]) -> f64 {
    let display_aspect = display.0.max(display.1) / display.0.min(display.1);
    if has_storyboard(info) {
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

pub(super) fn screen_bounds() -> Rect {
    let (w, h, _) = current_geometry().reported;
    Rect::new(0.0, 0.0, w, h)
}

pub(super) extern "C" fn main_screen(_class: Class, _selector: Sel) -> Id {
    *MAIN_SCREEN.get_or_init(|| runtime::alloc_instance(runtime::class_named("UIScreen")))
}

/// Returns the screen the app would get in landscape before orientation rules turn it.
fn raw_screen_points() -> (f64, f64, f64) {
    static SCREEN: OnceLock<(f64, f64, f64)> = OnceLock::new();
    *SCREEN.get_or_init(|| {
        if let Ok(text) = std::env::var("IOS_SCREEN") {
            let (size, scale) = text.split_once('@').unwrap_or((&text, "2"));
            let (w, h) = size.split_once('x').unwrap_or(("568", "320"));
            return (
                w.parse().unwrap_or(DEFAULT_SCREEN_WIDTH),
                h.parse().unwrap_or(DEFAULT_SCREEN_HEIGHT),
                scale.parse().unwrap_or(DEFAULT_DISPLAY_SCALE),
            );
        }
        let Some(display) = display() else {
            return (DEFAULT_SCREEN_WIDTH, DEFAULT_SCREEN_HEIGHT, DEFAULT_DISPLAY_SCALE);
        };
        let folder = app_folder();
        let info = app_info();
        let files: Vec<String> = std::fs::read_dir(&folder)
            .map(|list| {
                list.filter_map(|entry| entry.ok()?.file_name().into_string().ok())
                    .collect()
            })
            .unwrap_or_default();
        let unreal = std::path::Path::new(&format!("{folder}/CookedIPhone")).is_dir();
        let screen = told_screen(display, info, &files, unreal);
        let (w, h, scale) = screen;
        crate::log!(
            "screen: display {}x{}, told {w}x{h} points at {scale}x (before turning to the app's orientation)",
            display.0,
            display.1
        );
        screen
    })
}

/// Returns a narrower width for 568-point apps whose own art ends short of the screen edges.
fn narrower(bundle: Option<&str>) -> Option<f64> {
    match bundle? {
        "com.appyentertainment.spellcraft" => Some(SPELLCRAFT_SCREEN_WIDTH),
        _ => None,
    }
}

fn has_storyboard(info: Option<&plist::Value>) -> bool {
    let has = |key: &str| info.and_then(|value| value.get(key)).is_some();
    has("UILaunchStoryboardName") || has("UILaunchStoryboardName~iphone")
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

extern "C" fn screens(class: Class, selector: Sel) -> Id {
    collections::array_from(&[main_screen(class, selector)])
}

extern "C" fn screen_bounds_method(_this: Id, _selector: Sel) -> Rect {
    screen_bounds()
}

extern "C" fn screen_native_bounds(_this: Id, _selector: Sel) -> Rect {
    let (w, h) = screen_pixel_size(screen_points());
    Rect::new(0.0, 0.0, w, h)
}

extern "C" fn screen_scale(_this: Id, _selector: Sel) -> f64 {
    screen_points().2
}

extern "C" fn screen_scale_one(_this: Id, _selector: Sel) -> f64 {
    1.0
}

extern "C" fn screen_current_mode(_this: Id, _selector: Sel) -> Id {
    static MODE: OnceLock<Id> = OnceLock::new();
    *MODE.get_or_init(|| runtime::alloc_instance(runtime::class_named("UIScreenMode")))
}

extern "C" fn screen_mode_size(_this: Id, _selector: Sel) -> Size {
    let (width, height) = screen_pixel_size(screen_points());
    Size { width, height }
}

extern "C" fn screen_available_modes(this: Id, selector: Sel) -> Id {
    collections::array_from(&[screen_current_mode(this, selector)])
}

define_property!(screen_overscan, screen_set_overscan, "overscanCompensation", isize, 0);
