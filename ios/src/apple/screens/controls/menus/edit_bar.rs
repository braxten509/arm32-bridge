//! The bar with cut, copy, paste and a program's own commands above a selection.
//!
//! Used by `super::{edit_menu, text_commands}`. Uses `super::elements` for what a menu holds, UIKit's own views through
//! `controls::helpers`, and `screens::views::animate_here`.
//!
//! Main parts, in order: `register`, `show`, pages, touches, and `close`.
//!
//! It lies on a cover that lets every touch beside the bar through, and closes with it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use super::elements::{self, Entry, Kind};
use crate::apple::core_data::string;
use crate::apple::graphics::drawing::text_box;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls::fonts::{font, SYSTEM_FONT};
use crate::apple::screens::controls::helpers::{colored, frame_of, later, new_view_named, set_float_of, view_class};
use crate::apple::screens::touch::location_in;
use crate::apple::screens::views::{animate_here, image_points};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

const HEIGHT: f64 = 44.0;
const MARGIN: f64 = 8.0;
const FONT_SIZE: f64 = 15.0;
const BESIDE_TEXT: f64 = 15.0;
const ARROW_WIDTH: f64 = 36.0;
const LINE: f64 = 0.5;
const SHOW_SECONDS: f64 = 0.15;
/// `UIBlurEffectStyleSystemThickMaterial`
const MATERIAL: usize = 9;
const PRESSED_COLOR: [f64; 4] = [0.5, 0.5, 0.5, 0.28];
const CENTERED: usize = 1;

/// One button of the bar.
#[derive(Clone)]
enum Button {
    Element(Entry),
    Back,
    Further,
}

struct Placed {
    left: f64,
    width: f64,
    shade: Id,
    button: Button,
}

struct Bar {
    cover: Id,
    view: Id,
    buttons: Vec<Placed>,
    pages: Vec<Vec<Entry>>,
    page: usize,
    target: Rect,
    /// The program asked for the bar below what it belongs to.
    below: bool,
    source: Id,
    closing: Box<dyn FnOnce() + Send>,
}

static BAR: Mutex<Option<Bar>> = Mutex::new(None);
/// Whether the bar that opens next is wanted below its target (`UIEditMenuArrowDirectionUp`).
static NEXT_BELOW: AtomicBool = AtomicBool::new(false);

/// Says for the next bar that it should lie below what it belongs to.
pub(super) fn put_next_below(below: bool) {
    NEXT_BELOW.store(below, Ordering::Relaxed);
}

fn with_bar<Output>(work: impl FnOnce(&mut Bar) -> Output) -> Option<Output> {
    let mut bar = BAR.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    bar.as_mut().map(work)
}

pub(super) fn register() {
    methods(
        view_class("_UIEditMenuCover", "UIView"),
        &[
            ("hitTest:withEvent:", hit_test as usize),
            ("touchesBegan:withEvent:", moved as usize),
            ("touchesMoved:withEvent:", moved as usize),
            ("touchesEnded:withEvent:", ended as usize),
            ("touchesCancelled:withEvent:", cancelled as usize),
        ],
    );
}

// ----- Showing -----

/// Shows the elements of `menu` in a bar above `target` of the window, or below it where there is no room above.
pub(super) fn show(menu: Id, source: Id, window: Id, target: Rect, closing: Box<dyn FnOnce() + Send>) -> bool {
    close();
    let nothing: &dyn Fn() -> Box<dyn FnOnce() + Send> = &|| Box::new(|| {});
    let parts = elements::sections_of(menu, nothing).into_iter();
    let entries: Vec<Entry> = parts
        .flat_map(|part| part.entries)
        .filter(|entry| entry.kind != Kind::Waiting && !entry.disabled)
        .collect();
    if entries.is_empty() || window == 0 {
        return false;
    }
    let size = frame_of(window).size;
    let cover = new_view_named("_UIEditMenuCover", Rect::new(0.0, 0.0, size.width, size.height));
    runtime::send(window, "addSubview:", &[cover]);
    let bar = Bar {
        cover,
        view: 0,
        buttons: Vec::new(),
        pages: pages_of(entries, size.width - 2.0 * MARGIN),
        page: 0,
        target,
        below: NEXT_BELOW.swap(false, Ordering::Relaxed),
        source: counted::retain(source),
        closing,
    };
    *BAR.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(bar);
    show_page(0);
    true
}

fn width_of(entry: &Entry) -> f64 {
    match (entry.title.is_empty(), entry.image) {
        (true, image) if image != 0 => image_points(image).width.min(28.0) + 2.0 * BESIDE_TEXT,
        _ => {
            let font = (SYSTEM_FONT.to_string(), FONT_SIZE);
            text_box(&entry.title, &font, f64::INFINITY, 1, 0).0 + 2.0 * BESIDE_TEXT
        }
    }
}

/// Splits the elements so that each page fits the width, with room for its arrows.
fn pages_of(entries: Vec<Entry>, width: f64) -> Vec<Vec<Entry>> {
    let whole: f64 = entries.iter().map(width_of).sum();
    if whole <= width {
        return vec![entries];
    }
    let room = width - 2.0 * ARROW_WIDTH;
    let mut pages: Vec<Vec<Entry>> = vec![Vec::new()];
    let mut used = 0.0;
    for entry in entries {
        let wide = width_of(&entry).min(room);
        if used + wide > room && !pages.last().is_some_and(Vec::is_empty) {
            pages.push(Vec::new());
            used = 0.0;
        }
        used += wide;
        pages.last_mut().expect("there is a page").push(entry);
    }
    pages
}

fn show_page(page: usize) {
    let shown = with_bar(|bar| {
        let old = std::mem::take(&mut bar.view);
        bar.page = page;
        let mut buttons: Vec<Button> = Vec::new();
        buttons.extend((page > 0).then_some(Button::Back));
        buttons.extend(bar.pages[page].iter().cloned().map(Button::Element));
        buttons.extend((page + 1 < bar.pages.len()).then_some(Button::Further));
        let room = frame_of(bar.cover).size.width - 2.0 * MARGIN;
        let widths: Vec<f64> = buttons
            .iter()
            .map(|button| match button {
                Button::Element(entry) => width_of(entry).min(room - 2.0 * ARROW_WIDTH),
                Button::Back | Button::Further => ARROW_WIDTH,
            })
            .collect();
        let frame = place(bar.target, widths.iter().sum(), frame_of(bar.cover), bar.below);
        let blur = runtime::send(runtime::class_named("UIBlurEffect"), "effectWithStyle:", &[MATERIAL]);
        let view = runtime::send(runtime::class_named("UIVisualEffectView"), "alloc", &[]);
        let view = runtime::send(view, "initWithEffect:", &[blur]);
        crate::apple::screens::controls::helpers::set_frame(view, frame);
        set_float_of(runtime::send(view, "layer", &[]), "setCornerRadius:", HEIGHT / 2.0);
        runtime::send(view, "setClipsToBounds:", &[1]);
        runtime::send(view, "setUserInteractionEnabled:", &[0]);
        let holder = runtime::send(view, "contentView", &[]);
        let mut left = 0.0;
        bar.buttons.clear();
        for (button, width) in buttons.into_iter().zip(widths) {
            let shade = draw(holder, &button, left, width);
            bar.buttons.push(Placed {
                left,
                width,
                shade,
                button,
            });
            left += width;
        }
        runtime::send(bar.cover, "addSubview:", &[view]);
        counted::release(view);
        bar.view = view;
        (old, view)
    });
    let Some((old, view)) = shown else { return };
    if old != 0 {
        runtime::send(old, "removeFromSuperview", &[]);
        return;
    }
    set_float_of(view, "setAlpha:", 0.0);
    animate_here(SHOW_SECONDS, None, || set_float_of(view, "setAlpha:", 1.0), None);
}

fn place(target: Rect, width: f64, cover: Rect, wants_below: bool) -> Rect {
    let middle = target.origin.x + target.size.width / 2.0;
    let left = (middle - width / 2.0)
        .min(cover.size.width - MARGIN - width)
        .max(MARGIN);
    let above = target.origin.y - MARGIN - HEIGHT;
    let below = target.origin.y + target.size.height + MARGIN;
    let fits_below = below + HEIGHT + MARGIN <= cover.size.height;
    let top = if wants_below && fits_below {
        below
    } else if above >= MARGIN {
        above
    } else if fits_below {
        below
    } else {
        (cover.size.height - HEIGHT) / 2.0
    };
    Rect::new(left, top, width, HEIGHT)
}

fn system_color(name: &str) -> Id {
    runtime::send(runtime::class_named("UIColor"), name, &[])
}

/// Draws one button into the bar and gives the view that darkens it.
fn draw(holder: Id, button: &Button, left: f64, width: f64) -> Id {
    let add = |view: Id| {
        runtime::send(holder, "addSubview:", &[view]);
        counted::release(view);
        view
    };
    let shade = add(new_view_named("UIView", Rect::new(left, 0.0, width, HEIGHT)));
    runtime::send(shade, "setBackgroundColor:", &[colored(PRESSED_COLOR)]);
    runtime::send(shade, "setHidden:", &[1]);
    if left > 0.0 {
        let line = add(new_view_named("UIView", Rect::new(left, 10.0, LINE, HEIGHT - 20.0)));
        runtime::send(line, "setBackgroundColor:", &[system_color("separatorColor")]);
    }
    let symbol = |name: &str| {
        let class = runtime::class_named("UIImage");
        runtime::send(class, "systemImageNamed:", &[string::hand_out(name)])
    };
    let (image, title, is_red) = match button {
        Button::Element(entry) if entry.title.is_empty() => (entry.image, "", entry.destructive),
        Button::Element(entry) => (0, entry.title.as_str(), entry.destructive),
        Button::Back => (symbol("chevron.left"), "", false),
        Button::Further => (symbol("chevron.right"), "", false),
    };
    let color = system_color(if is_red { "systemRedColor" } else { "labelColor" });
    if image != 0 {
        let Size {
            width: wide,
            height: high,
        } = image_points(image);
        let fit = (18.0 / wide.max(high).max(1.0)).min(1.0);
        let (wide, high) = (wide * fit, high * fit);
        let frame = Rect::new(left + (width - wide) / 2.0, (HEIGHT - high) / 2.0, wide, high);
        let view = add(new_view_named("UIImageView", frame));
        runtime::send(view, "setContentMode:", &[1]);
        runtime::send(view, "setTintColor:", &[color]);
        runtime::send(view, "setImage:", &[image]);
    } else {
        let label = add(new_view_named(
            "UILabel",
            Rect::new(left + 4.0, 0.0, width - 8.0, HEIGHT),
        ));
        runtime::send(label, "setText:", &[string::hand_out(title)]);
        runtime::send(label, "setFont:", &[font(SYSTEM_FONT, FONT_SIZE)]);
        runtime::send(label, "setTextColor:", &[color]);
        runtime::send(label, "setTextAlignment:", &[CENTERED]);
    }
    shade
}

// ----- Touches -----

/// The bar takes touches on itself; any other one goes where it would without the bar, which then closes.
extern "C" fn hit_test(this: Id, _: Sel, point: Point, _event: Id) -> Id {
    let inside = with_bar(|bar| super::panel::holds(&frame_of(bar.view), point));
    if inside == Some(true) {
        return this;
    }
    later(close);
    0
}

fn button_at(bar: &Bar, point: Point) -> Option<usize> {
    let frame = frame_of(bar.view);
    if !super::panel::holds(&frame, point) {
        return None;
    }
    let across = point.x - frame.origin.x;
    bar.buttons
        .iter()
        .position(|placed| (placed.left..placed.left + placed.width).contains(&across))
}

fn press(bar: &Bar, pressed: Option<usize>) {
    for (at, placed) in bar.buttons.iter().enumerate() {
        runtime::send(placed.shade, "setHidden:", &[usize::from(pressed != Some(at))]);
    }
}

fn finger(touches: Id, cover: Id) -> Point {
    location_in(runtime::send(touches, "anyObject", &[]), cover)
}

extern "C" fn moved(this: Id, _: Sel, touches: Id, _event: Id) {
    let point = finger(touches, this);
    with_bar(|bar| press(bar, button_at(bar, point)));
}

extern "C" fn cancelled(_: Id, _: Sel, _touches: Id, _event: Id) {
    with_bar(|bar| press(bar, None));
}

extern "C" fn ended(this: Id, _: Sel, touches: Id, _event: Id) {
    let point = finger(touches, this);
    let chosen = with_bar(|bar| {
        press(bar, None);
        let at = button_at(bar, point)?;
        Some((bar.buttons[at].button.clone(), bar.page, bar.source))
    });
    match chosen {
        Some(Some((Button::Back, page, _))) => show_page(page - 1),
        Some(Some((Button::Further, page, _))) => show_page(page + 1),
        Some(Some((Button::Element(entry), _, source))) => choose(&entry, source),
        _ => {}
    }
}

fn choose(entry: &Entry, source: Id) {
    if entry.kind == Kind::Submenu {
        let nothing: &dyn Fn() -> Box<dyn FnOnce() + Send> = &|| Box::new(|| {});
        let inside = elements::sections_of(entry.element, nothing).into_iter();
        let entries: Vec<Entry> = inside.flat_map(|part| part.entries).collect();
        let next = with_bar(|bar| {
            let width = frame_of(bar.cover).size.width - 2.0 * MARGIN;
            bar.pages = pages_of(entries, width);
        });
        if next.is_some() {
            show_page(0);
        }
        return;
    }
    for object in [source, entry.element] {
        counted::retain(object);
    }
    if !entry.keeps_menu {
        close();
    }
    elements::run(entry, source);
    for object in [source, entry.element] {
        counted::release(object);
    }
}

// ----- Closing -----

pub(super) fn is_open() -> bool {
    with_bar(|_| ()).is_some()
}

/// Where the bar is in its window.
pub(super) fn frame() -> Rect {
    with_bar(|bar| frame_of(bar.view)).unwrap_or_default()
}

pub(super) fn close() {
    let bar = BAR.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    let Some(bar) = bar else { return };
    let (cover, view, source) = (bar.cover, bar.view, bar.source);
    (bar.closing)();
    animate_here(
        SHOW_SECONDS,
        None,
        || set_float_of(view, "setAlpha:", 0.0),
        Some(Box::new(move |_| {
            runtime::send(cover, "removeFromSuperview", &[]);
            counted::release(cover);
            counted::release(source);
        })),
    );
}
