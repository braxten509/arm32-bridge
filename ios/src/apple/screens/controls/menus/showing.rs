//! The menu that is on the screen: opening it beside what was touched, following the finger, submenus, and closing.
//!
//! Used by `super::{buttons, context, edit_menu}`. Uses `super::{elements, panel}`, `screens::views` for windows and
//! animations, and `apple_objects::runtime`.
//!
//! Main parts, in order: `Request` and `Shown`, `register`, `show`, placing panels, touches, choosing, `close`.
//!
//! Only one menu is open at a time, as on an iPhone. It lies on a cover over the whole window; a touch beside it
//! closes it.

use std::sync::Mutex;

use super::elements::{self, Entry, Kind, Section};
use super::panel::{self, holds, Heading, Panel};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::{Point, Rect, Transform, IDENTITY};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{frame_of, new_view_named, set_float_of, text_of, view_class};
use crate::apple::screens::touch::{location_in, view_to_window};
use crate::apple::screens::views::{animate_here, convert_rect, window_of};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// The least room between a panel and the window's edges, and what the panel belongs to.
const MARGIN: f64 = 8.0;
const GAP: f64 = 8.0;
const OPEN_SECONDS: f64 = 0.35;
const CLOSE_SECONDS: f64 = 0.2;
/// How small a panel is when it begins to grow out of what was touched.
const SMALLEST: f64 = 0.2;
/// How far a finger that opened the menu has to move before lifting it chooses a row.
const SLIDE_START: f64 = 12.0;
/// How long a finger rests on a submenu's row until the submenu opens under it.
const REST_SECONDS: f64 = 0.5;
/// How much a panel shrinks and fades while a submenu lies on it.
const BEHIND: (f64, f64) = (0.94, 0.6);

/// `UIContextMenuConfigurationElementOrder`
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Order {
    /// The first element nearest to the finger, when the menu opens from a control.
    Automatic,
    /// The first element nearest to the finger.
    Priority,
    /// The first element always on top.
    Fixed,
}

impl Order {
    pub(super) fn of(value: usize) -> Order {
        match value {
            1 => Order::Priority,
            2 => Order::Fixed,
            _ => Order::Automatic,
        }
    }
}

/// What to show and where.
pub(super) struct Request {
    pub(super) menu: Id,
    /// The view or bar item the menu belongs to; its actions get it as their sender.
    pub(super) source: Id,
    pub(super) window: Id,
    /// What the menu opens beside, in the window's points.
    pub(super) anchor: Rect,
    pub(super) order: Order,
    /// Views below the menu: the lifted preview of a long press, with what darkens the rest.
    pub(super) behind: Vec<Id>,
    /// Called when the menu goes, before the chosen element runs.
    pub(super) closing: Box<dyn FnOnce() + Send>,
}

struct Shown {
    cover: Id,
    request: Request,
    panels: Vec<Panel>,
    /// Where the finger that opened the menu was then, until it has moved away from there.
    opened_at: Option<Point>,
    /// Counts presses, so that a resting finger is told from one that has moved on.
    presses: u64,
}

static SHOWN: Mutex<Option<Shown>> = Mutex::new(None);

fn with_shown<Output>(work: impl FnOnce(&mut Shown) -> Output) -> Option<Output> {
    let mut shown = SHOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    shown.as_mut().map(work)
}

pub(super) fn register() {
    let cover = view_class("_UIMenuCover", "UIView");
    methods(
        cover,
        &[
            ("touchesBegan:withEvent:", began as usize),
            ("touchesMoved:withEvent:", moved as usize),
            ("touchesEnded:withEvent:", ended as usize),
            ("touchesCancelled:withEvent:", cancelled as usize),
            ("_rowTapped:", tapped as usize),
        ],
    );
}

// ----- Opening -----

/// Opens a menu; `finger` is where the finger that opens it still lies. False if there is nothing to show.
pub(super) fn show(request: Request, finger: Option<Point>) -> bool {
    close();
    let sections = sections(request.menu);
    if (sections.is_empty() && request.behind.is_empty()) || request.window == 0 {
        return false;
    }
    let size = frame_of(request.window).size;
    let cover = new_view_named("_UIMenuCover", Rect::new(0.0, 0.0, size.width, size.height));
    for &view in &request.behind {
        runtime::send(cover, "addSubview:", &[view]);
    }
    runtime::send(request.window, "addSubview:", &[cover]);
    counted::retain(request.source);
    counted::retain(request.menu);
    let heading = Heading {
        title: text_of(runtime::send(request.menu, "title", &[])),
        leads_back: false,
    };
    let mut panels = Vec::new();
    // A long press may show a preview alone.
    if !sections.is_empty() {
        let (panel, frame) = make_panel(&request, request.menu, &heading, sections, size.width, size.height);
        add_panel(cover, &panel, frame);
        grow(&panel, frame, request.anchor);
        panels.push(panel);
    }
    let shown = Shown {
        cover,
        request,
        panels,
        opened_at: finger,
        presses: 0,
    };
    *SHOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(shown);
    true
}

fn sections(menu: Id) -> Vec<Section> {
    elements::sections_of(menu, &|| Box::new(move || later_again(menu)))
}

/// An element's real contents have come: shows the menu anew, if it is still open.
fn later_again(menu: Id) {
    run_loop::post(run_loop::Work::Native(Box::new(move || redraw(menu))));
}

/// The panel and its place: below the anchor if there is room, else above it, at the nearer side.
fn make_panel(
    request: &Request,
    menu: Id,
    heading: &Heading,
    sections: Vec<Section>,
    width: f64,
    height: f64,
) -> (Panel, Rect) {
    let anchor = request.anchor;
    let made = panel::make(menu, heading, sections.clone(), false);
    let wanted = made.rows_height;
    let above = anchor.origin.y - GAP - MARGIN;
    let below = height - (anchor.origin.y + anchor.size.height) - GAP - MARGIN;
    let goes_below = wanted <= below || below >= above;
    let room = if goes_below { below } else { above };
    // Neither side may be enough beside something large; then the menu lies on it.
    let shown_height = wanted.min(room.max((height - 2.0 * MARGIN) * 0.5));
    let turned = !goes_below && !heading.leads_back && request.order != Order::Fixed && {
        request.order == Order::Priority || !runtime::is_kind_of(request.source, runtime::class_named("UIWindow"))
    };
    let made = if turned {
        panel::make(menu, heading, sections, true)
    } else {
        made
    };
    let middle = anchor.origin.x + anchor.size.width / 2.0;
    let left = if middle < width * 0.4 {
        anchor.origin.x
    } else if middle > width * 0.6 {
        anchor.origin.x + anchor.size.width - panel::WIDTH
    } else {
        middle - panel::WIDTH / 2.0
    };
    let left = left.min(width - panel::WIDTH - MARGIN).max(MARGIN);
    let top = if goes_below {
        anchor.origin.y + anchor.size.height + GAP
    } else {
        anchor.origin.y - GAP - shown_height
    };
    let top = top.min(height - shown_height - MARGIN).max(MARGIN);
    (made, Rect::new(left, top, panel::WIDTH, shown_height))
}

/// How high the panel of a menu would be.
pub(super) fn height_of(menu: Id) -> f64 {
    let heading = Heading {
        title: text_of(runtime::send(menu, "title", &[])),
        leads_back: false,
    };
    panel::make(menu, &heading, sections(menu), false).rows_height
}

fn add_panel(cover: Id, panel: &Panel, frame: Rect) {
    panel.place(frame);
    runtime::send(cover, "addSubview:", &[panel.view]);
    if panel.scrolls() {
        let tap = runtime::send(runtime::class_named("UITapGestureRecognizer"), "alloc", &[]);
        let tap = runtime::send(tap, "initWithTarget:action:", &[cover, runtime::sel("_rowTapped:")]);
        runtime::send(panel.rows_view, "addGestureRecognizer:", &[tap]);
        counted::release(tap);
    }
}

/// `scale` around `point` for a view whose frame is `frame`.
fn scaled_about(frame: Rect, point: Point, scale: f64) -> Transform {
    let middle = (
        frame.origin.x + frame.size.width / 2.0,
        frame.origin.y + frame.size.height / 2.0,
    );
    Transform {
        a: scale,
        d: scale,
        tx: (point.x - middle.0) * (1.0 - scale),
        ty: (point.y - middle.1) * (1.0 - scale),
        ..IDENTITY
    }
}

/// The point of a panel nearest to what it belongs to.
fn nearest(frame: Rect, anchor: Rect) -> Point {
    Point {
        x: (anchor.origin.x + anchor.size.width / 2.0).clamp(frame.origin.x, frame.origin.x + frame.size.width),
        y: (anchor.origin.y + anchor.size.height / 2.0).clamp(frame.origin.y, frame.origin.y + frame.size.height),
    }
}

fn grow(panel: &Panel, frame: Rect, anchor: Rect) {
    let view = panel.view;
    send_struct(
        view,
        "setTransform:",
        scaled_about(frame, nearest(frame, anchor), SMALLEST),
    );
    set_float_of(view, "setAlpha:", 0.0);
    animate_here(
        OPEN_SECONDS,
        Some(0.85),
        || {
            send_struct(view, "setTransform:", IDENTITY);
            set_float_of(view, "setAlpha:", 1.0);
        },
        None,
    );
}

/// Builds the panels anew from their menus, with `menu` or a changed one among them.
fn redraw(menu: Id) {
    let Some(menus) = with_shown(|shown| shown.panels.iter().map(|panel| panel.menu).collect::<Vec<_>>()) else {
        return;
    };
    if !menus.contains(&menu) && !menus.iter().any(|&one| holds_menu(one, menu)) {
        return;
    }
    for (at, &menu) in menus.iter().enumerate() {
        let sections = sections(menu);
        with_shown(|shown| {
            let heading = Heading {
                title: text_of(runtime::send(menu, "title", &[])),
                leads_back: at > 0,
            };
            let size = frame_of(shown.cover).size;
            let (panel, frame) = make_panel(&shown.request, menu, &heading, sections, size.width, size.height);
            let old = std::mem::replace(&mut shown.panels[at], panel);
            runtime::send(old.view, "removeFromSuperview", &[]);
            add_panel(shown.cover, &shown.panels[at], frame);
        });
    }
}

fn holds_menu(menu: Id, wanted: Id) -> bool {
    let children = crate::apple::core_data::collections::array_items(runtime::send(menu, "children", &[]));
    let is_menu = |child: Id| runtime::is_kind_of(child, runtime::class_named("UIMenu"));
    children
        .into_iter()
        .filter(|&child| is_menu(child))
        .any(|child| child == wanted || holds_menu(child, wanted))
}

/// Shows another menu in place of the open one; `new_menu` gets the open one and gives the other.
pub(super) fn replace_menu(new_menu: impl FnOnce(Id) -> Id) {
    let Some((menu, deepest)) = with_shown(|shown| {
        let deepest = shown.panels.last().map_or(0, |panel| panel.menu);
        (shown.request.menu, deepest)
    }) else {
        return;
    };
    let new = new_menu(deepest);
    if new == 0 {
        return;
    }
    let gone = with_shown(|shown| {
        let at = shown.panels.len().checked_sub(1)?;
        let old = std::mem::replace(&mut shown.panels[at].menu, counted::retain(new));
        if at == 0 {
            counted::retain(new);
            shown.request.menu = new;
        }
        Some((old, at == 0))
    });
    if let Some(Some((old, was_first))) = gone {
        counted::release(old);
        if was_first {
            counted::release(menu);
        }
    }
    redraw(new);
}

// ----- Submenus -----

fn open_submenu(entry: &Entry) {
    let sections = sections(entry.element);
    let heading = Heading {
        title: entry.title.clone(),
        leads_back: true,
    };
    with_shown(|shown| {
        let Some(parent) = shown.panels.last() else { return };
        let (behind, parent_frame) = (parent.view, frame_of(parent.view));
        let size = frame_of(shown.cover).size;
        let (panel, mut frame) = make_panel(
            &shown.request,
            entry.element,
            &heading,
            sections,
            size.width,
            size.height,
        );
        // It lies on the row it came from, as far as the window lets it.
        let row = parent.rows.iter().find(|row| row.entry.element == entry.element);
        let row_top = row.map_or(0.0, |row| row.frame.origin.y - offset_of(parent.rows_view));
        frame.size.height = panel.rows_height.min(size.height - 2.0 * MARGIN);
        let top = (parent_frame.origin.y + row_top).min(size.height - MARGIN - frame.size.height);
        frame.origin.y = top.max(MARGIN);
        add_panel(shown.cover, &panel, frame);
        let anchor = Rect::new(
            parent_frame.origin.x,
            parent_frame.origin.y + row_top,
            panel::WIDTH,
            44.0,
        );
        grow(&panel, frame, anchor);
        animate_here(
            OPEN_SECONDS,
            None,
            || {
                let middle = nearest(parent_frame, parent_frame);
                send_struct(behind, "setTransform:", scaled_about(parent_frame, middle, BEHIND.0));
                set_float_of(behind, "setAlpha:", BEHIND.1);
            },
            None,
        );
        shown.panels.push(panel);
    });
}

fn close_submenu() {
    let gone = with_shown(|shown| {
        let gone = if shown.panels.len() > 1 {
            shown.panels.pop()
        } else {
            None
        };
        let below = shown.panels.last().map_or(0, |panel| panel.view);
        gone.map(|panel| (panel, below))
    });
    let Some(Some((panel, below))) = gone else { return };
    animate_here(
        CLOSE_SECONDS,
        None,
        || {
            set_float_of(panel.view, "setAlpha:", 0.0);
            send_struct(below, "setTransform:", IDENTITY);
            set_float_of(below, "setAlpha:", 1.0);
        },
        Some(Box::new(move |_| {
            runtime::send(panel.view, "removeFromSuperview", &[]);
        })),
    );
}

// ----- Touches -----

fn offset_of(rows_view: Id) -> f64 {
    crate::apple::shared::asking::ask::<Point>(rows_view, "contentOffset").y
}

/// What lies under a point of the window.
enum Under {
    Row(usize, Entry),
    /// The title row of a submenu.
    Back,
    /// A panel behind the one in front.
    OtherPanel,
    Panel,
    Nothing,
}

fn under(point: Point) -> Under {
    with_shown(|shown| {
        let Some(front) = shown.panels.last() else {
            return Under::Nothing;
        };
        let frame = frame_of(front.view);
        if !holds(&frame, point) {
            let behind = &shown.panels[..shown.panels.len() - 1];
            let is_behind = behind.iter().any(|panel| holds(&frame_of(panel.view), point));
            return if is_behind { Under::OtherPanel } else { Under::Nothing };
        }
        let inside = Point {
            x: point.x - frame.origin.x,
            y: point.y - frame.origin.y + offset_of(front.rows_view),
        };
        if front.back.is_some_and(|back| holds(&back, inside)) {
            return Under::Back;
        }
        match front.row_at(inside) {
            Some(row) => Under::Row(row, front.rows[row].entry.clone()),
            None => Under::Panel,
        }
    })
    .unwrap_or(Under::Nothing)
}

/// The finger is at `point`: darkens the row there, and opens a submenu it rests on.
pub(super) fn finger_moved(point: Point) {
    let slides = with_shown(|shown| match shown.opened_at {
        Some(from) if (point.x - from.x).hypot(point.y - from.y) < SLIDE_START => false,
        _ => {
            shown.opened_at = None;
            true
        }
    });
    if slides != Some(true) {
        return;
    }
    let found = under(point);
    let row = match &found {
        Under::Row(row, _) => Some(*row),
        _ => None,
    };
    let press = with_shown(|shown| {
        let changed = shown.panels.last_mut().is_some_and(|panel| panel.press(row));
        shown.presses += u64::from(changed);
        changed.then_some(shown.presses)
    });
    if let (Some(Some(press)), Under::Row(_, entry)) = (press, found) {
        tick();
        if entry.kind == Kind::Submenu {
            let rested = move || {
                if with_shown(|shown| shown.presses) == Some(press) {
                    open_submenu(&entry);
                }
            };
            run_loop::post_after(REST_SECONDS, Box::new(rested));
        }
    }
}

/// The light tap an iPhone gives with each new row under a sliding finger.
fn tick() {
    let feedback = runtime::send(runtime::class_named("UISelectionFeedbackGenerator"), "alloc", &[]);
    let feedback = runtime::send(feedback, "init", &[]);
    runtime::send(feedback, "selectionChanged", &[]);
    counted::release(feedback);
}

/// The finger has been lifted at `point`. One that opened the menu and never moved leaves it open.
pub(super) fn finger_lifted(point: Point) {
    finger_moved(point);
    let still = with_shown(|shown| {
        shown.presses += 1;
        if let Some(panel) = shown.panels.last_mut() {
            panel.press(None);
        }
        shown.opened_at.take().is_some()
    });
    if still == Some(false) {
        choose_at(point, true);
    }
}

fn choose_at(point: Point, closes_beside: bool) {
    match under(point) {
        Under::Row(_, entry) => choose(&entry),
        Under::Back | Under::OtherPanel => close_submenu(),
        Under::Nothing if closes_beside => close(),
        Under::Nothing | Under::Panel => {}
    }
}

fn choose(entry: &Entry) {
    if entry.kind == Kind::Submenu {
        open_submenu(entry);
        return;
    }
    let source = with_shown(|shown| shown.request.source).unwrap_or(0);
    for object in [source, entry.element] {
        counted::retain(object);
    }
    if entry.keeps_menu {
        elements::run(entry, source);
        let menu = with_shown(|shown| shown.panels.last().map_or(0, |panel| panel.menu));
        redraw(menu.unwrap_or(0));
    } else {
        close();
        elements::run(entry, source);
    }
    super::buttons::chosen(source, entry);
    for object in [source, entry.element] {
        counted::release(object);
    }
}

fn finger_at(touches: Id, view: Id) -> Point {
    location_in(runtime::send(touches, "anyObject", &[]), view)
}

extern "C" fn began(this: Id, _: Sel, touches: Id, _event: Id) {
    let point = finger_at(touches, this);
    with_shown(|shown| shown.opened_at = None);
    finger_moved(point);
}

extern "C" fn moved(this: Id, _: Sel, touches: Id, _event: Id) {
    finger_moved(finger_at(touches, this));
}

extern "C" fn ended(this: Id, _: Sel, touches: Id, _event: Id) {
    finger_lifted(finger_at(touches, this));
}

extern "C" fn cancelled(_: Id, _: Sel, _touches: Id, _event: Id) {
    with_shown(|shown| shown.panels.last_mut().map(|panel| panel.press(None)));
}

/// A tap on a panel whose rows scroll.
extern "C" fn tapped(this: Id, _: Sel, tap: Id) {
    let selector = runtime::sel("locationInView:");
    let Some(imp) = runtime::imp_for(tap, selector) else {
        return;
    };
    let place: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(imp) };
    choose_at(place(tap, selector, this), false);
}

// ----- Closing -----

/// Whether the open menu belongs to `source`.
pub(super) fn is_open_for(source: Id) -> bool {
    with_shown(|shown| shown.request.source == source) == Some(true)
}

/// Closes the open menu, if there is one.
pub(super) fn close() {
    let shown = SHOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    let Some(shown) = shown else { return };
    let Shown {
        cover, request, panels, ..
    } = shown;
    runtime::send(cover, "setUserInteractionEnabled:", &[0]);
    (request.closing)();
    let views: Vec<(Id, Rect)> = panels.iter().map(|panel| (panel.view, frame_of(panel.view))).collect();
    let (menu, source, anchor) = (request.menu, request.source, request.anchor);
    animate_here(
        CLOSE_SECONDS,
        None,
        || {
            for &(view, frame) in &views {
                send_struct(
                    view,
                    "setTransform:",
                    scaled_about(frame, nearest(frame, anchor), SMALLEST),
                );
                set_float_of(view, "setAlpha:", 0.0);
            }
        },
        Some(Box::new(move |_| {
            runtime::send(cover, "removeFromSuperview", &[]);
            counted::release(cover);
            drop(panels);
            elements::closed(menu);
            counted::release(menu);
            counted::release(source);
        })),
    );
}

/// The place of a view in its window, and the window.
pub(in crate::apple::screens::controls) fn place_in_window(view: Id) -> Option<(Id, Rect)> {
    let window = window_of(view);
    let size = frame_of(view).size;
    let whole = Rect::new(0.0, 0.0, size.width, size.height);
    (window != 0).then(|| (window, convert_rect(view_to_window(view), whole)))
}
