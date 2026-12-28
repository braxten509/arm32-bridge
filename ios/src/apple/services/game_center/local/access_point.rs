//! `GKAccessPoint` of the signed-in player: the round button in a corner, and what triggers open.
//!
//! Used by `super::start`. Uses `super::banner` for our layer over the game, `super::screens` for what
//! opens, `shared::{object, properties}` and the run loop.
//!
//! An active access point shows the button in the corner the game chose; a tap opens the dashboard.
//!
//! Main parts, in order: `install`, showing the button, what the game asks about it, and the triggers.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::banner::{self, label, layer, new_view, round};
use super::screens::{self, ACHIEVEMENTS, CHALLENGES, DEFAULT_STATE, LEADERBOARDS, PROFILE};
use crate::apple::core_data::run_loop::later::later;
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::layers::send_struct;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release};

const SIDE: f64 = 44.0;
const EDGE: f64 = 8.0;
/// Room for the status bar above and the home bar below.
const TOP: f64 = 44.0;
const BOTTOM: f64 = 28.0;
const COLOR: [f64; 4] = [0.35, 0.34, 0.84, 0.92];
/// `GKAccessPointLocation`: the right side is odd, the bottom is 2 and 3.
const RIGHT: isize = 1;
const LOWER: isize = 2;
/// `UIControlEventTouchUpInside`.
const TAPPED: usize = 1 << 6;
const CENTER: usize = 1;

/// The button on the screen, or 0.
static BUTTON: AtomicUsize = AtomicUsize::new(0);

pub(super) fn install() {
    methods(
        runtime::class_named("GKAccessPoint"),
        &[
            ("setActive:", set_active as usize),
            ("setLocation:", set_location as usize),
            ("isVisible", is_visible as usize),
            ("isPresentingGameCenter", is_presenting as usize),
            ("frameInScreenCoordinates", frame as usize),
            ("gamebridgeAccessPointTapped", tapped as usize),
            ("triggerAccessPointWithHandler:", dashboard as usize),
            ("triggerAccessPointWithState:handler:", state as usize),
            ("triggerAccessPointWithAchievementID:handler:", achievement as usize),
            ("triggerAccessPointWithLeaderboardSetID:handler:", board_set as usize),
            (
                "triggerAccessPointWithLeaderboardID:playerScope:timeScope:handler:",
                board as usize,
            ),
            ("triggerAccessPointWithPlayer:handler:", profile as usize),
            ("triggerAccessPointForChallengesWithHandler:", challenges as usize),
            ("triggerAccessPointForFriendingWithHandler:", dashboard as usize),
            ("triggerAccessPointForPlayTogetherWithHandler:", dashboard as usize),
            ("triggerAccessPointForArcadeWithHandler:", dashboard as usize),
            (
                "triggerAccessPointWithChallengeDefinitionID:handler:",
                challenge as usize,
            ),
            ("triggerAccessPointWithGameActivity:handler:", dashboard_after as usize),
            (
                "triggerAccessPointWithGameActivityDefinitionID:handler:",
                dashboard_after as usize,
            ),
        ],
    );
}

fn location_of(point: Id) -> isize {
    property_get(point, "location").map_or(RIGHT, |location| location as isize)
}

/// Puts the button where the access point says, or takes it away. Main thread only.
fn refresh(point: Id) {
    let old = BUTTON.swap(0, Ordering::SeqCst);
    if old != 0 {
        runtime::send(old, "removeFromSuperview", &[]);
        counted::release(old);
    }
    if property_get(point, "active").unwrap_or(0) == 0 {
        banner::tidy();
        return;
    }
    let layer = layer();
    let room = ask::<Rect>(layer, "bounds").size;
    let location = location_of(point);
    let x = if location & RIGHT != 0 {
        room.width - SIDE - EDGE
    } else {
        EDGE
    };
    let y = if location & LOWER != 0 {
        room.height - SIDE - BOTTOM
    } else {
        TOP
    };
    let button = new_view("UIControl", Rect::new(x, y, SIDE, SIDE));
    round(button, SIDE / 2.0, COLOR);
    let star = label(
        button,
        Rect::new(0.0, 0.0, SIDE, SIDE),
        "★",
        "Helvetica",
        24.0,
        [1.0; 4],
    );
    runtime::send(star, "setTextAlignment:", &[CENTER]);
    let action = runtime::sel("gamebridgeAccessPointTapped") as usize;
    runtime::send(button, "addTarget:action:forControlEvents:", &[point, action, TAPPED]);
    send_struct(button, "setFrame:", Rect::new(x, y, SIDE, SIDE));
    runtime::send(layer, "addSubview:", &[button]);
    BUTTON.store(button, Ordering::SeqCst);
}

/// Hides the button while a Game Center screen is up, and shows it again after. Main thread only.
pub(super) fn cover(covered: bool) {
    let button = BUTTON.load(Ordering::SeqCst);
    if button != 0 {
        runtime::send(button, "setHidden:", &[usize::from(covered)]);
    }
}

fn refresh_later(point: Id) {
    later(move || refresh(point));
}

extern "C" fn set_active(this: Id, _: Sel, active: u8) {
    property_set(this, "active", u64::from(active != 0));
    refresh_later(this);
}

extern "C" fn set_location(this: Id, _: Sel, location: isize) {
    property_set(this, "location", location as u64);
    refresh_later(this);
}

extern "C" fn is_visible(this: Id, _: Sel) -> bool {
    property_get(this, "active").unwrap_or(0) != 0 && !screens::presenting()
}

extern "C" fn is_presenting(_: Id, _: Sel) -> bool {
    screens::presenting()
}

extern "C" fn frame(_: Id, _: Sel) -> Rect {
    match BUTTON.load(Ordering::SeqCst) {
        0 => Rect::new(0.0, 0.0, 0.0, 0.0),
        button => ask::<Rect>(button, "frame"),
    }
}

extern "C" fn tapped(_: Id, _: Sel) {
    screens::present(&[("viewState", DEFAULT_STATE as u64)], &[], 0);
}

/// Opens a screen on the main thread; `handler` is called once it is up.
fn open(values: Vec<(&'static str, u64)>, name: Option<(&'static str, Id)>, handler: usize) {
    let handler = if handler == 0 {
        0
    } else {
        block_copy(handler as *mut _) as usize
    };
    if let Some((_, name)) = name {
        counted::keep(name);
    }
    later(move || {
        screens::present(&values, name.as_slice(), handler);
        if let Some((_, name)) = name {
            counted::release(name);
        }
        if handler != 0 {
            block_release(handler as *mut _);
        }
    });
}

fn open_state(state: isize, handler: usize) {
    open(vec![("viewState", state as u64)], None, handler);
}

extern "C" fn dashboard(_: Id, _: Sel, handler: usize) {
    open_state(DEFAULT_STATE, handler);
}

extern "C" fn dashboard_after(_: Id, _: Sel, _what: Id, handler: usize) {
    open_state(DEFAULT_STATE, handler);
}

extern "C" fn state(_: Id, _: Sel, state: isize, handler: usize) {
    open_state(state, handler);
}

extern "C" fn challenges(_: Id, _: Sel, handler: usize) {
    open_state(CHALLENGES, handler);
}

extern "C" fn challenge(_: Id, _: Sel, _identifier: Id, handler: usize) {
    open_state(CHALLENGES, handler);
}

extern "C" fn achievement(_: Id, _: Sel, identifier: Id, handler: usize) {
    let values = vec![("viewState", ACHIEVEMENTS as u64)];
    open(values, Some(("achievementID", identifier)), handler);
}

extern "C" fn board_set(_: Id, _: Sel, identifier: Id, handler: usize) {
    let values = vec![("viewState", LEADERBOARDS as u64)];
    open(values, Some(("leaderboardSetID", identifier)), handler);
}

extern "C" fn board(_: Id, _: Sel, identifier: Id, _players: isize, _time: isize, handler: usize) {
    let values = vec![("viewState", LEADERBOARDS as u64)];
    open(values, Some(("category", identifier)), handler);
}

extern "C" fn profile(_: Id, _: Sel, _player: Id, handler: usize) {
    open_state(PROFILE, handler);
}
