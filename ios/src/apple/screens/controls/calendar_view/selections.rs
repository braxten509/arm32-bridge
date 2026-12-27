//! `UICalendarSelection` and its single-date, multi-date and week-of-year kinds.
//!
//! Used by `super` and `super::drawing`. Uses `super::days`, `core_data::{collections, dates}`,
//! `controls::helpers`, `shared::{counted, object, properties}` and `apple_objects::runtime`.
//!
//! A selection belongs to the view that was given it; choosing there asks and tells its delegate, and a
//! choice the app makes only draws the view again.
//!
//! Main parts, in order: `register`, the app's methods, what is chosen, and taps.

use super::days;
use crate::apple::core_data::collections;
use crate::apple::core_data::dates::week_of_year;
use crate::apple::screens::controls::helpers::{get_id, tell};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const SINGLE: &str = "UICalendarSelectionSingleDate";
const MULTIPLE: &str = "UICalendarSelectionMultiDate";
const WEEK: &str = "UICalendarSelectionWeekOfYear";

pub(super) fn register() {
    let base = define_class("UICalendarSelection", "NSObject", 8);
    methods(base, &[("updateSelectableDates", update as usize)]);
    for name in [SINGLE, MULTIPLE, WEEK] {
        let class = define_class(name, "UICalendarSelection", 8);
        methods(
            class,
            &[("initWithDelegate:", init as usize), ("delegate", delegate as usize)],
        );
    }
    methods(
        runtime::class_named(SINGLE),
        &[
            ("selectedDate", selected_date as usize),
            ("setSelectedDate:", set_selected_date as usize),
            ("setSelectedDate:animated:", set_selected_date_animated as usize),
        ],
    );
    methods(
        runtime::class_named(MULTIPLE),
        &[
            ("selectedDates", selected_dates as usize),
            ("setSelectedDates:", set_selected_dates as usize),
            ("setSelectedDates:animated:", set_selected_dates_animated as usize),
        ],
    );
    methods(
        runtime::class_named(WEEK),
        &[
            ("selectedWeekOfYear", selected_week as usize),
            ("setSelectedWeekOfYear:", set_selected_week as usize),
            ("setSelectedWeekOfYear:animated:", set_selected_week_animated as usize),
        ],
    );
}

// ----- The app's methods -----

/// Draws the view that holds this selection again.
fn redraw(this: Id) {
    let view = get_id(this, "calendarView");
    if view != 0 {
        super::drawing::draw(view);
    }
}

extern "C" fn update(this: Id, _: Sel) {
    redraw(this);
}

extern "C" fn init(this: Id, _: Sel, delegate: Id) -> Id {
    property_set(this, "delegate", delegate as u64);
    this
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn selected_date(this: Id, _: Sel) -> Id {
    get_id(this, "selectedDate")
}

fn keep_copy(this: Id, key: &'static str, value: Id) {
    let own = match value {
        0 => 0,
        value => runtime::send(value, "copy", &[]),
    };
    property_set_object(this, key, own);
    crate::apple::shared::counted::release(own);
}

extern "C" fn set_selected_date(this: Id, _: Sel, date: Id) {
    keep_copy(this, "selectedDate", date);
    redraw(this);
}

extern "C" fn set_selected_date_animated(this: Id, selector: Sel, date: Id, _animated: u8) {
    set_selected_date(this, selector, date);
}

fn dates_of(this: Id) -> Vec<Id> {
    collections::array_items(get_id(this, "selectedDates"))
}

extern "C" fn selected_dates(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&dates_of(this))
}

extern "C" fn set_selected_dates(this: Id, _: Sel, dates: Id) {
    keep_copy(this, "selectedDates", dates);
    redraw(this);
}

extern "C" fn set_selected_dates_animated(this: Id, selector: Sel, dates: Id, _animated: u8) {
    set_selected_dates(this, selector, dates);
}

extern "C" fn selected_week(this: Id, _: Sel) -> Id {
    get_id(this, "selectedWeekOfYear")
}

extern "C" fn set_selected_week(this: Id, _: Sel, week: Id) {
    keep_copy(this, "selectedWeekOfYear", week);
    redraw(this);
}

extern "C" fn set_selected_week_animated(this: Id, selector: Sel, week: Id, _animated: u8) {
    set_selected_week(this, selector, week);
}

// ----- What is chosen -----

fn is_kind(selection: Id, name: &str) -> bool {
    runtime::send(selection, "isKindOfClass:", &[runtime::class_named(name)]) & 0xFF != 0
}

/// The week of a day, as its year for weeks and the week's number.
fn week_of(calendar: Id, day: i64) -> (i64, i64) {
    let first = runtime::send(calendar, "firstWeekday", &[]) as i64;
    let fewest = runtime::send(calendar, "minimumDaysInFirstWeek", &[]) as i64;
    week_of_year(day, first, fewest)
}

fn day_in(calendar: Id, components: Id) -> Option<i64> {
    days::day_of_components(days::kind(calendar), components)
}

fn week_in(components: Id) -> (i64, i64) {
    if components == 0 {
        return (i64::MIN, 0);
    }
    let year = runtime::send(components, "yearForWeekOfYear", &[]) as i64;
    let week = runtime::send(components, "weekOfYear", &[]) as i64;
    (year, week)
}

/// Whether the day is drawn as chosen.
pub(super) fn is_chosen(selection: Id, calendar: Id, day: i64) -> bool {
    if selection == 0 {
        return false;
    }
    if is_kind(selection, SINGLE) {
        return day_in(calendar, get_id(selection, "selectedDate")) == Some(day);
    }
    if is_kind(selection, WEEK) {
        return week_in(get_id(selection, "selectedWeekOfYear")) == week_of(calendar, day);
    }
    dates_of(selection)
        .into_iter()
        .any(|parts| day_in(calendar, parts) == Some(day))
}

/// Whether a week is chosen as a whole, drawn as a band.
pub(super) fn is_week(selection: Id) -> bool {
    selection != 0 && is_kind(selection, WEEK)
}

fn week_components(calendar: Id, day: i64) -> Id {
    let (year, week) = week_of(calendar, day);
    let made = days::components_of_day(calendar, day);
    for name in ["setEra:", "setYear:", "setMonth:", "setDay:"] {
        let undefined = crate::apple::core_data::dates::UNDEFINED as usize;
        runtime::send(made, name, &[undefined]);
    }
    runtime::send(made, "setYearForWeekOfYear:", &[year as usize]);
    runtime::send(made, "setWeekOfYear:", &[week as usize]);
    made
}

fn answers_yes(listener: Id, message: &str, arguments: &[usize]) -> bool {
    tell(listener, message, arguments).is_none_or(|answer| answer & 0xFF != 0)
}

/// Whether a tap on the day would do anything.
pub(super) fn can_choose(selection: Id, calendar: Id, day: i64) -> bool {
    if selection == 0 {
        return true;
    }
    let listener = get_id(selection, "delegate");
    if is_kind(selection, SINGLE) {
        let parts = days::components_of_day(calendar, day);
        return answers_yes(listener, "dateSelection:canSelectDate:", &[selection, parts]);
    }
    if is_kind(selection, WEEK) {
        let parts = week_components(calendar, day);
        return answers_yes(
            listener,
            "weekOfYearSelection:canSelectWeekOfYear:",
            &[selection, parts],
        );
    }
    let message = match is_chosen(selection, calendar, day) {
        true => "multiDateSelection:canDeselectDate:",
        false => "multiDateSelection:canSelectDate:",
    };
    let parts = days::components_of_day(calendar, day);
    answers_yes(listener, message, &[selection, parts])
}

// ----- Taps -----

/// The user tapped a day.
pub(super) fn choose(selection: Id, calendar: Id, day: i64) {
    if selection == 0 || !can_choose(selection, calendar, day) {
        return;
    }
    let listener = get_id(selection, "delegate");
    if is_kind(selection, SINGLE) {
        // A second tap on the chosen day lets it go.
        let parts = match is_chosen(selection, calendar, day) {
            true => 0,
            false => days::components_of_day(calendar, day),
        };
        keep_copy(selection, "selectedDate", parts);
        redraw(selection);
        tell(listener, "dateSelection:didSelectDate:", &[selection, parts]);
    } else if is_kind(selection, WEEK) {
        let parts = match is_chosen(selection, calendar, day) {
            true => 0,
            false => week_components(calendar, day),
        };
        keep_copy(selection, "selectedWeekOfYear", parts);
        redraw(selection);
        tell(
            listener,
            "weekOfYearSelection:didSelectWeekOfYear:",
            &[selection, parts],
        );
    } else {
        let parts = days::components_of_day(calendar, day);
        let mut list = dates_of(selection);
        let was = is_chosen(selection, calendar, day);
        match was {
            true => list.retain(|&one| day_in(calendar, one) != Some(day)),
            false => list.push(parts),
        }
        let array = collections::array_autoreleased(&list);
        property_set_object(selection, "selectedDates", array);
        redraw(selection);
        let message = match was {
            true => "multiDateSelection:didDeselectDate:",
            false => "multiDateSelection:didSelectDate:",
        };
        tell(listener, message, &[selection, parts]);
    }
}
