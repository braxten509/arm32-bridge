//! `UIDatePicker`: wheels that choose a date, a time, both, or a count-down duration.
//!
//! Used by `super::register`. Uses `super::{control, control_parts, date_wheels, fonts, helpers}`,
//! `core_data::dates`, `services::extras`, `graphics::geometry`, `screens::touch`,
//! `shared::{object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: sizes and colours, `register`, the chosen time, drawing the wheels,
//! turning them by touch, and the Objective-C methods.
//!
//! Every picker style is drawn as wheels. A tap on a row or a drag turns one; a change the player
//! makes sends `UIControlEventValueChanged`, one the game makes does not.

use super::control::send_actions;
use super::control_parts::{color_or, kept_part, paint, round, view_init, write, VALUE_CHANGED};
use super::date_wheels::{columns, text, turned, Column, Mode};
use super::fonts::{font, SYSTEM_FONT};
use super::helpers::{frame_of, get_float, set_float, set_frame, view_class};
use crate::apple::core_data::dates::{date_seconds, unix_to_wall, wall_to_unix};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::touch;
use crate::apple::services::extras;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

const WIDTH: f64 = 320.0;
const HEIGHT: f64 = 216.0;
const ROW_HEIGHT: f64 = 32.0;
/// Rows drawn above and below the chosen one.
const ROWS_AROUND: i64 = 3;
const TEXT_SIZE: f64 = 21.0;
const BAND_CORNER: f64 = 7.0;
const BAND_INSET: f64 = 8.0;
const FADED_ALPHA: f64 = 0.45;
const TEXT_COLOR: [f64; 4] = [0.0, 0.0, 0.0, 1.0];
const BAND_COLOR: [f64; 4] = [0.463, 0.463, 0.502, 0.12];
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
const ROW_KEYS: [[&str; 7]; 4] = [
    ["row00", "row01", "row02", "row03", "row04", "row05", "row06"],
    ["row10", "row11", "row12", "row13", "row14", "row15", "row16"],
    ["row20", "row21", "row22", "row23", "row24", "row25", "row26"],
    ["row30", "row31", "row32", "row33", "row34", "row35", "row36"],
];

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
        ],
    );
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
    paint(band, BAND_COLOR);
    round(band, BAND_CORNER);
    let wheels = columns(mode(this));
    let value = wheel_value(this);
    let now = unix_to_wall(zone(this), extras::now_since_2001() + UNIX_AT_2001);
    let today = (now / SECONDS_PER_DAY).floor() as i64;
    let used: f64 = wheels.iter().map(|&(_, share)| share).sum();
    let mut x = size.width * (1.0 - used) / 2.0;
    for (wheel, keys) in ROW_KEYS.iter().enumerate() {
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
            let mut color = color_or(this, "textColor", TEXT_COLOR);
            if offset != 0 {
                color[3] *= FADED_ALPHA / offset.abs() as f64;
            }
            let top = middle + offset as f64 * ROW_HEIGHT;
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
    property_set(this, "pickerMode", mode as u64);
    refresh(this);
}

extern "C" fn date(this: Id, _: Sel) -> Id {
    extras::date_from_unix_seconds(chosen(this))
}

extern "C" fn set_date(this: Id, _: Sel, date: Id) {
    if date != 0 {
        store(this, date_seconds(date) + UNIX_AT_2001);
        refresh(this);
    }
}

extern "C" fn set_date_animated(this: Id, selector: Sel, date: Id, _animated: u8) {
    set_date(this, selector, date);
}

extern "C" fn set_minimum_date(this: Id, selector: Sel, date: Id) {
    set_minimum_value(this, selector, date);
    store(this, chosen(this));
    refresh(this);
}

extern "C" fn set_maximum_date(this: Id, selector: Sel, date: Id) {
    set_maximum_value(this, selector, date);
    store(this, chosen(this));
    refresh(this);
}

extern "C" fn count_down(this: Id, _: Sel) -> f64 {
    get_float(this, "countDown", SECONDS_PER_MINUTE)
}

extern "C" fn set_count_down(this: Id, _: Sel, seconds: f64) {
    // Whole minutes, up to 23 hours 59 minutes.
    let minutes = (seconds / SECONDS_PER_MINUTE).floor() * SECONDS_PER_MINUTE;
    set_float(this, "countDown", minutes.clamp(SECONDS_PER_MINUTE, LONGEST_COUNT_DOWN));
    refresh(this);
}

extern "C" fn minute_interval(this: Id, _: Sel) -> isize {
    property_get(this, "minuteInterval").map_or(1, |minutes| minutes as isize)
}

/// Only intervals that divide an hour evenly, up to 30, are taken.
extern "C" fn set_minute_interval(this: Id, _: Sel, minutes: isize) {
    if (1..=LARGEST_MINUTE_INTERVAL).contains(&minutes) && 60 % minutes == 0 {
        property_set(this, "minuteInterval", minutes as u64);
        refresh(this);
    }
}

extern "C" fn set_time_zone(this: Id, selector: Sel, zone: Id) {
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

/// Turns wheel `wheel` by `steps` rows.
fn turn(this: Id, wheel: usize, steps: i64) {
    let Some(&(column, _)) = columns(mode(this)).get(wheel) else {
        return;
    };
    // The morning/afternoon wheel has only two rows: further turns stop at the end.
    let steps = if column == Column::HalfOfDay {
        steps.signum()
    } else {
        steps
    };
    if let Some(value) = turned(column, wheel_value(this), steps, step_minutes(this)) {
        apply(this, value);
        refresh(this);
    }
}

extern "C" fn begin_tracking(this: Id, _: Sel, touch_object: Id, _event: Id) -> bool {
    let at = touch::location_in(touch_object, this);
    let wheel = wheel_at(this, at.x).unwrap_or(0);
    property_set(this, "draggedWheel", wheel as u64);
    set_float(this, "dragFrom", at.y);
    property_set(this, "wheelMoved", 0);
    set_float(this, "valueAtTouch", wheel_value(this));
    true
}

/// A row's height of drag turns the wheel by one row.
extern "C" fn continue_tracking(this: Id, _: Sel, touch_object: Id, _event: Id) -> bool {
    let at = touch::location_in(touch_object, this);
    let from = get_float(this, "dragFrom", at.y);
    let rows = ((from - at.y) / ROW_HEIGHT).trunc();
    if rows != 0.0 {
        set_float(this, "dragFrom", from - rows * ROW_HEIGHT);
        property_set(this, "wheelMoved", 1);
        turn(
            this,
            property_get(this, "draggedWheel").unwrap_or(0) as usize,
            rows as i64,
        );
    }
    true
}

extern "C" fn end_tracking(this: Id, _: Sel, touch_object: Id, event: Id) {
    if touch_object != 0 && property_get(this, "wheelMoved") == Some(0) {
        let at = touch::location_in(touch_object, this);
        let middle = (frame_of(this).size.height - ROW_HEIGHT) / 2.0;
        let rows = ((at.y - middle) / ROW_HEIGHT).floor() as i64;
        if rows != 0 {
            turn(this, property_get(this, "draggedWheel").unwrap_or(0) as usize, rows);
        }
    }
    if get_float(this, "valueAtTouch", 0.0) != wheel_value(this) {
        send_actions(this, VALUE_CHANGED, event);
    }
}
