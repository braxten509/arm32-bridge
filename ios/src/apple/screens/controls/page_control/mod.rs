//! What `UIPageControl` adds to counting pages: indicator pictures, directions, progress and dragging.
//!
//! Used by `screens::pickers`, which registers the control and asks here for what it draws. Uses
//! `controls::helpers`, `graphics`, `screens::views`, `shared` and `apple_objects::runtime`.
//!
//! Where the dots do not all fit, the ones around the current page show and the outer ones are small.
//!
//! Main parts, in order: `register`, settings, indicator pictures, where the dots lie, drawing, and touches.

mod progress;

use crate::apple::graphics::drawing::{color_rgba, tinted_image};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls::helpers::{frame_of, get_id, reads_leftwards};
use crate::apple::screens::pickers::{page_after_tap, Piece};
use crate::apple::screens::touch;
use crate::apple::screens::views::image_info;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const DOT: f64 = 7.0;
const PITCH: f64 = 16.0;
/// The room between two dots.
const GAP: f64 = PITCH - DOT;
const HEIGHT: f64 = 36.0;
/// Modern indicator size and padding used by `sizeForNumberOfPages:` and `intrinsicContentSize`.
const INDICATOR_SIZE: f64 = 23.0 / 3.0;
const INDICATOR_GAP: f64 = 10.0;
const SIDE_PADDING: f64 = 15.0;
const CROSS_PADDING: f64 = 9.0;
/// The room around the dots of a control whose background never shows.
const MINIMAL_PADDING: f64 = 1.0;
/// How many pages at most, at least and without a hint of the room `sizeThatFits:` counts on.
const MOST_FITTED: f64 = 10.0;
const LEAST_FITTED: f64 = 5.0;
const USUALLY_FITTED: isize = 8;
const MAX_SIZED_PAGES: isize = 10_000;
const PICTURE: f64 = 10.0;
/// How long the current dot is while it shows progress.
const CAPSULE: f64 = 24.0;
const EDGE_SCALE: f64 = 0.6;
/// How far a finger moves before it drags rather than taps.
const DRAG: f64 = 8.0;
/// `UIControlEventValueChanged`.
const VALUE_CHANGED: usize = 1 << 12;
const DIM: [f64; 4] = [1.0, 1.0, 1.0, 0.3];
const BRIGHT: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
const BACKING: [f64; 4] = [0.45, 0.45, 0.48, 0.35];
/// `UIPageControlBackgroundStyle`.
const AUTOMATIC: usize = 0;
const PROMINENT: usize = 1;
const MINIMAL: usize = 2;
/// `UIPageControlInteractionState`.
const RESTING: usize = 0;
const TAPPING: usize = 1;
const DRAGGING: usize = 2;
/// `UIImageRenderingModeAlwaysOriginal`.
const ORIGINAL: i64 = 1;

/// Registers what goes beyond the plain control; after `pickers`, whose touch and size methods these replace.
pub(in crate::apple::screens) fn register() {
    methods(
        runtime::class_named("UIPageControl"),
        &[
            ("setCurrentPage:", set_current_page as usize),
            ("backgroundStyle", background_style as usize),
            ("setBackgroundStyle:", set_background_style as usize),
            ("direction", direction as usize),
            ("setDirection:", set_direction as usize),
            ("allowsContinuousInteraction", continuous as usize),
            ("setAllowsContinuousInteraction:", set_continuous as usize),
            ("interactionState", interaction_state as usize),
            ("preferredIndicatorImage", preferred as usize),
            ("setPreferredIndicatorImage:", set_preferred as usize),
            ("preferredCurrentPageIndicatorImage", preferred_current as usize),
            ("setPreferredCurrentPageIndicatorImage:", set_preferred_current as usize),
            ("indicatorImageForPage:", page_picture as usize),
            ("setIndicatorImage:forPage:", set_page_picture as usize),
            ("currentPageIndicatorImageForPage:", current_picture as usize),
            ("setCurrentPageIndicatorImage:forPage:", set_current_picture as usize),
            ("sizeForNumberOfPages:", size_for_pages as usize),
            ("intrinsicContentSize", intrinsic_size as usize),
            ("sizeThatFits:", size_that_fits as usize),
            ("beginTrackingWithTouch:withEvent:", begin as usize),
            ("continueTrackingWithTouch:withEvent:", follow as usize),
            ("endTrackingWithTouch:withEvent:", end as usize),
            ("cancelTrackingWithEvent:", cancel as usize),
        ],
    );
    progress::register();
}

fn redraw(control: Id) {
    runtime::send(control, "setNeedsDisplay", &[]);
}

fn number(control: Id, name: &str) -> isize {
    runtime::send(control, name, &[]) as isize
}

// ----- Settings -----

extern "C" fn set_current_page(this: Id, _: Sel, page: isize) {
    let page = page.clamp(0, (number(this, "numberOfPages") - 1).max(0));
    let changed = page != number(this, "currentPage");
    property_set(this, "currentPage", page as u64);
    property_set(this, "displayedPage", page as u64);
    if changed {
        progress::page_changed(this);
    }
    redraw(this);
}

extern "C" fn background_style(this: Id, _: Sel) -> usize {
    property_get(this, "backgroundStyle").unwrap_or(0) as usize
}

extern "C" fn set_background_style(this: Id, _: Sel, value: usize) {
    property_set(this, "backgroundStyle", value as u64);
    crate::apple::screens::controls::own_size_changed(this);
    redraw(this);
}

extern "C" fn direction(this: Id, _: Sel) -> usize {
    property_get(this, "direction").unwrap_or(0) as usize
}

extern "C" fn set_direction(this: Id, _: Sel, value: usize) {
    property_set(this, "direction", value as u64);
    crate::apple::screens::controls::own_size_changed(this);
    redraw(this);
}

extern "C" fn continuous(this: Id, _: Sel) -> bool {
    property_get(this, "allowsContinuousInteraction").is_none_or(|value| value != 0)
}

extern "C" fn set_continuous(this: Id, _: Sel, value: bool) {
    property_set(this, "allowsContinuousInteraction", value.into());
}

extern "C" fn interaction_state(this: Id, _: Sel) -> usize {
    property_get(this, "interactionState").unwrap_or(0) as usize
}

fn set_state(control: Id, state: usize) {
    let hid = interaction_state(control, 0) == DRAGGING;
    property_set(control, "interactionState", state as u64);
    if hid != (state == DRAGGING) {
        progress::visibility_changed(control);
    }
    redraw(control);
}

// ----- Indicator pictures -----

fn keep(control: Id, key: &'static str, value: Id) {
    property_set_object(control, key, value);
    redraw(control);
}

extern "C" fn preferred(this: Id, _: Sel) -> Id {
    get_id(this, "preferredIndicatorImage")
}

extern "C" fn set_preferred(this: Id, _: Sel, image: Id) {
    keep(this, "preferredIndicatorImage", image);
}

extern "C" fn preferred_current(this: Id, _: Sel) -> Id {
    get_id(this, "preferredCurrentImage")
}

extern "C" fn set_preferred_current(this: Id, _: Sel, image: Id) {
    keep(this, "preferredCurrentImage", image);
}

fn page_key(page: isize) -> Id {
    let class = runtime::class_named("NSNumber");
    runtime::send(class, "numberWithInteger:", &[page as usize])
}

/// The picture one page was given in a table of them.
fn picture_in(control: Id, table: &'static str, page: isize) -> Id {
    match get_id(control, table) {
        0 => 0,
        pictures => runtime::send(pictures, "objectForKey:", &[page_key(page)]),
    }
}

fn set_picture_in(control: Id, table: &'static str, page: isize, image: Id) {
    let mut pictures = get_id(control, table);
    if pictures == 0 {
        let class = runtime::class_named("NSMutableDictionary");
        pictures = runtime::send(class, "dictionary", &[]);
        property_set_object(control, table, pictures);
    }
    if image == 0 {
        runtime::send(pictures, "removeObjectForKey:", &[page_key(page)]);
    } else {
        runtime::send(pictures, "setObject:forKey:", &[image, page_key(page)]);
    }
    redraw(control);
}

extern "C" fn page_picture(this: Id, _: Sel, page: isize) -> Id {
    picture_in(this, "pagePictures", page)
}

extern "C" fn set_page_picture(this: Id, _: Sel, image: Id, page: isize) {
    set_picture_in(this, "pagePictures", page, image);
}

extern "C" fn current_picture(this: Id, _: Sel, page: isize) -> Id {
    picture_in(this, "currentPictures", page)
}

extern "C" fn set_current_picture(this: Id, _: Sel, image: Id, page: isize) {
    set_picture_in(this, "currentPictures", page, image);
}

/// The picture a page's indicator shows, or 0 for a plain dot.
fn picture_for(control: Id, page: isize, is_current: bool) -> Id {
    let choices = if is_current {
        [
            picture_in(control, "currentPictures", page),
            get_id(control, "preferredCurrentImage"),
            picture_in(control, "pagePictures", page),
            get_id(control, "preferredIndicatorImage"),
        ]
    } else {
        [
            picture_in(control, "pagePictures", page),
            get_id(control, "preferredIndicatorImage"),
            0,
            0,
        ]
    };
    choices.into_iter().find(|&image| image != 0).unwrap_or(0)
}

// ----- Where the dots lie -----

fn is_vertical(control: Id) -> bool {
    // `UIPageControlDirectionTopToBottom` and `BottomToTop`.
    matches!(direction(control, 0), 3 | 4)
}

fn is_reversed(control: Id) -> bool {
    match direction(control, 0) {
        0 => reads_leftwards(control),
        way => way == 2 || way == 4,
    }
}

/// The room the dots have along their line.
fn length(control: Id) -> f64 {
    let size = frame_of(control).size;
    if is_vertical(control) {
        size.height
    } else {
        size.width
    }
}

/// The first page shown and the one after the last.
fn window(control: Id, count: isize, current: isize) -> (isize, isize) {
    let room = length(control);
    let fit = (((room - DOT) / PITCH).floor() as isize + 1).max(1);
    if room <= 0.0 || count <= fit {
        return (0, count);
    }
    let start = (current - fit / 2).clamp(0, count - fit);
    (start, start + fit)
}

/// Each shown page with the place of its dot.
fn places(control: Id, count: isize, current: isize) -> Vec<(isize, Rect)> {
    let (start, end) = window(control, count, current);
    let size = frame_of(control).size;
    let long = progress::is_visible(control);
    let lengths: Vec<f64> = (start..end)
        .map(|page| if long && page == current { CAPSULE } else { DOT })
        .collect();
    let total = lengths.iter().sum::<f64>() + (lengths.len() as f64 - 1.0).max(0.0) * GAP;
    let vertical = is_vertical(control);
    let room = length(control);
    let reversed = is_reversed(control);
    let mut at = (room - total) / 2.0;
    let mut found = Vec::new();
    for (page, long) in (start..end).zip(lengths) {
        let along = if reversed { room - at - long } else { at };
        let edge = (page == start && start > 0) || (page == end - 1 && end < count);
        let thick = if edge { DOT * EDGE_SCALE } else { DOT };
        let shrink = (DOT - thick) / 2.0;
        let long_shown = if edge { thick } else { long };
        let place = if vertical {
            Rect::new((size.width - thick) / 2.0, along + shrink, thick, long_shown)
        } else {
            Rect::new(along + shrink, (size.height - thick) / 2.0, long_shown, thick)
        };
        found.push((page, place));
        at += long + GAP;
    }
    found
}

extern "C" fn size_for_pages(this: Id, _: Sel, count: isize) -> Size {
    if count <= 0 {
        return Size::default();
    }
    let shown = count.min(MAX_SIZED_PAGES) as f64;
    let (side, cross) = if background_style(this, 0) == MINIMAL {
        (MINIMAL_PADDING, MINIMAL_PADDING)
    } else {
        (SIDE_PADDING, CROSS_PADDING)
    };
    let along = shown * INDICATOR_SIZE + (shown - 1.0) * INDICATOR_GAP + 2.0 * side;
    let across = INDICATOR_SIZE + 2.0 * cross;
    if is_vertical(this) {
        Size {
            width: across,
            height: along,
        }
    } else {
        Size {
            width: along,
            height: across,
        }
    }
}

extern "C" fn intrinsic_size(this: Id, selector: Sel) -> Size {
    size_for_pages(this, selector, number(this, "numberOfPages").min(USUALLY_FITTED))
}

extern "C" fn size_that_fits(this: Id, selector: Sel, size: Size) -> Size {
    let room = if is_vertical(this) { size.height } else { size.width };
    if room.is_nan() || room <= 0.0 {
        return intrinsic_size(this, selector);
    }
    let pages = (room - 2.0 * SIDE_PADDING + INDICATOR_GAP) / (INDICATOR_SIZE + INDICATOR_GAP);
    let fitted = pages.floor().clamp(LEAST_FITTED, MOST_FITTED) as isize;
    size_for_pages(this, selector, number(this, "numberOfPages").min(fitted))
}

// ----- Drawing -----

fn color_of(control: Id, name: &str, usual: [f64; 4]) -> [f64; 4] {
    color_rgba(runtime::send(control, name, &[])).unwrap_or(usual)
}

fn tinted(image: Id, color: [f64; 4]) -> Id {
    if image_info(image).is_some_and(|info| info.rendering_mode == ORIGINAL) {
        return image;
    }
    match tinted_image(image, color) {
        0 => image,
        made => made,
    }
}

/// What a page control draws.
pub(in crate::apple::screens) fn pieces(control: Id) -> Vec<Piece> {
    let count = number(control, "numberOfPages");
    let hidden = count == 1 && runtime::send(control, "hidesForSinglePage", &[]) & 0xFF != 0;
    if count <= 0 || hidden {
        return Vec::new();
    }
    let defers = runtime::send(control, "defersCurrentPageDisplay", &[]) & 0xFF != 0;
    let current = match property_get(control, "displayedPage") {
        Some(page) if defers => page as isize,
        _ => number(control, "currentPage"),
    };
    let dim = color_of(control, "pageIndicatorTintColor", DIM);
    let bright = color_of(control, "currentPageIndicatorTintColor", BRIGHT);
    let places = places(control, count, current);
    let mut pieces = Vec::new();
    let style = background_style(control, 0);
    let dragging = interaction_state(control, 0) == DRAGGING;
    if style == PROMINENT || (style == AUTOMATIC && dragging) {
        if let (Some(&(_, first)), Some(&(_, last))) = (places.first(), places.last()) {
            let left = first.origin.x.min(last.origin.x) - GAP;
            let top = first.origin.y.min(last.origin.y) - GAP;
            let right = (first.origin.x + first.size.width).max(last.origin.x + last.size.width) + GAP;
            let bottom = (first.origin.y + first.size.height).max(last.origin.y + last.size.height) + GAP;
            let around = Rect::new(left, top, right - left, bottom - top);
            pieces.push(if is_vertical(control) {
                Piece::Color(BACKING, around)
            } else {
                Piece::Dot(BACKING, around)
            });
        }
    }
    let part_done = progress::is_visible(control).then(|| progress::fraction(control));
    for (page, place) in places {
        let is_current = page == current;
        let color = if is_current { bright } else { dim };
        let image = picture_for(control, page, is_current);
        if image != 0 {
            let middle = (
                place.origin.x + place.size.width / 2.0,
                place.origin.y + place.size.height / 2.0,
            );
            let square = Rect::new(middle.0 - PICTURE / 2.0, middle.1 - PICTURE / 2.0, PICTURE, PICTURE);
            pieces.push(Piece::Picture(tinted(image, color), square));
            continue;
        }
        match part_done {
            Some(done) if is_current => {
                pieces.push(Piece::Dot(dim, place));
                let mut filled = place;
                if is_vertical(control) {
                    filled.size.height = (place.size.height * done).max(place.size.width);
                } else {
                    filled.size.width = (place.size.width * done).max(place.size.height);
                    if is_reversed(control) {
                        filled.origin.x += place.size.width - filled.size.width;
                    }
                }
                pieces.push(Piece::Dot(bright, filled));
            }
            _ => pieces.push(Piece::Dot(color, place)),
        }
    }
    pieces
}

// ----- Touches -----

/// Where a touch is along the dots' line, counted the way the pages run.
fn along(control: Id, location: Point) -> f64 {
    let place = if is_vertical(control) { location.y } else { location.x };
    if is_reversed(control) {
        length(control) - place
    } else {
        place
    }
}

extern "C" fn begin(this: Id, _: Sel, tracked: Id, _event: Id) -> bool {
    let place = along(this, touch::location_in(tracked, this));
    property_set(this, "touchStart", place.to_bits());
    set_state(this, TAPPING);
    true
}

/// Turns to `page` for the user, telling the program.
fn choose(control: Id, page: isize) {
    if page == number(control, "currentPage") {
        return;
    }
    property_set(control, "currentPage", page as u64);
    if runtime::send(control, "defersCurrentPageDisplay", &[]) & 0xFF == 0 {
        property_set(control, "displayedPage", page as u64);
    }
    progress::page_changed(control);
    redraw(control);
    runtime::send(control, "sendActionsForControlEvents:", &[VALUE_CHANGED]);
}

/// Dragging runs through the pages as the finger passes their places.
extern "C" fn follow(this: Id, _: Sel, tracked: Id, _event: Id) -> bool {
    if !continuous(this, 0) {
        return true;
    }
    let place = along(this, touch::location_in(tracked, this));
    let start = property_get(this, "touchStart").map_or(place, f64::from_bits);
    if interaction_state(this, 0) != DRAGGING {
        if (place - start).abs() < DRAG {
            return true;
        }
        set_state(this, DRAGGING);
    }
    let count = number(this, "numberOfPages");
    let spread = (count as f64 * PITCH - GAP).min(length(this));
    let first = (length(this) - spread) / 2.0;
    let share = ((place - first) / spread.max(1.0)).clamp(0.0, 1.0);
    choose(this, ((share * count as f64) as isize).min(count - 1).max(0));
    true
}

extern "C" fn end(this: Id, _: Sel, tracked: Id, _event: Id) {
    let was_dragging = interaction_state(this, 0) == DRAGGING;
    set_state(this, RESTING);
    if was_dragging || tracked == 0 {
        return;
    }
    let location = touch::location_in(tracked, this);
    let size = frame_of(this).size;
    if location.x < 0.0 || location.y < 0.0 || location.x >= size.width || location.y >= size.height {
        return;
    }
    let count = number(this, "numberOfPages");
    let current = number(this, "currentPage");
    let (start, last) = window(this, count, current);
    let line = Size {
        width: length(this),
        height: HEIGHT,
    };
    let next = page_after_tap(current - start, last - start, along(this, location), line) + start;
    choose(this, next);
}

extern "C" fn cancel(this: Id, _: Sel, _event: Id) {
    set_state(this, RESTING);
}
