//! The letters at the side of a long list, over which a finger slides to get to a section.
//!
//! Used by `super::register`, `super::collections` and `screens::tables`. Uses `super::helpers`, `core_data`,
//! `graphics`, `shared` and `apple_objects::runtime`.
//!
//! Each letter is a label. Where they do not all fit, dots stand between some of them, as in Contacts.
//!
//! Main parts, in order: `register`, asking for the letters, laying them out, and the finger.

use super::helpers::{get_flag, get_id, new_view_named, set_frame, tell, view_class};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::graphics::layers::send_struct;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::add_properties;
use crate::apple::shared::described::Kind::Strong;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASS: &str = "UITableViewIndex";
const BAR: &str = "sectionIndexBar";
/// Set on a list once its data source was asked for the letters.
const ASKED: &str = "sectionIndexAsked";
const LIST: &str = "indexedList";
const TITLES: &str = "indexTitles";
/// The number of the letter a finger chose last, and one more.
const CHOSEN: &str = "indexChosen";
const WIDTH: f64 = 15.0;
const LINE: f64 = 14.0;
const LETTERS: f64 = 11.0;

pub(super) fn register() {
    let class = view_class(CLASS, "UIView");
    methods(
        class,
        &[
            ("touchesBegan:withEvent:", began as usize),
            ("touchesMoved:withEvent:", slides as usize),
            ("touchesEnded:withEvent:", ended as usize),
            ("touchesCancelled:withEvent:", ended as usize),
        ],
    );
    let table = runtime::class_named("UITableView");
    add_properties(table, &[("sectionIndexBackgroundColor", Strong)]);
    methods(table, &[("reloadSectionIndexTitles", ask_again as usize)]);
}

fn is_table(list: Id) -> bool {
    runtime::is_kind_of(list, runtime::class_named("UITableView"))
}

// ----- Asking for the letters -----

/// The data source may have other letters now.
pub(in crate::apple::screens) fn forget(list: Id) {
    property_set(list, ASKED, 0);
}

extern "C" fn ask_again(this: Id, _: Sel) {
    forget(this);
    runtime::send(this, "setNeedsLayout", &[]);
}

fn titles_from(list: Id) -> Vec<Id> {
    let message = if is_table(list) {
        "sectionIndexTitlesForTableView:"
    } else {
        "indexTitlesForCollectionView:"
    };
    let titles = tell(get_id(list, "dataSource"), message, &[list]).unwrap_or(0);
    if titles == 0 {
        return Vec::new();
    }
    collections::array_items(titles)
}

/// How many rows a table has to have before it shows its letters.
fn has_enough(list: Id) -> bool {
    let least = property_get(list, "sectionIndexMinimumDisplayRowCount").unwrap_or(0) as usize;
    if least == 0 || !is_table(list) {
        return true;
    }
    let rows = |section: usize| runtime::send(list, "numberOfRowsInSection:", &[section]);
    (0..runtime::send(list, "numberOfSections", &[]))
        .map(rows)
        .sum::<usize>()
        >= least
}

/// Keeps the letters at the list's side, wherever it is scrolled to.
pub(in crate::apple::screens) fn lay_out(list: Id) {
    if !get_flag(list, ASKED, false) {
        property_set(list, ASKED, 1);
        make(list);
    }
    let bar = get_id(list, BAR);
    if bar == 0 {
        return;
    }
    let bounds: Rect = ask(list, "bounds");
    let insets: super::helpers::Insets = ask(list, "adjustedContentInset");
    let place = Rect::new(
        bounds.origin.x + bounds.size.width - WIDTH,
        bounds.origin.y + insets.top,
        WIDTH,
        (bounds.size.height - insets.top - insets.bottom).max(0.0),
    );
    if super::helpers::frame_of(bar) != place {
        let is_new_height = super::helpers::frame_of(bar).size.height != place.size.height;
        set_frame(bar, place);
        if is_new_height {
            show_letters(bar, place.size.height);
        }
    }
    runtime::send(list, "bringSubviewToFront:", &[bar]);
}

fn make(list: Id) {
    let old = get_id(list, BAR);
    if old != 0 {
        runtime::send(old, "removeFromSuperview", &[]);
        property_set_object(list, BAR, 0);
    }
    let titles = titles_from(list);
    if titles.is_empty() || !has_enough(list) {
        return;
    }
    let bar = new_view_named(CLASS, Rect::default());
    property_set(bar, LIST, list as u64);
    property_set_object(bar, TITLES, collections::array_autoreleased(&titles));
    property_set_object(list, BAR, bar);
    runtime::send(list, "addSubview:", &[bar]);
    counted::release(bar);
    paint(bar, "sectionIndexBackgroundColor");
}

/// Gives the bar one of the list's colors for it, or none.
fn paint(bar: Id, name: &'static str) {
    let color = get_id(get_id(bar, LIST), name);
    runtime::send(bar, "setBackgroundColor:", &[color]);
}

// ----- Laying them out -----

/// Which letters show in a room for `room` lines; `None` stands for a dot.
fn chosen_lines(count: usize, room: usize) -> Vec<Option<usize>> {
    if count <= room {
        return (0..count).map(Some).collect();
    }
    // Every other line is a dot, and first and last are letters.
    let letters = room.div_ceil(2).max(2).min(count);
    let mut lines = Vec::new();
    for place in 0..letters {
        if place > 0 {
            lines.push(None);
        }
        lines.push(Some(place * (count - 1) / (letters - 1)));
    }
    lines
}

fn show_letters(bar: Id, height: f64) {
    for old in collections::array_items(runtime::send(bar, "subviews", &[])) {
        runtime::send(old, "removeFromSuperview", &[]);
    }
    let titles = collections::array_items(get_id(bar, TITLES));
    let lines = chosen_lines(titles.len(), (height / LINE) as usize);
    let color = match get_id(get_id(bar, LIST), "sectionIndexColor") {
        0 => runtime::send(bar, "tintColor", &[]),
        own => own,
    };
    let selector = runtime::sel("boldSystemFontOfSize:");
    let fonts = runtime::class_named("UIFont");
    let font = runtime::imp_for(fonts, selector).map_or(0, |function| {
        let make: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(function) };
        make(fonts, selector, LETTERS)
    });
    let top = (height - lines.len() as f64 * LINE) / 2.0;
    for (place, line) in lines.iter().enumerate() {
        let label = new_view_named("UILabel", Rect::new(0.0, top + place as f64 * LINE, WIDTH, LINE));
        let text = line.map_or_else(|| string::hand_out("•"), |title| titles[title]);
        runtime::send(label, "setText:", &[text]);
        runtime::send(label, "setFont:", &[font]);
        runtime::send(label, "setTextColor:", &[color]);
        runtime::send(label, "setTextAlignment:", &[1]);
        runtime::send(bar, "addSubview:", &[label]);
        counted::release(label);
    }
    property_set(bar, "lettersHeight", (lines.len() as f64 * LINE).to_bits());
}

// ----- The finger -----

extern "C" fn began(this: Id, selector: Sel, touches: Id, event: Id) {
    let list = get_id(this, LIST);
    if get_id(list, "sectionIndexTrackingBackgroundColor") != 0 {
        paint(this, "sectionIndexTrackingBackgroundColor");
    }
    // A finger on the letters does not drag the list.
    runtime::send(list, "setScrollEnabled:", &[0]);
    property_set(this, CHOSEN, 0);
    slides(this, selector, touches, event);
}

extern "C" fn slides(this: Id, _: Sel, touches: Id, _event: Id) {
    let touch = runtime::send(touches, "anyObject", &[]);
    let selector = runtime::sel("locationInView:");
    let Some(function) = runtime::imp_for(touch, selector) else {
        return;
    };
    let place: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(function) };
    let finger = place(touch, selector, this);
    let count = runtime::send(get_id(this, TITLES), "count", &[]);
    let height = property_get(this, "lettersHeight").map_or(0.0, f64::from_bits);
    let whole = super::helpers::frame_of(this).size.height;
    let part = (finger.y - (whole - height) / 2.0) / height.max(1.0);
    let letter = ((part * count as f64).max(0.0) as usize).min(count.saturating_sub(1));
    if property_get(this, CHOSEN) != Some(letter as u64 + 1) {
        property_set(this, CHOSEN, letter as u64 + 1);
        go_to(this, letter);
    }
}

extern "C" fn ended(this: Id, _: Sel, _touches: Id, _event: Id) {
    paint(this, "sectionIndexBackgroundColor");
    runtime::send(get_id(this, LIST), "setScrollEnabled:", &[1]);
}

/// Scrolls the list to where the data source says a letter belongs.
fn go_to(bar: Id, letter: usize) {
    const TOP: usize = 1;
    let list = get_id(bar, LIST);
    let source = get_id(list, "dataSource");
    let title = collections::array_items(get_id(bar, TITLES))[letter];
    if is_table(list) {
        let message = "tableView:sectionForSectionIndexTitle:atIndex:";
        let section = tell(source, message, &[list, title, letter]).unwrap_or(letter);
        if section >= runtime::send(list, "numberOfSections", &[]) {
            return;
        }
        if runtime::send(list, "numberOfRowsInSection:", &[section]) == 0 {
            let place: Rect = rect_of_section(list, section);
            let offset = super::clamp_content_offset(list, place.origin);
            send_struct(list, "setContentOffset:", offset);
            return;
        }
        let path = runtime::send(
            runtime::class_named("NSIndexPath"),
            "indexPathForRow:inSection:",
            &[0, section],
        );
        runtime::send(
            list,
            "scrollToRowAtIndexPath:atScrollPosition:animated:",
            &[path, TOP, 0],
        );
    } else {
        let message = "collectionView:indexPathForIndexTitle:atIndex:";
        let path = tell(source, message, &[list, title, letter]).unwrap_or(0);
        if path != 0 {
            runtime::send(
                list,
                "scrollToItemAtIndexPath:atScrollPosition:animated:",
                &[path, TOP, 0],
            );
        }
    }
}

fn rect_of_section(list: Id, section: usize) -> Rect {
    let selector = runtime::sel("rectForSection:");
    runtime::imp_for(list, selector).map_or(Rect::default(), |function| {
        let find: extern "C" fn(Id, Sel, usize) -> Rect = unsafe { std::mem::transmute(function) };
        find(list, selector, section)
    })
}
