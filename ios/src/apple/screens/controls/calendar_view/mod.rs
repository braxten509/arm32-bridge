//! `UICalendarView`: a month of days, with decorations and choosing of days and weeks.
//!
//! Used by `controls::register`. Uses `controls`, `core_data`, `graphics`, `shared` and
//! `apple_objects::runtime`.
//!
//! `days` does the date arithmetic, `drawing` draws the month, `selections` and `decorations` are the classes
//! the app gives the view. Swiping and the arrows go to other months.
//!
//! Main parts, in order: `register`, the settings, and the user's taps and swipes.

mod days;
mod decorations;
mod drawing;
mod selections;

use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls::helpers::{get_id, reads_leftwards, super_init_frame, view_class};
use crate::apple::shared::counted;
use crate::apple::shared::object::{methods, register_protocol_methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const WIDTH: f64 = 320.0;
const HEIGHT: f64 = 340.0;
/// `UIGestureRecognizerStateEnded`.
const ENDED: usize = 3;
/// How far a finger goes sideways to turn the page.
const SWIPE: f64 = 40.0;

pub(super) fn register() {
    register_protocol_methods(
        "UICalendarViewDelegate",
        &[],
        &[
            ("calendarView:decorationForDateComponents:", "@@:@@"),
            ("calendarView:didChangeVisibleDateComponentsFrom:", "v@:@@"),
        ],
    );
    register_protocol_methods(
        "UICalendarSelectionSingleDateDelegate",
        &[("dateSelection:didSelectDate:", "v@:@@")],
        &[("dateSelection:canSelectDate:", "B@:@@")],
    );
    register_protocol_methods(
        "UICalendarSelectionMultiDateDelegate",
        &[
            ("multiDateSelection:didSelectDate:", "v@:@@"),
            ("multiDateSelection:didDeselectDate:", "v@:@@"),
        ],
        &[
            ("multiDateSelection:canSelectDate:", "B@:@@"),
            ("multiDateSelection:canDeselectDate:", "B@:@@"),
        ],
    );
    register_protocol_methods(
        "UICalendarSelectionWeekOfYearDelegate",
        &[("weekOfYearSelection:didSelectWeekOfYear:", "v@:@@")],
        &[("weekOfYearSelection:canSelectWeekOfYear:", "B@:@@")],
    );
    decorations::register();
    selections::register();
    let view = view_class("UICalendarView", "UIView");
    methods(
        view,
        &[
            ("initWithFrame:", init as usize),
            ("layoutSubviews", layout as usize),
            ("tintColorDidChange", layout as usize),
            ("sizeThatFits:", size_that_fits as usize),
            ("intrinsicContentSize", intrinsic as usize),
            ("calendar", calendar as usize),
            ("setCalendar:", set_calendar as usize),
            ("locale", locale as usize),
            ("setLocale:", set_locale as usize),
            ("timeZone", time_zone as usize),
            ("setTimeZone:", set_time_zone as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("visibleDateComponents", visible as usize),
            ("setVisibleDateComponents:", set_visible as usize),
            ("setVisibleDateComponents:animated:", set_visible_animated as usize),
            ("availableDateRange", range as usize),
            ("setAvailableDateRange:", set_range as usize),
            ("selectionBehavior", selection as usize),
            ("setSelectionBehavior:", set_selection as usize),
            ("fontDesign", design as usize),
            ("setFontDesign:", set_design as usize),
            ("wantsDateDecorations", wants as usize),
            ("setWantsDateDecorations:", set_wants as usize),
            ("reloadDecorationsForDateComponents:animated:", reload as usize),
            ("gamebridgeDayTapped:", day_tapped as usize),
            ("gamebridgeMonthTapped:", month_tapped as usize),
            ("gamebridgeToggleMonths:", toggle_months as usize),
            ("gamebridgePreviousMonth:", previous as usize),
            ("gamebridgeNextMonth:", next as usize),
            ("gamebridgeSwiped:", swiped as usize),
        ],
    );
}

extern "C" fn init(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIView", frame);
    let pan = runtime::send(runtime::class_named("UIPanGestureRecognizer"), "alloc", &[]);
    let pan = runtime::send(
        pan,
        "initWithTarget:action:",
        &[this, runtime::sel("gamebridgeSwiped:")],
    );
    runtime::send(this, "addGestureRecognizer:", &[pan]);
    counted::release(pan);
    drawing::draw(this);
    this
}

extern "C" fn layout(this: Id, _: Sel) {
    drawing::draw(this);
}

extern "C" fn size_that_fits(_this: Id, _: Sel, size: Size) -> Size {
    Size {
        width: size.width.max(WIDTH),
        height: HEIGHT,
    }
}

extern "C" fn intrinsic(_this: Id, _: Sel) -> Size {
    Size {
        width: WIDTH,
        height: HEIGHT,
    }
}

// ----- Settings -----

/// The view's calendar: the one it was given, else the user's.
pub(super) fn calendar_of(view: Id) -> Id {
    let own = get_id(view, "calendarObject");
    if own != 0 {
        return own;
    }
    let current = runtime::send(runtime::class_named("NSCalendar"), "currentCalendar", &[]);
    property_set_object(view, "calendarObject", current);
    current
}

extern "C" fn calendar(this: Id, _: Sel) -> Id {
    calendar_of(this)
}

extern "C" fn set_calendar(this: Id, _: Sel, value: Id) {
    let own = match value {
        0 => 0,
        value => runtime::send(value, "copy", &[]),
    };
    property_set_object(this, "calendarObject", own);
    counted::release(own);
    drawing::draw(this);
}

extern "C" fn locale(this: Id, _: Sel) -> Id {
    match get_id(this, "locale") {
        0 => runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[]),
        own => own,
    }
}

extern "C" fn set_locale(this: Id, _: Sel, value: Id) {
    property_set_object(this, "locale", value);
    drawing::draw(this);
}

extern "C" fn time_zone(this: Id, _: Sel) -> Id {
    runtime::send(calendar_of(this), "timeZone", &[])
}

extern "C" fn set_time_zone(this: Id, _: Sel, zone: Id) {
    if zone != 0 {
        runtime::send(calendar_of(this), "setTimeZone:", &[zone]);
        drawing::draw(this);
    }
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, value: Id) {
    property_set(this, "delegate", value as u64);
    drawing::draw(this);
}

extern "C" fn visible(this: Id, _: Sel) -> Id {
    days::components_of_day(calendar_of(this), drawing::shown_month(this))
}

extern "C" fn set_visible(this: Id, _: Sel, components: Id) {
    let kind = days::kind(calendar_of(this));
    if let Some(day) = days::day_of_components(kind, components) {
        drawing::show(this, day);
    }
}

extern "C" fn set_visible_animated(this: Id, selector: Sel, components: Id, _animated: u8) {
    set_visible(this, selector, components);
}

extern "C" fn range(this: Id, _: Sel) -> Id {
    get_id(this, "availableDateRange")
}

extern "C" fn set_range(this: Id, _: Sel, interval: Id) {
    property_set_object(this, "availableDateRange", interval);
    drawing::show(this, drawing::shown_month(this));
}

extern "C" fn selection(this: Id, _: Sel) -> Id {
    get_id(this, "selectionBehavior")
}

extern "C" fn set_selection(this: Id, _: Sel, value: Id) {
    let old = get_id(this, "selectionBehavior");
    if old != 0 && old != value {
        property_set(old, "calendarView", 0);
    }
    property_set_object(this, "selectionBehavior", value);
    if value != 0 {
        property_set(value, "calendarView", this as u64);
    }
    drawing::draw(this);
}

extern "C" fn design(this: Id, _: Sel) -> Id {
    get_id(this, "fontDesign")
}

extern "C" fn set_design(this: Id, _: Sel, value: Id) {
    property_set_object(this, "fontDesign", value);
    drawing::draw(this);
}

extern "C" fn wants(this: Id, _: Sel) -> bool {
    property_get(this, "wantsDateDecorations") != Some(0)
}

extern "C" fn set_wants(this: Id, _: Sel, value: bool) {
    property_set(this, "wantsDateDecorations", value.into());
    drawing::draw(this);
}

/// Every drawing asks the delegate anew, so drawing again reloads.
extern "C" fn reload(this: Id, _: Sel, _days: Id, _animated: u8) {
    drawing::draw(this);
}

// ----- Taps and swipes -----

extern "C" fn day_tapped(this: Id, _: Sel, sender: Id) {
    if let Some(day) = property_get(sender, "calendarDay") {
        selections::choose(get_id(this, "selectionBehavior"), calendar_of(this), day as i64);
        drawing::draw(this);
    }
}

extern "C" fn month_tapped(this: Id, _: Sel, sender: Id) {
    let month = property_get(sender, "calendarMonth").unwrap_or(1) as i64;
    let kind = days::kind(calendar_of(this));
    let date = days::date_of(kind, drawing::shown_month(this));
    property_set(this, "pickingMonth", 0);
    drawing::show(this, days::day_number(kind, date.era, date.year, month, 1));
}

extern "C" fn toggle_months(this: Id, _: Sel, _sender: Id) {
    let picking = property_get(this, "pickingMonth").is_some_and(|value| value != 0);
    property_set(this, "pickingMonth", (!picking).into());
    drawing::draw(this);
}

/// The arrows go a month, or a year while months are being picked.
fn step(this: Id, by: i64) {
    let kind = days::kind(calendar_of(this));
    let picking = property_get(this, "pickingMonth").is_some_and(|value| value != 0);
    let months = if picking { 12 * by } else { by };
    drawing::show(this, days::month_start(kind, drawing::shown_month(this), months));
}

extern "C" fn previous(this: Id, _: Sel, _sender: Id) {
    step(this, -1);
}

extern "C" fn next(this: Id, _: Sel, _sender: Id) {
    step(this, 1);
}

extern "C" fn swiped(this: Id, _: Sel, recognizer: Id) {
    if runtime::send(recognizer, "state", &[]) != ENDED {
        return;
    }
    let selector = runtime::sel("translationInView:");
    let Some(found) = runtime::imp_for(recognizer, selector) else {
        return;
    };
    // SAFETY: `-translationInView:` answers a point.
    let ask: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(found) };
    let moved = ask(recognizer, selector, this);
    if moved.x.abs() > SWIPE && moved.x.abs() > moved.y.abs() {
        let forward = (moved.x < 0.0) != reads_leftwards(this);
        step(this, if forward { 1 } else { -1 });
    }
}
