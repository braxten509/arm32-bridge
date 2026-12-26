//! The buttons and sticks drawn over a game that asked for Apple's on-screen controller.
//!
//! Used by `crate::apple::services::game_controller::virtual_controller` (`show`, `hide`). Uses
//! `super::{control_parts, fonts, helpers}`, `crate::apple::screens::{touch, views}`, and
//! `crate::apple::services::game_controller` for what the fingers do.
//!
//! The parts lie in a window of their own (`views::set_overlay`), of which the game's window, its
//! views and its gestures know nothing.
//!
//! Main parts, in order: sizes and colors, `Part`, `register`, showing and hiding, where each part
//! goes, drawing, and touches.

use std::sync::{Mutex, MutexGuard, OnceLock};

use super::control_parts::{add_part, kept_part, paint, round, write};
use super::fonts::{font, BOLD_FONT};
use super::helpers::{colored, frame_of, get_flag, get_id, new_view_named, screen_rect, view_class};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::touch;
use crate::apple::screens::views::{place_upright, set_overlay, view_state};
use crate::apple::services::game_controller;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const STICK_SIDE: f64 = 128.0;
const KNOB_SIDE: f64 = 60.0;
/// How far the knob goes from the middle: the stick is then all the way over.
const STICK_REACH: f64 = 44.0;
const BUTTON_SIDE: f64 = 54.0;
/// From the middle of the four buttons to each of them.
const BUTTON_SPREAD: f64 = 50.0;
/// The same for two buttons, which lie slantwise.
const SLANT: f64 = 36.0;
const SHOULDER: Size = Size {
    width: 76.0,
    height: 34.0,
};
/// From the screen's edge to the sticks, and to the shoulder buttons.
const STICK_MARGIN: f64 = 54.0;
const BUTTONS_MARGIN: f64 = 43.0;
const SHOULDER_MARGIN: f64 = 32.0;
/// On a screen narrower than this everything moves closer to the edge.
const NARROW_SCREEN: f64 = 600.0;
const NARROW_MARGIN: f64 = 16.0;
/// From the bottom of the screen to the middle of the sticks and of the buttons.
const STICK_HEIGHT: f64 = 120.0;
const BUTTONS_HEIGHT: f64 = 128.0;
const SHOULDER_TOP: f64 = 62.0;
const GAP: f64 = 10.0;
const ARROW_SIDE: f64 = 46.0;
const ARROW_POINT: f64 = 8.0;
/// A finger this near the middle of the direction pad presses nothing.
const PAD_REST: f64 = 12.0;
/// How far the smaller part of a slant must go, against the larger, to press two arrows.
const PAD_SLANT: f64 = 0.414;
/// A finger may land this far outside a part.
const FINGER_MARGIN: f64 = 8.0;

const RING: [f64; 4] = [1.0, 1.0, 1.0, 0.22];
const KNOB: [f64; 4] = [1.0, 1.0, 1.0, 0.5];
const BUTTON: [f64; 4] = [1.0, 1.0, 1.0, 0.3];
const PRESSED: [f64; 4] = [1.0, 1.0, 1.0, 0.6];
const LETTER: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
const CLEAR: [f64; 4] = [0.0, 0.0, 0.0, 0.0];
const LETTER_SIZE: f64 = 22.0;
const SHOULDER_LETTER_SIZE: f64 = 15.0;

const PAD_VIEW: &str = "GameBridgeControllerView";
const PART_VIEW: &str = "GameBridgeControllerPart";
const CONTROLLER: &str = "padController";
const NAME: &str = "padName";
const KNOB_VIEW: &str = "padKnob";
const ARROWS: [&str; 4] = ["padUp", "padRight", "padDown", "padLeft"];
/// A stick or pad whose middle is where the finger lands.
const FOLLOWS: &str = "padFollows";
/// Whether the part is on the screen, and whether a finger holds it.
const SHOWN: &str = "padShown";
const HELD: &str = "padHeld";
/// A button's letter, and the game's own drawing in place of it.
const LETTER_VIEW: &str = "padLetter";
const DRAWING: &str = "padDrawing";
const START: [&str; 2] = ["padStartX", "padStartY"];

/// The views that hold a controller's parts.
struct Pads {
    /// With the controller each belongs to; the last one is on the screen.
    used: Vec<(Id, Id)>,
    /// Those whose controller is gone, for the next one: a view of ours is never freed.
    spare: Vec<Id>,
}

static PADS: Mutex<Pads> = Mutex::new(Pads {
    used: Vec::new(),
    spare: Vec::new(),
});

/// One thing on the controller, by Apple's name ("Button A").
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Part {
    pub name: String,
    /// The game's own drawing for it, a `UIBezierPath`, or 0.
    pub path: Id,
    pub hidden: bool,
    pub touchpad: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Stick,
    Arrows,
    /// Its letter.
    Button(&'static str),
    Shoulder(&'static str),
}

fn kind_of(name: &str) -> Option<Kind> {
    Some(match name {
        "Left Thumbstick" | "Right Thumbstick" => Kind::Stick,
        "Direction Pad" => Kind::Arrows,
        "Button A" => Kind::Button("A"),
        "Button B" => Kind::Button("B"),
        "Button X" => Kind::Button("X"),
        "Button Y" => Kind::Button("Y"),
        "Left Shoulder" => Kind::Shoulder("L1"),
        "Right Shoulder" => Kind::Shoulder("R1"),
        "Left Trigger" => Kind::Shoulder("L2"),
        "Right Trigger" => Kind::Shoulder("R2"),
        _ => return None,
    })
}

/// Registers the two kinds of view.
pub(super) fn register() {
    let pad = view_class(PAD_VIEW, "UIView");
    methods(
        pad,
        &[
            ("pointInside:withEvent:", pad_point_inside as usize),
            ("layoutSubviews", place_parts as usize),
        ],
    );
    let part = view_class(PART_VIEW, "UIView");
    methods(
        part,
        &[
            ("pointInside:withEvent:", part_point_inside as usize),
            ("touchesBegan:withEvent:", touches_began as usize),
            ("touchesMoved:withEvent:", touches_moved as usize),
            ("touchesEnded:withEvent:", touches_ended as usize),
            ("touchesCancelled:withEvent:", touches_ended as usize),
        ],
    );
}

/// Draws `parts` over the game; what the fingers do goes to `controller`. Main thread only.
///
/// Parts already there stay as they are, so that a finger on one keeps holding it.
pub(crate) fn show(controller: Id, parts: &[Part]) {
    let pad = pad_of(controller);
    let wanted: Vec<(&Part, Kind)> = parts
        .iter()
        .filter(|part| !part.hidden)
        .filter_map(|part| kind_of(&part.name).map(|kind| (part, kind)))
        .collect();
    for part in view_state(pad).subviews.clone() {
        if !wanted.iter().any(|(other, _)| other.name == name_of(part)) {
            lift(part);
            set_shown(part, false);
        }
    }
    for (part, kind) in wanted {
        let there = view_state(pad)
            .subviews
            .iter()
            .copied()
            .find(|&view| name_of(view) == part.name);
        let view = there.unwrap_or_else(|| add(pad, &part.name, kind));
        property_set(view, FOLLOWS, u64::from(part.touchpad));
        draw_sign(view, kind, part.path);
        set_shown(view, true);
    }
    runtime::send(pad, "setNeedsLayout", &[]);
    show_newest();
}

/// Takes `controller`'s parts off the screen; what was held is let go. Main thread only.
pub(crate) fn hide(controller: Id) {
    let mut pads = pads();
    let Some(place) = pads.used.iter().position(|&(owner, _)| owner == controller) else {
        return;
    };
    let (_, pad) = pads.used.remove(place);
    drop(pads);
    view_state(pad).subviews.clone().into_iter().for_each(lift);
    property_set(pad, CONTROLLER, 0);
    show_newest();
    self::pads().spare.push(pad);
}

/// The view with `controller`'s parts, made or taken over from one that is gone.
fn pad_of(controller: Id) -> Id {
    let mut pads = pads();
    if let Some(&(_, pad)) = pads.used.iter().find(|&&(owner, _)| owner == controller) {
        return pad;
    }
    let spare = pads.spare.pop();
    drop(pads);
    let pad = spare.unwrap_or_else(|| new_view_named(PAD_VIEW, Rect::default()));
    property_set(pad, CONTROLLER, controller as u64);
    self::pads().used.push((controller, pad));
    pad
}

/// Puts the last controller's parts on the screen, in a window of their own above the game's.
fn show_newest() {
    static WINDOW: OnceLock<Id> = OnceLock::new();
    let newest = pads().used.last().map_or(0, |&(_, pad)| pad);
    let window = *WINDOW.get_or_init(|| new_view_named("UIWindow", screen_rect()));
    for other in view_state(window).subviews.clone() {
        if other != newest {
            runtime::send(other, "removeFromSuperview", &[]);
        }
    }
    if newest != 0 {
        place_upright(window, newest);
        runtime::send(window, "addSubview:", &[newest]);
    }
    set_overlay(if newest == 0 { 0 } else { window });
}

fn pads() -> MutexGuard<'static, Pads> {
    PADS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn set_shown(part: Id, shown: bool) {
    property_set(part, SHOWN, u64::from(shown));
    runtime::send(part, "setHidden:", &[usize::from(!shown)]);
}

/// The parts of a pad that are on the screen now.
fn shown_parts(pad: Id) -> Vec<Id> {
    let parts = &view_state(pad).subviews;
    parts
        .iter()
        .copied()
        .filter(|&part| get_flag(part, SHOWN, false))
        .collect()
}

fn add(pad: Id, name: &str, kind: Kind) -> Id {
    let view = new_view_named(
        PART_VIEW,
        Rect::new(0.0, 0.0, size_of(kind).width, size_of(kind).height),
    );
    property_set_object(view, NAME, string::make(name));
    draw(view, kind);
    runtime::send(pad, "addSubview:", &[view]);
    view
}

fn size_of(kind: Kind) -> Size {
    let square = |side| Size {
        width: side,
        height: side,
    };
    match kind {
        Kind::Stick | Kind::Arrows => square(STICK_SIDE),
        Kind::Button(_) => square(BUTTON_SIDE),
        Kind::Shoulder(_) => SHOULDER,
    }
}

/// The middle of every part on a screen of `area`, in the order of `names`.
fn middles(names: &[String], area: Size) -> Vec<Point> {
    let has = |name: &str| names.iter().any(|other| other == name);
    let narrow = area.width < NARROW_SCREEN;
    let margin = |wide: f64| if narrow { NARROW_MARGIN } else { wide };
    let stick_x = margin(STICK_MARGIN) + STICK_SIDE / 2.0;
    let round_buttons: Vec<&String> = names
        .iter()
        .filter(|name| matches!(kind_of(name), Some(Kind::Button(_))))
        .collect();
    let half = BUTTON_SPREAD + BUTTON_SIDE / 2.0;
    let mut buttons_x = area.width - margin(BUTTONS_MARGIN) - half;
    let mut buttons_y = area.height - BUTTONS_HEIGHT;
    let stick_y = area.height - STICK_HEIGHT;
    if has("Right Thumbstick") {
        // The stick has the corner: the buttons lie beside it, or above it on a screen held upright.
        let beside = area.width - stick_x - STICK_SIDE / 2.0 - GAP - half;
        if beside - half > stick_x + STICK_SIDE / 2.0 {
            buttons_x = beside;
        } else {
            buttons_y = stick_y - STICK_SIDE / 2.0 - GAP - half;
        }
    }
    let side_by_side = 2.0 * (margin(SHOULDER_MARGIN) + 2.0 * SHOULDER.width + GAP) + GAP <= area.width;
    let shoulder = |left: bool, second: bool| {
        let from_edge = margin(SHOULDER_MARGIN) + SHOULDER.width / 2.0;
        // The second one lies further in, or below the first where the screen is too narrow.
        let (inward, down) = match (second, side_by_side) {
            (false, _) => (0.0, 0.0),
            (true, true) => (SHOULDER.width + GAP, 0.0),
            (true, false) => (0.0, SHOULDER.height + GAP),
        };
        let along = from_edge + inward;
        Point {
            x: if left { along } else { area.width - along },
            y: SHOULDER_TOP + SHOULDER.height / 2.0 + down,
        }
    };
    let button = |name: &String| {
        let (across, down) = match (round_buttons.len(), name.as_str()) {
            (1, _) => (0.0, 0.0),
            (2, _) if round_buttons.iter().min() == Some(&name) => (-SLANT, SLANT),
            (2, _) => (SLANT, -SLANT),
            (_, "Button A") => (0.0, BUTTON_SPREAD),
            (_, "Button B") => (BUTTON_SPREAD, 0.0),
            (_, "Button X") => (-BUTTON_SPREAD, 0.0),
            _ => (0.0, -BUTTON_SPREAD),
        };
        Point {
            x: buttons_x + across,
            y: buttons_y + down,
        }
    };
    let place = |name: &String| match name.as_str() {
        "Left Thumbstick" | "Direction Pad" => Point { x: stick_x, y: stick_y },
        "Right Thumbstick" => Point {
            x: area.width - stick_x,
            y: stick_y,
        },
        "Left Shoulder" => shoulder(true, false),
        "Left Trigger" => shoulder(true, has("Left Shoulder")),
        "Right Shoulder" => shoulder(false, false),
        "Right Trigger" => shoulder(false, has("Right Shoulder")),
        _ => button(name),
    };
    names.iter().map(place).collect()
}

extern "C" fn place_parts(this: Id, _: Sel) {
    let parts = shown_parts(this);
    let names: Vec<String> = parts.iter().map(|&part| name_of(part)).collect();
    for (&part, middle) in parts.iter().zip(middles(&names, frame_size(this))) {
        send_struct(part, "setCenter:", middle);
    }
}

/// A view's size; none of these is turned or stretched inside its parent.
fn frame_size(view: Id) -> Size {
    view_state(view).frame.size
}

fn name_of(part: Id) -> String {
    string::get(get_id(part, NAME))
}

/// Draws a new part, all but the sign on a button.
fn draw(view: Id, kind: Kind) {
    match kind {
        Kind::Stick => {
            paint(view, RING);
            round(view, STICK_SIDE / 2.0);
            let edge = (STICK_SIDE - KNOB_SIDE) / 2.0;
            let knob = add_part(view, "UIView", Rect::new(edge, edge, KNOB_SIDE, KNOB_SIDE));
            paint(knob, KNOB);
            round(knob, KNOB_SIDE / 2.0);
            property_set(view, KNOB_VIEW, knob as u64);
        }
        Kind::Arrows => {
            paint(view, CLEAR);
            for (turn, key) in ARROWS.into_iter().enumerate() {
                property_set(view, key, draw_arrow(view, turn) as u64);
            }
        }
        Kind::Button(_) | Kind::Shoulder(_) => {
            paint(view, BUTTON);
            round(view, size_of(kind).height / 2.0);
        }
    }
}

/// Puts the letter on a button, or the game's own drawing, a `UIBezierPath`, if it has one.
fn draw_sign(view: Id, kind: Kind, path: Id) {
    let (letter, points) = match kind {
        Kind::Button(letter) => (letter, LETTER_SIZE),
        Kind::Shoulder(letter) => (letter, SHOULDER_LETTER_SIZE),
        Kind::Stick | Kind::Arrows => return,
    };
    let size = size_of(kind);
    let whole = Rect::new(0.0, 0.0, size.width, size.height);
    let place = if path == 0 { Rect::default() } else { bounds_of(path) };
    let drawn = [place.size.width, place.size.height]
        .iter()
        .all(|&length| length.is_finite() && length > 0.0);
    if get_id(view, LETTER_VIEW) == 0 {
        let label = kept_part(view, LETTER_VIEW, view, "UILabel");
        write(label, whole, letter, font(BOLD_FONT, points), LETTER);
    }
    runtime::send(get_id(view, LETTER_VIEW), "setHidden:", &[usize::from(drawn)]);
    let mut shape = get_id(view, DRAWING);
    if shape == 0 && drawn {
        shape = add_shape(view);
        property_set(view, DRAWING, shape as u64);
    }
    if shape != 0 {
        runtime::send(shape, "setHidden:", &[usize::from(!drawn)]);
    }
    if drawn {
        runtime::send(shape, "setPath:", &[runtime::send(path, "CGPath", &[])]);
        let middle = Point {
            x: whole.size.width / 2.0 - (place.origin.x + place.size.width / 2.0),
            y: whole.size.height / 2.0 - (place.origin.y + place.size.height / 2.0),
        };
        send_struct(shape, "setPosition:", middle);
    }
}

/// One arrow of the direction pad: 0 up, 1 right, 2 down, 3 left.
fn draw_arrow(pad: Id, turn: usize) -> Id {
    let (across, down) = [(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)][turn];
    let middle = (STICK_SIDE - ARROW_SIDE) / 2.0;
    let view = add_part(
        pad,
        "UIView",
        Rect::new(middle + across * middle, middle + down * middle, ARROW_SIDE, ARROW_SIDE),
    );
    paint(view, BUTTON);
    round(view, ARROW_SIDE / 4.0);
    let path = runtime::send(runtime::class_named("UIBezierPath"), "bezierPath", &[]);
    let center = ARROW_SIDE / 2.0;
    // The tip first, then the two corners behind it.
    for (index, (ahead, aside)) in [(0.8, 0.0), (-0.6, 1.0), (-0.6, -1.0)].into_iter().enumerate() {
        let point = Point {
            x: center + ARROW_POINT * (across * ahead - down * aside),
            y: center + ARROW_POINT * (down * ahead + across * aside),
        };
        send_struct(path, if index == 0 { "moveToPoint:" } else { "addLineToPoint:" }, point);
    }
    runtime::send(path, "closePath", &[]);
    runtime::send(add_shape(view), "setPath:", &[runtime::send(path, "CGPath", &[])]);
    view
}

/// Adds an empty drawing in the color of the letters.
fn add_shape(view: Id) -> Id {
    let shape = runtime::send(runtime::class_named("CAShapeLayer"), "layer", &[]);
    let color = runtime::send(colored(LETTER), "CGColor", &[]);
    runtime::send(shape, "setFillColor:", &[color]);
    runtime::send(runtime::send(view, "layer", &[]), "addSublayer:", &[shape]);
    shape
}

/// The box around a `UIBezierPath`.
fn bounds_of(path: Id) -> Rect {
    let selector = runtime::sel("bounds");
    runtime::imp_for(path, selector).map_or_else(Rect::default, |implementation| {
        // SAFETY: `bounds` of a path answers with a rectangle.
        let call: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(implementation) };
        call(path, selector)
    })
}

/// Whether a finger at `point`, in the part's own coordinates, is on it.
fn on_part(part: Id, point: Point) -> bool {
    let size = frame_size(part);
    let (across, down) = (point.x - size.width / 2.0, point.y - size.height / 2.0);
    if size.width == size.height {
        across.hypot(down) <= size.width / 2.0 + FINGER_MARGIN
    } else {
        across.abs() <= size.width / 2.0 + FINGER_MARGIN && down.abs() <= size.height / 2.0 + FINGER_MARGIN
    }
}

extern "C" fn part_point_inside(this: Id, _: Sel, point: Point, _event: Id) -> bool {
    on_part(this, point)
}

/// Touches beside the parts belong to the game.
extern "C" fn pad_point_inside(this: Id, _: Sel, point: Point, _event: Id) -> bool {
    shown_parts(this).into_iter().any(|part| {
        let frame = frame_of(part);
        let inside = Point {
            x: point.x - frame.origin.x,
            y: point.y - frame.origin.y,
        };
        on_part(part, inside)
    })
}

fn finger(part: Id, touches: Id) -> Point {
    touch::location_in(runtime::send(touches, "anyObject", &[]), part)
}

extern "C" fn touches_began(this: Id, _: Sel, touches: Id, _event: Id) {
    let point = finger(this, touches);
    let size = frame_size(this);
    let start = if get_flag(this, FOLLOWS, false) {
        point
    } else {
        Point {
            x: size.width / 2.0,
            y: size.height / 2.0,
        }
    };
    property_set(this, HELD, 1);
    property_set(this, START[0], start.x.to_bits());
    property_set(this, START[1], start.y.to_bits());
    match kind_of(&name_of(this)) {
        Some(Kind::Button(_) | Kind::Shoulder(_)) => press(this, true),
        _ => steer(this, point),
    }
}

extern "C" fn touches_moved(this: Id, _: Sel, touches: Id, _event: Id) {
    // Not when the part was let go under the finger, with its controller for one.
    if get_flag(this, HELD, false) && matches!(kind_of(&name_of(this)), Some(Kind::Stick | Kind::Arrows)) {
        steer(this, finger(this, touches));
    }
}

extern "C" fn touches_ended(this: Id, _: Sel, _touches: Id, _event: Id) {
    lift(this);
}

/// The finger left the part, if one was on it.
fn lift(part: Id) {
    if !get_flag(part, HELD, false) {
        return;
    }
    property_set(part, HELD, 0);
    match kind_of(&name_of(part)) {
        Some(Kind::Stick) => tell_stick(part, 0.0, 0.0),
        Some(Kind::Arrows) => tell_arrows(part, 0, 0),
        Some(_) => press(part, false),
        None => {}
    }
}

fn controller_of(part: Id) -> Id {
    get_id(view_state(part).superview, CONTROLLER)
}

fn press(part: Id, down: bool) {
    paint(part, if down { PRESSED } else { BUTTON });
    game_controller::update_button(controller_of(part), &name_of(part), f32::from(u8::from(down)), down);
}

fn steer(part: Id, point: Point) {
    let start = START.map(|key| property_get(part, key).map_or(0.0, f64::from_bits));
    let (across, down) = (point.x - start[0], point.y - start[1]);
    if kind_of(&name_of(part)) == Some(Kind::Arrows) {
        let (across, down) = arrows_for(across, down);
        tell_arrows(part, across, down);
    } else {
        let (across, down) = stick_for(across, down);
        tell_stick(part, across, down);
    }
}

/// How far a stick is over for a finger this far from its middle: -1 to 1 each way.
fn stick_for(across: f64, down: f64) -> (f64, f64) {
    let reach = across.hypot(down).max(STICK_REACH);
    (across / reach, down / reach)
}

/// Which arrows a finger this far from the middle presses: right and down count as 1.
fn arrows_for(across: f64, down: f64) -> (i32, i32) {
    if across.hypot(down) < PAD_REST {
        return (0, 0);
    }
    let least = across.abs().max(down.abs()) * PAD_SLANT;
    let way = |distance: f64| {
        if distance.abs() < least {
            0
        } else {
            distance.signum() as i32
        }
    };
    (way(across), way(down))
}

fn tell_stick(part: Id, across: f64, down: f64) {
    let middle = STICK_SIDE / 2.0;
    let place = Point {
        x: middle + across * STICK_REACH,
        y: middle + down * STICK_REACH,
    };
    send_struct(get_id(part, KNOB_VIEW), "setCenter:", place);
    // Up is positive on a controller.
    game_controller::update_dpad(controller_of(part), &name_of(part), across as f32, (0.0 - down) as f32);
}

fn tell_arrows(part: Id, across: i32, down: i32) {
    let held = [down < 0, across > 0, down > 0, across < 0];
    for (key, pressed) in ARROWS.into_iter().zip(held) {
        paint(get_id(part, key), if pressed { PRESSED } else { BUTTON });
    }
    game_controller::update_dpad(controller_of(part), &name_of(part), across as f32, -down as f32);
}
