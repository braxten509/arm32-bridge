//! `UIDatePicker`: wheels that choose a date, a time, both, or a count-down duration.
//!
//! Used by `super::register`. Uses `super::{control, control_parts, date_wheels, fonts, helpers,
//! scroll_motion, wheel_motion}`,
//! `core_data::dates`, `services::extras`, `graphics::geometry`, `screens::touch`,
//! `shared::{object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: sizes and colours, `register`, the chosen time, drawing the wheels,
//! turning them by touch, and the Objective-C methods.
//!
//! Every picker style is drawn as wheels. A tap on a row, a drag or a throw turns one, and the date
//! follows it. A change the player makes sends `UIControlEventValueChanged` once the wheel rests, one
//! the game makes does not.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use super::control::send_actions;
use super::control_parts::{color_or, kept_part, paint, round, view_init, write, VALUE_CHANGED};
use super::date_wheels::{columns, text, turned, Column, Mode};
use super::fonts::{font, SYSTEM_FONT};
use super::helpers::{frame_of, get_float, set_float, set_frame, view_class};
use super::scroll_motion::frame_delay;
use super::wheel_motion::{Ends, Motion};
use crate::apple::core_data::dates::{date_seconds, unix_to_wall, wall_to_unix};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::pictures;
use crate::apple::screens::touch;
use crate::apple::screens::traits::{shade, Shade};
use crate::apple::services::extras;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

const WIDTH: f64 = 320.0;
const HEIGHT: f64 = 216.0;
const ROW_HEIGHT: f64 = 32.0;
/// Rows drawn above and below the chosen one, enough while a wheel stands between two rows.
const ROWS_AROUND: i64 = 4;
const TEXT_SIZE: f64 = 21.0;
const BAND_CORNER: f64 = 7.0;
const BAND_INSET: f64 = 8.0;
const FADED_ALPHA: f64 = 0.45;
const TEXT_COLOR: Shade = ([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]);
const BAND_COLOR: Shade = ([0.463, 0.463, 0.502, 0.12], [0.463, 0.463, 0.502, 0.24]);
const UNIX_AT_2001: f64 = 978_307_200.0;
const SECONDS_PER_DAY: f64 = 86_400.0;
const SECONDS_PER_MINUTE: f64 = 60.0;
const LONGEST_COUNT_DOWN: f64 = 86_340.0;
const LARGEST_MINUTE_INTERVAL: isize = 30;
/// `UIDatePickerModeDateAndTime`, the default.
const DEFAULT_MODE: isize = 2;
/// `UIDatePickerStyleWheels`.
const WHEELS_STYLE: isize = 1;
/// Names of the label parts, one per wheel and drawn row.
const ROW_KEYS: [[&str; 9]; 4] = [
    [
        "row00", "row01", "row02", "row03", "row04", "row05", "row06", "row07", "row08",
    ],
    [
        "row10", "row11", "row12", "row13", "row14", "row15", "row16", "row17", "row18",
    ],
    [
        "row20", "row21", "row22", "row23", "row24", "row25", "row26", "row27", "row28",
    ],
    [
        "row30", "row31", "row32", "row33", "row34", "row35", "row36", "row37", "row38",
    ],
];
/// How far a wheel without ends turns in one go.
const FAR: isize = 10_000;

static TURNINGS: AtomicU64 = AtomicU64::new(0);
static TURNED: Mutex<Option<HashMap<Id, TurnedWheel>>> = Mutex::new(None);

/// The wheel of a picker the player turned last.
#[derive(Clone, Copy)]
struct TurnedWheel {
    wheel: usize,
    motion: Motion,
    /// Told apart from others by this, so that a clock of an older turning stops.
    number: u64,
    /// Rows the date already followed.
    followed: isize,
    ends: Ends,
    /// What the picker said when the finger came down.
    value_before: f64,
    ticking: bool,
}

/// Registers `UIDatePicker`.
pub(super) fn register() {
    let class = view_class("UIDatePicker", "UIControl");
    methods(
        class,
        &[
            ("initWithFrame:", init_with_frame as usize),
            ("sizeThatFits:", size_that_fits as usize),
            ("intrinsicContentSize", intrinsic_size as usize),
            ("layoutSubviews", layout as usize),
            ("datePickerMode", mode_number as usize),
            ("setDatePickerMode:", set_mode as usize),
            ("date", date as usize),
            ("setDate:", set_date as usize),
            ("setDate:animated:", set_date_animated as usize),
            ("minimumDate", minimum_date as usize),
            ("setMinimumDate:", set_minimum_date as usize),
            ("maximumDate", maximum_date as usize),
            ("setMaximumDate:", set_maximum_date as usize),
            ("countDownDuration", count_down as usize),
            ("setCountDownDuration:", set_count_down as usize),
            ("minuteInterval", minute_interval as usize),
            ("setMinuteInterval:", set_minute_interval as usize),
            ("locale", locale as usize),
            ("setLocale:", set_locale as usize),
            ("calendar", calendar as usize),
            ("setCalendar:", set_calendar as usize),
            ("timeZone", time_zone as usize),
            ("setTimeZone:", set_time_zone as usize),
            ("preferredDatePickerStyle", preferred_style as usize),
            ("setPreferredDatePickerStyle:", set_preferred_style as usize),
            ("datePickerStyle", style as usize),
            ("roundsToMinuteInterval", rounds as usize),
            ("setRoundsToMinuteInterval:", set_rounds as usize),
            ("tintColor", tint as usize),
            ("setTintColor:", set_tint as usize),
            ("beginTrackingWithTouch:withEvent:", begin_tracking as usize),
            ("continueTrackingWithTouch:withEvent:", continue_tracking as usize),
            ("endTrackingWithTouch:withEvent:", end_tracking as usize),
            ("cancelTrackingWithEvent:", cancel_tracking as usize),
        ],
    );
    runtime::on_object_finished(stand_still);
}

define_property!(minimum_date, set_minimum_value, "minimumDate", id, 0);
define_property!(maximum_date, set_maximum_value, "maximumDate", id, 0);
define_property!(locale, set_locale, "locale", id, 0);
define_property!(calendar, set_calendar, "calendar", id, 0);
define_property!(time_zone, set_time_zone_value, "timeZone", id, 0);
define_property!(preferred_style, set_preferred_style, "preferredStyle", isize, 0);
define_property!(rounds, set_rounds, "rounds", bool, true);
define_property!(tint, set_tint, "tintColor", id, 0);

/// The time zone the wheels are in: the picker's, else the calendar's, else the device's (0).
fn zone(this: Id) -> Id {
    match (time_zone(this, 0), calendar(this, 0)) {
        (0, 0) => 0,
        (0, own) => runtime::send(own, "timeZone", &[]),
        (own, _) => own,
    }
}

extern "C" fn mode_number(this: Id, _: Sel) -> isize {
    property_get(this, "pickerMode").map_or(DEFAULT_MODE, |mode| mode as isize)
}

fn mode(this: Id) -> Mode {
    Mode::from_number(mode_number(this, 0))
}

/// The chosen moment as seconds since 1970.
fn chosen(this: Id) -> f64 {
    get_float(this, "chosenUnix", 0.0)
}

/// What the wheels turn: the wall-clock time, or the duration when counting down.
fn wheel_value(this: Id) -> f64 {
    if mode(this) == Mode::CountDown {
        count_down(this, 0)
    } else {
        unix_to_wall(zone(this), chosen(this))
    }
}

fn step_minutes(this: Id) -> i64 {
    minute_interval(this, 0) as i64
}

/// Keeps a moment inside the picker's limits.
fn limited(this: Id, unix: f64) -> f64 {
    let limit = |date: Id| (date != 0).then(|| date_seconds(date) + UNIX_AT_2001);
    let (low, high) = (limit(minimum_date(this, 0)), limit(maximum_date(this, 0)));
    // With the limits the wrong way round, iOS ignores both.
    if low.zip(high).is_some_and(|(low, high)| low > high) {
        return unix;
    }
    unix.max(low.unwrap_or(unix)).min(high.unwrap_or(f64::INFINITY))
}

fn store(this: Id, unix: f64) {
    set_float(this, "chosenUnix", limited(this, unix));
}

/// Takes a new wheel position.
fn apply(this: Id, value: f64) {
    if mode(this) == Mode::CountDown {
        set_float(this, "countDown", value.clamp(SECONDS_PER_MINUTE, LONGEST_COUNT_DOWN));
    } else {
        store(this, wall_to_unix(zone(this), value));
    }
}

/// Builds or updates the labels of every wheel.
fn refresh(this: Id) {
    let body = kept_part(this, "pickerBody", this, "UIView");
    let size = frame_of(this).size;
    set_frame(body, Rect::new(0.0, 0.0, size.width, size.height));
    runtime::send(body, "setClipsToBounds:", &[1]);
    let middle = (size.height - ROW_HEIGHT) / 2.0;
    let band = kept_part(this, "pickerBand", body, "UIView");
    set_frame(
        band,
        Rect::new(BAND_INSET, middle, (size.width - 2.0 * BAND_INSET).max(0.0), ROW_HEIGHT),
    );
    paint(band, shade(BAND_COLOR));
    round(band, BAND_CORNER);
    let wheels = columns(mode(this));
    let value = wheel_value(this);
    let now = unix_to_wall(zone(this), extras::now_since_2001() + UNIX_AT_2001);
    let today = (now / SECONDS_PER_DAY).floor() as i64;
    let used: f64 = wheels.iter().map(|&(_, share)| share).sum();
    let mut x = size.width * (1.0 - used) / 2.0;
    let turned_wheel = with_turned(this, |turned| *turned);
    for (wheel, keys) in ROW_KEYS.iter().enumerate() {
        // How far this wheel stands past the row it chose.
        let past = turned_wheel
            .filter(|turned| turned.wheel == wheel)
            .map_or(0.0, |turned| turned.motion.place - turned.followed as f64);
        let column = wheels.get(wheel);
        let width = column.map_or(0.0, |&(_, share)| size.width * share);
        for (slot, key) in keys.iter().enumerate() {
            let offset = slot as i64 - ROWS_AROUND;
            let label = kept_part(this, key, body, "UILabel");
            let shown = column
                .and_then(|&(column, _)| {
                    turned(column, value, offset, step_minutes(this)).map(|row| text(column, row, today))
                })
                .unwrap_or_default();
            let mut color = color_or(this, "textColor", shade(TEXT_COLOR));
            let away = offset as f64 - past;
            // A row gets its full color as it comes to the middle.
            color[3] *= if away.abs() < 1.0 {
                1.0 - away.abs() * (1.0 - FADED_ALPHA)
            } else {
                FADED_ALPHA / away.abs()
            };
            let top = middle + away * ROW_HEIGHT;
            write(
                label,
                Rect::new(x, top, width, ROW_HEIGHT),
                &shown,
                font(SYSTEM_FONT, TEXT_SIZE),
                color,
            );
        }
        x += width;
    }
}

extern "C" fn init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    let frame = if frame.size.width > 0.0 && frame.size.height > 0.0 {
        frame
    } else {
        Rect::new(frame.origin.x, frame.origin.y, WIDTH, HEIGHT)
    };
    let this = view_init(this, frame);
    set_float(this, "chosenUnix", extras::now_since_2001() + UNIX_AT_2001);
    refresh(this);
    this
}

extern "C" fn size_that_fits(_this: Id, _: Sel, _size: Size) -> Size {
    Size {
        width: WIDTH,
        height: HEIGHT,
    }
}

extern "C" fn intrinsic_size(_this: Id, _: Sel) -> Size {
    Size {
        width: WIDTH,
        height: HEIGHT,
    }
}

extern "C" fn layout(this: Id, _: Sel) {
    refresh(this);
}

extern "C" fn set_mode(this: Id, _: Sel, mode: isize) {
    stand_still(this);
    property_set(this, "pickerMode", mode as u64);
    refresh(this);
}

extern "C" fn date(this: Id, _: Sel) -> Id {
    extras::date_from_unix_seconds(chosen(this))
}

extern "C" fn set_date(this: Id, _: Sel, date: Id) {
    if date != 0 {
        stand_still(this);
        store(this, date_seconds(date) + UNIX_AT_2001);
        refresh(this);
    }
}

extern "C" fn set_date_animated(this: Id, selector: Sel, date: Id, _animated: u8) {
    set_date(this, selector, date);
}

extern "C" fn set_minimum_date(this: Id, selector: Sel, date: Id) {
    stand_still(this);
    set_minimum_value(this, selector, date);
    store(this, chosen(this));
    refresh(this);
}

extern "C" fn set_maximum_date(this: Id, selector: Sel, date: Id) {
    stand_still(this);
    set_maximum_value(this, selector, date);
    store(this, chosen(this));
    refresh(this);
}

extern "C" fn count_down(this: Id, _: Sel) -> f64 {
    get_float(this, "countDown", SECONDS_PER_MINUTE)
}

extern "C" fn set_count_down(this: Id, _: Sel, seconds: f64) {
    if !seconds.is_finite() {
        return;
    }
    // Whole minutes, up to 23 hours 59 minutes.
    let minutes = (seconds / SECONDS_PER_MINUTE).floor() * SECONDS_PER_MINUTE;
    stand_still(this);
    set_float(this, "countDown", minutes.clamp(SECONDS_PER_MINUTE, LONGEST_COUNT_DOWN));
    refresh(this);
}

extern "C" fn minute_interval(this: Id, _: Sel) -> isize {
    property_get(this, "minuteInterval").map_or(1, |minutes| minutes as isize)
}

/// Only intervals that divide an hour evenly, up to 30, are taken.
extern "C" fn set_minute_interval(this: Id, _: Sel, minutes: isize) {
    if (1..=LARGEST_MINUTE_INTERVAL).contains(&minutes) && 60 % minutes == 0 {
        stand_still(this);
        property_set(this, "minuteInterval", minutes as u64);
        refresh(this);
    }
}

extern "C" fn set_time_zone(this: Id, selector: Sel, zone: Id) {
    stand_still(this);
    set_time_zone_value(this, selector, zone);
    refresh(this);
}

extern "C" fn style(_this: Id, _: Sel) -> isize {
    WHEELS_STYLE
}

/// The wheel under a point `across` the picker.
fn wheel_at(this: Id, across: f64) -> Option<usize> {
    let width = frame_of(this).size.width;
    let wheels = columns(mode(this));
    let used: f64 = wheels.iter().map(|&(_, share)| share).sum();
    let mut right = width * (1.0 - used) / 2.0;
    wheels.iter().position(|&(_, share)| {
        right += width * share;
        across < right
    })
}

/// Runs `action` on the wheel the player turned last. It must not send messages: the table is locked.
fn with_turned<Output>(picker: Id, action: impl FnOnce(&mut TurnedWheel) -> Output) -> Option<Output> {
    let mut all = TURNED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    all.as_mut().and_then(|all| all.get_mut(&picker)).map(action)
}

/// Ends any turning at once, where the picker's date is.
fn stand_still(picker: Id) {
    let mut all = TURNED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(all) = all.as_mut() {
        all.remove(&picker);
    }
}

/// How far a wheel can be turned from where it is.
fn ends_of(this: Id, column: Column) -> Ends {
    let reaches = |steps: i64| turned(column, wheel_value(this), steps, step_minutes(this)).is_some();
    let end = |way: isize| match column {
        // The morning/afternoon wheel has only two rows.
        Column::HalfOfDay => way * isize::from(reaches(way as i64)),
        _ => way * FAR,
    };
    (end(-1), end(1))
}

/// Lets the date follow its wheel, and the wheel stop where the date can't go on.
fn follow(this: Id) {
    let Some((wheel, steps)) = with_turned(this, |turned| {
        let row = turned.motion.place.round() as isize;
        let steps = row - turned.followed;
        turned.followed = row;
        (turned.wheel, steps)
    }) else {
        return;
    };
    if let Some(&(column, _)) = columns(mode(this)).get(wheel).filter(|_| steps != 0) {
        let before = wheel_value(this);
        let wanted = turned(column, before, steps as i64, step_minutes(this));
        if let Some(value) = wanted {
            apply(this, value);
        }
        let reached = wheel_value(this);
        if wanted.is_none_or(|wanted| (wanted - reached).abs() > 1.0) {
            with_turned(this, |turned| {
                // It shows the last date there is, wherever between that is.
                if reached == before {
                    turned.followed -= steps;
                }
                turned.motion.stop_on(turned.followed);
            });
        }
    }
    refresh(this);
    pictures::draw_soon();
}

extern "C" fn begin_tracking(this: Id, _: Sel, touch_object: Id, _event: Id) -> bool {
    let at = touch::location_in(touch_object, this);
    let Some(wheel) = wheel_at(this, at.x) else {
        return false;
    };
    let Some(&(column, _)) = columns(mode(this)).get(wheel) else {
        return false;
    };
    let now = run_loop::media_time();
    if with_turned(this, |turned| turned.wheel) != Some(wheel) {
        // Another wheel that still turned is where it was going at once.
        with_turned(this, |turned| {
            if let Some(row) = turned.motion.goal() {
                turned.motion.stand_on(row);
            }
        });
        follow(this);
        tell_if_changed(this);
        let turned = TurnedWheel {
            wheel,
            number: TURNINGS.fetch_add(1, Ordering::Relaxed),
            motion: Motion::default(),
            followed: 0,
            ends: (0, 0),
            value_before: wheel_value(this),
            ticking: false,
        };
        let mut all = TURNED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        all.get_or_insert_with(HashMap::new).insert(this, turned);
    }
    let (low, high) = ends_of(this, column);
    with_turned(this, |turned| {
        turned.ends = (turned.followed + low, turned.followed + high);
        turned.motion.touch(at.y, now);
    });
    true
}

extern "C" fn continue_tracking(this: Id, _: Sel, touch_object: Id, _event: Id) -> bool {
    let at = touch::location_in(touch_object, this);
    let now = run_loop::media_time();
    with_turned(this, |turned| turned.motion.drag(at.y, ROW_HEIGHT, turned.ends, now));
    follow(this);
    true
}

extern "C" fn end_tracking(this: Id, selector: Sel, touch_object: Id, event: Id) {
    if touch_object == 0 {
        cancel_tracking(this, selector, event);
        return;
    }
    let at = touch::location_in(touch_object, this);
    let middle = frame_of(this).size.height / 2.0;
    let now = run_loop::media_time();
    with_turned(this, |turned| {
        turned.motion.let_go(at.y, middle, ROW_HEIGHT, turned.ends, now);
    });
    keep_turning(this);
}

extern "C" fn cancel_tracking(this: Id, _: Sel, _event: Id) {
    let now = run_loop::media_time();
    with_turned(this, |turned| turned.motion.cancel(turned.ends, now));
    keep_turning(this);
}

/// Starts the picker's clock, unless it already runs or nothing turns.
fn keep_turning(this: Id) {
    let starts = with_turned(this, |turned| {
        let starts = !turned.ticking && turned.motion.is_turning();
        turned.ticking |= starts;
        starts
    });
    if starts == Some(true) {
        next_turn(this);
    }
}

fn next_turn(this: Id) {
    let number = with_turned(this, |turned| turned.number);
    // The clock holds the picker, so it cannot be gone when it strikes.
    runtime::send(this, "retain", &[]);
    let strike = move || {
        if number.is_none() || with_turned(this, |turned| turned.number) != number {
            runtime::send(this, "release", &[]);
            return;
        }
        let now = run_loop::media_time();
        let rested = with_turned(this, |turned| turned.motion.step(now).is_some());
        follow(this);
        let goes_on = with_turned(this, |turned| {
            turned.ticking = turned.motion.is_turning();
            turned.ticking
        });
        if goes_on == Some(true) {
            next_turn(this);
        }
        if rested == Some(true) {
            tell_if_changed(this);
        }
        runtime::send(this, "release", &[]);
    };
    run_loop::post_after(frame_delay(), Box::new(strike));
}

/// Tells the game once a wheel the player turned has come to rest somewhere else.
fn tell_if_changed(this: Id) {
    let value = wheel_value(this);
    let before = with_turned(this, |turned| std::mem::replace(&mut turned.value_before, value));
    if before.is_some_and(|before| before != value) {
        send_actions(this, VALUE_CHANGED, 0);
    }
}
