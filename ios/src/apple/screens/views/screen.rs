//! `UIScreen`, `UIScreenMode`, live screen geometry, and legacy window turning.
//!
//! Used by `views::mod` (`register` and public re-exports), `views::device`, `views::hierarchy`,
//! `views::window`, `views::controller`, `views::presentation`, `graphics::drawing`,
//! `graphics::pictures`, `screens::{controls, storyboard, touch, typing}`, and `services::unavailable`.
//!
//! Uses `super::{screen_sizing, view, window}`, `crate::apple::core_data::{collections, plist}`,
//! `crate::apple::graphics::geometry`, `crate::apple::shared::{object, properties, stubs}`,
//! `crate::apple_objects::runtime`, and `crate::loader`.
//!
//! Main parts, in order: screen constants and state, public screen-size and turning helpers,
//! internal runtime geometry and legacy rotation helpers, Objective-C methods, and `register`.

use super::helper_direction::FIRST_SDK_WITH_MASKS;
#[cfg(not(feature = "own_tests"))]
use super::screen_sizing::screen_pixel_size;
#[cfg(feature = "own_tests")]
pub(super) use super::screen_sizing::{
    app_aspect, fit_points, geometry_for, interface, legacy_screen, oriented_screen, reported_screen,
    screen_pixel_size, told_screen,
};
use super::screen_sizing::{
    geometry_for_held, told_screen_for, DEFAULT_DISPLAY_SCALE, DEFAULT_SCREEN_HEIGHT, DEFAULT_SCREEN_WIDTH,
    ORIENTATION_LANDSCAPE_LEFT, ORIENTATION_PORTRAIT, ORIENTATION_PORTRAIT_UPSIDE_DOWN,
};
pub(super) use super::screen_sizing::{Geometry, Interface};
use super::state::{send_rect, view_state};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::OnceLock;

use super::view::{send_point, send_transform};
use super::window::windows;
use crate::apple::core_data::system_version::{app_info, plist_text, sdk_of_app};
use crate::apple::core_data::{collections, plist};
use crate::apple::graphics::geometry::{self, Point, Rect, Size, Transform, IDENTITY};
use crate::apple::shared::asking::ask;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::define_property;
use crate::apple::shared::stubs::{ignore_object, return_nil};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::{app_folder, linked_sdk};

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
const OBJECT_INSTANCE_SIZE: usize = 8;

static MAIN_SCREEN: OnceLock<Id> = OnceLock::new();
/// The starting screen geometry, fixed on first read.
static GEOMETRY: OnceLock<Geometry> = OnceLock::new();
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

pub(super) fn current_interface() -> Interface {
    current_geometry().interface
}

/// The way the screen itself faces, whatever a game that turns its own pages is told (`helper_direction`).
pub(in crate::apple::screens) fn screen_direction() -> isize {
    current_interface().orientation
}

/// Whether this app runs under iOS 7 and older portrait-window screen rules.
pub(in crate::apple::screens) fn is_legacy() -> bool {
    current_geometry().legacy
}

/// Whether this app may start and rotate across upright and sideways shapes.
pub(crate) fn allows_cross_shape() -> bool {
    current_geometry().cross_shape
}

/// Resets `view`'s transform to identity only when it still matches the sideways rotation
/// `place_upright` applied under `previous_turn` (never wiping a game's own transform).
pub(in crate::apple::screens) fn undo_upright_turn(previous_turn: Transform, view: Id) {
    let applied = geometry::invert(Transform {
        tx: 0.0,
        ty: 0.0,
        ..previous_turn
    })
    .unwrap_or(IDENTITY);
    let now = view_state(view).transform;
    if (now.a, now.b, now.c, now.d) == (applied.a, applied.b, applied.c, applied.d) && now.tx == 0.0 && now.ty == 0.0 {
        send_transform(view, "setTransform:", IDENTITY);
    }
}

pub(super) fn current_geometry() -> Geometry {
    let start = *GEOMETRY.get_or_init(|| {
        let held = HELD_AT_START.load(Ordering::Relaxed);
        let held = (1..=4).contains(&held).then_some(held);
        let geometry = geometry_for_held(raw_screen_points(), app_info().or_else(no_game_info), held);
        face_as_held(geometry.interface);
        geometry
    });
    turned(start, TURNED.load(Ordering::Relaxed))
}

/// Keeps the way the phone is held as the game starts. Only the first word before startup geometry
/// is read counts as that; returns `false` once the app is already running or for any later call.
pub fn keeps_start_way(orientation: isize) -> bool {
    GEOMETRY.get().is_none()
        && HELD_AT_START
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
        let screen = told_screen_for(display, info, &files, unreal, linked_sdk::program_sdk_major());
        let (w, h, scale) = screen;
        crate::log!(
            "screen: display {}x{}, told {w}x{h} points at {scale}x (before turning to the app's orientation)",
            display.0,
            display.1
        );
        screen
    })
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
