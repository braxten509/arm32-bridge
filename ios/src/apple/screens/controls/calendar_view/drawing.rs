//! The month the calendar view draws: its title and arrows, the weekdays and the grid of days.
//!
//! Used by `super` and `super::selections`. Uses `super::{days, decorations, selections}`,
//! `controls::{fonts, helpers}`, `core_data`, `graphics`, `shared` and `apple_objects::runtime`.
//!
//! The chosen day has a filled circle, today is in the tint color, a chosen week a band. The title opens a
//! grid of months, for going far at once.
//!
//! Main parts, in order: what is shown, the header, the grid of days, and the grid of months.

use super::{days, decorations, selections};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::fonts::{font, BOLD_FONT, SYSTEM_FONT};
use crate::apple::screens::controls::helpers::{
    colored, frame_of, get_flag, get_id, new_view_named, reads_leftwards, tell,
};
use crate::apple::screens::views::view_state;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id};

const TOUCH_UP_INSIDE: usize = 1 << 6;
pub(super) const HEADER: f64 = 44.0;
pub(super) const WEEKDAYS: f64 = 20.0;
const SIDE: f64 = 16.0;
const COLUMNS: usize = 7;
const ROWS: f64 = 6.0;
const CIRCLE: f64 = 40.0;
const BAND: [f64; 4] = [0.0, 0.48, 1.0, 0.15];
const WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];

/// The first day of the month on screen.
pub(super) fn shown_month(view: Id) -> i64 {
    let calendar = super::calendar_of(view);
    let kind = days::kind(calendar);
    let day = match property_get(view, "shownDay") {
        Some(day) => day as i64,
        // Before anything says otherwise: the month of today.
        None => days::today(calendar),
    };
    days::month_start(kind, day, 0)
}

fn part(parent: Id, class: &str, frame: Rect) -> Id {
    let view = new_view_named(class, frame);
    property_set(view, "calendarManaged", 1);
    runtime::send(parent, "addSubview:", &[view]);
    counted::autorelease(view);
    view
}

fn color(name: &str) -> Id {
    runtime::send(runtime::class_named("UIColor"), name, &[])
}

/// The view's font of a size, in the design it was told to use.
fn letters(view: Id, name: &'static str, size: f64) -> Id {
    let usual = font(name, size);
    let design = get_id(view, "fontDesign");
    if design == 0 {
        return usual;
    }
    let descriptor = runtime::send(usual, "fontDescriptor", &[]);
    let designed = runtime::send(descriptor, "fontDescriptorWithDesign:", &[design]);
    if designed == 0 {
        return usual;
    }
    let selector = runtime::sel("fontWithDescriptor:size:");
    let class = runtime::class_named("UIFont");
    runtime::imp_for(class, selector).map_or(usual, |found| {
        // SAFETY: `+fontWithDescriptor:size:` takes a descriptor and a size.
        let make: extern "C" fn(Id, runtime::Sel, Id, f64) -> Id = unsafe { std::mem::transmute(found) };
        make(class, selector, designed, size)
    })
}

fn words(parent: Id, frame: Rect, text: Id, font: Id, tone: Id, centered: bool) -> Id {
    let label = part(parent, "UILabel", frame);
    runtime::send(label, "setFont:", &[font]);
    runtime::send(label, "setTextColor:", &[tone]);
    if centered {
        runtime::send(label, "setTextAlignment:", &[1]);
    }
    runtime::send(label, "setText:", &[text]);
    label
}

fn button(view: Id, parent: Id, frame: Rect, message: &str) -> Id {
    let button = part(parent, "UIButton", frame);
    let action = [view, runtime::sel(message), TOUCH_UP_INSIDE];
    runtime::send(button, "addTarget:action:forControlEvents:", &action);
    button
}

fn symbol(button: Id, name: &str) {
    let name = string::hand_out(name);
    let picture = runtime::send(runtime::class_named("UIImage"), "systemImageNamed:", &[name]);
    runtime::send(button, "setImage:forState:", &[picture, 0]);
}

/// Names of months or weekdays in the view's language.
fn names(view: Id, which: &str) -> Vec<Id> {
    let made = runtime::send(runtime::class_named("NSDateFormatter"), "alloc", &[]);
    let formatter = runtime::send(made, "init", &[]);
    runtime::send(formatter, "setCalendar:", &[super::calendar_of(view)]);
    let locale = get_id(view, "locale");
    if locale != 0 {
        runtime::send(formatter, "setLocale:", &[locale]);
    }
    let list = collections::array_items(runtime::send(formatter, which, &[]));
    counted::autorelease(formatter);
    list
}

/// Draws the whole view anew.
pub(super) fn draw(view: Id) {
    for child in view_state(view).subviews.clone() {
        if get_flag(child, "calendarManaged", false) {
            runtime::send(child, "removeFromSuperview", &[]);
        }
    }
    let size = frame_of(view).size;
    if size.width < 1.0 || size.height < HEADER + WEEKDAYS {
        return;
    }
    draw_header(view, size);
    match get_flag(view, "pickingMonth", false) {
        true => draw_months(view, size),
        false => draw_days(view, size),
    }
}

// ----- The header -----

fn draw_header(view: Id, size: Size) {
    let calendar = super::calendar_of(view);
    let date = days::date_of(days::kind(calendar), shown_month(view));
    let picking = get_flag(view, "pickingMonth", false);
    let month = names(view, "standaloneMonthSymbols")
        .get((date.month - 1).max(0) as usize)
        .copied()
        .map_or_else(String::new, string::get);
    let title = match picking {
        true => format!("{}", date.year),
        false => format!("{month} {}", date.year),
    };
    let wide = (size.width - 2.0 * SIDE - 96.0).max(0.0);
    let text = string::hand_out(&title);
    let bold = letters(view, BOLD_FONT, 17.0);
    words(
        view,
        Rect::new(SIDE, 10.0, wide, 24.0),
        text,
        bold,
        color("labelColor"),
        false,
    );
    button(view, view, Rect::new(SIDE, 4.0, wide, 36.0), "gamebridgeToggleMonths:");
    let turned = reads_leftwards(view);
    for (place, message, name) in [
        (size.width - SIDE - 80.0, "gamebridgePreviousMonth:", "chevron.left"),
        (size.width - SIDE - 36.0, "gamebridgeNextMonth:", "chevron.right"),
    ] {
        let x = if turned { size.width - place - 36.0 } else { place };
        let arrow = button(view, view, Rect::new(x, 4.0, 36.0, 36.0), message);
        symbol(arrow, name);
    }
}

// ----- The grid of days -----

/// What the delegate hangs under a day.
fn decoration_of(view: Id, calendar: Id, day: i64) -> Id {
    if property_get(view, "wantsDateDecorations") == Some(0) {
        return 0;
    }
    let listener = get_id(view, "delegate");
    let parts = days::components_of_day(calendar, day);
    tell(listener, "calendarView:decorationForDateComponents:", &[view, parts]).unwrap_or(0)
}

/// The first and last day the app lets be shown and chosen.
pub(super) fn range(view: Id) -> (i64, i64) {
    let interval = get_id(view, "availableDateRange");
    if interval == 0 {
        return (i64::MIN, i64::MAX);
    }
    let calendar = super::calendar_of(view);
    let start = runtime::send(interval, "startDate", &[]);
    let end = runtime::send(interval, "endDate", &[]);
    (days::day_of_date(calendar, start), days::day_of_date(calendar, end))
}

fn draw_days(view: Id, size: Size) {
    let calendar = super::calendar_of(view);
    let kind = days::kind(calendar);
    let start = shown_month(view);
    let next = days::month_start(kind, start, 1);
    let lead = days::lead(calendar, start);
    let today = days::today(calendar);
    let (first_allowed, last_allowed) = range(view);
    let turned = reads_leftwards(view);
    let wide = size.width / COLUMNS as f64;
    let tall = ((size.height - HEADER - WEEKDAYS) / ROWS).max(1.0);
    let column_x = |column: usize| {
        let column = if turned { COLUMNS - 1 - column } else { column };
        column as f64 * wide
    };

    let weekdays = names(view, "shortStandaloneWeekdaySymbols");
    let first = runtime::send(calendar, "firstWeekday", &[]).max(1) - 1;
    let small = letters(view, BOLD_FONT, 13.0);
    for column in 0..COLUMNS {
        let name = weekdays.get((first + column) % COLUMNS).copied().unwrap_or(0);
        let shown = if name == 0 {
            String::new()
        } else {
            string::get(name).to_uppercase()
        };
        let frame = Rect::new(column_x(column), HEADER, wide, WEEKDAYS);
        let tone = color("tertiaryLabelColor");
        words(view, frame, string::hand_out(&shown), small, tone, true);
    }

    let selection = get_id(view, "selectionBehavior");
    let tint = runtime::send(view, "tintColor", &[]);
    for day in start..next {
        let index = (lead + day - start) as usize;
        let frame = Rect::new(
            column_x(index % COLUMNS),
            HEADER + WEEKDAYS + (index / COLUMNS) as f64 * tall,
            wide,
            tall,
        );
        let cell = part(view, "UIView", frame);
        let chosen = selections::is_chosen(selection, calendar, day);
        let allowed = day >= first_allowed && day <= last_allowed;
        let side = CIRCLE.min(wide - 2.0).min(tall - 8.0).max(1.0);
        let circle = Rect::new((wide - side) / 2.0, 2.0, side, side);
        let banded = chosen && selections::is_week(selection);
        if banded {
            let band = part(cell, "UIView", Rect::new(0.0, 2.0, wide, side));
            runtime::send(band, "setBackgroundColor:", &[colored(BAND)]);
        } else if chosen {
            let fill = part(cell, "UIView", circle);
            runtime::send(fill, "setBackgroundColor:", &[tint]);
            send_struct(runtime::send(fill, "layer", &[]), "setCornerRadius:", side / 2.0);
        }
        let tone = if chosen && !banded {
            colored(WHITE)
        } else if !allowed || !selections::can_choose(selection, calendar, day) {
            color("tertiaryLabelColor")
        } else if day == today || banded {
            tint
        } else {
            color("labelColor")
        };
        let name = if day == today { BOLD_FONT } else { SYSTEM_FONT };
        let number = days::date_of(kind, day).day.to_string();
        let font = letters(view, name, 20.0);
        words(cell, circle, string::hand_out(&number), font, tone, true);
        let decoration = decoration_of(view, calendar, day);
        if decoration != 0 {
            let room = Rect::new(0.0, side, wide, (tall - side).max(12.0));
            decorations::draw(decoration, cell, room);
        }
        if allowed {
            let tap = button(view, cell, Rect::new(0.0, 0.0, wide, tall), "gamebridgeDayTapped:");
            property_set(tap, "calendarDay", day as u64);
        }
    }
}

// ----- The grid of months -----

fn draw_months(view: Id, size: Size) {
    let calendar = super::calendar_of(view);
    let date = days::date_of(days::kind(calendar), shown_month(view));
    let months = names(view, "shortStandaloneMonthSymbols");
    let wide = size.width / 3.0;
    let rows = months.len().div_ceil(3).max(1);
    let tall = ((size.height - HEADER) / rows as f64).max(1.0);
    let tint = runtime::send(view, "tintColor", &[]);
    for (index, name) in months.into_iter().enumerate() {
        let frame = Rect::new(
            (index % 3) as f64 * wide,
            HEADER + (index / 3) as f64 * tall,
            wide,
            tall,
        );
        let tone = match index as i64 + 1 == date.month {
            true => tint,
            false => color("labelColor"),
        };
        let choose = button(view, view, frame, "gamebridgeMonthTapped:");
        property_set(choose, "calendarMonth", index as u64 + 1);
        runtime::send(choose, "setTitle:forState:", &[name, 0]);
        runtime::send(choose, "setTitleColor:forState:", &[tone, 0]);
    }
}

/// Puts another month on screen and tells the delegate.
pub(super) fn show(view: Id, day: i64) {
    let calendar = super::calendar_of(view);
    let kind = days::kind(calendar);
    let (first, last) = range(view);
    let day = day.clamp(first, last.max(first));
    let before = shown_month(view);
    let after = days::month_start(kind, day, 0);
    property_set(view, "shownDay", after as u64);
    draw(view);
    if before != after {
        let previous = days::components_of_day(calendar, before);
        let listener = get_id(view, "delegate");
        tell(
            listener,
            "calendarView:didChangeVisibleDateComponentsFrom:",
            &[view, previous],
        );
    }
}
