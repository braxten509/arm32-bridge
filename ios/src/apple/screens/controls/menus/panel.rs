//! One panel of a menu: its rows with titles, pictures and marks, laid out as on an iPhone.
//!
//! Used by `super::showing`. Uses `super::elements`, `controls::{helpers, fonts}`, `graphics::drawing` for the size of
//! texts, and UIKit's own labels, pictures and blur through `apple_objects::runtime`.
//!
//! Main parts, in order: the measures, `Panel` and `Row`, `make`, the kinds of rows, and pressing a row.

use super::elements::{Entry, Kind, Section};
use crate::apple::core_data::string;
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::graphics::drawing::text_box;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::fonts::{font, BOLD_FONT, SYSTEM_FONT};
use crate::apple::screens::controls::helpers::{
    colored, frame_of, new_view_named, send_point, set_float_of, set_frame,
};
use crate::apple::screens::controls::{is_symbol_image, resolve_symbol_image, symbol_configuration_for_font};
use crate::apple::screens::views::image_points;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

pub(super) const WIDTH: f64 = 250.0;
const CORNER: f64 = 13.0;
/// The newer looks: a glass box with rounder corners.
const NEWER_CORNER: f64 = 26.0;
const ROW_HEIGHT: f64 = 44.0;
const ABOVE_TITLE: f64 = 11.0;
const EDGE: f64 = 16.0;
/// Where titles begin when a row of the panel has a mark in front of its title.
const MARKED_EDGE: f64 = 34.0;
/// The room at the right end for a picture, and the most a picture may take of it.
const PICTURE_ROOM: f64 = 40.0;
const PICTURE_SIZE: f64 = 24.0;
const THICK_LINE: f64 = 8.0;
const THIN_LINE: f64 = 0.5;
const PALETTE_PICTURE: f64 = 28.0;
/// Elements three in a row show a picture with a title below it.
const SIDE_BY_SIDE_HEIGHT: f64 = 66.0;

const TITLE_FONT: (&str, f64) = (SYSTEM_FONT, 17.0);
const SUBTITLE_FONT: (&str, f64) = (SYSTEM_FONT, 13.0);
const HEADER_FONT: (&str, f64) = (SYSTEM_FONT, 12.0);
const SMALL_FONT: (&str, f64) = (SYSTEM_FONT, 13.0);
/// `NSLineBreakByTruncatingTail`
const CUT_END: usize = 4;
/// `UIBlurEffectStyleSystemMaterial`
const MATERIAL: usize = 8;
const PRESSED_COLOR: [f64; 4] = [0.5, 0.5, 0.5, 0.28];
/// `UIImageRenderingModeAlwaysTemplate`
const TEMPLATE: usize = 2;
/// `UIViewContentModeScaleAspectFit`
const FIT: usize = 1;
const CENTERED: usize = 1;

pub(super) struct Row {
    /// Where it is among the panel's contents.
    pub(super) frame: Rect,
    pub(super) entry: Entry,
    /// The view that darkens the row while a finger is on it.
    shade: Id,
}

pub(super) struct Panel {
    /// The blurred box, held until the panel goes.
    pub(super) view: Id,
    /// The scroll view with all rows, and how high they are together.
    pub(super) rows_view: Id,
    pub(super) rows_height: f64,
    pub(super) rows: Vec<Row>,
    pub(super) menu: Id,
    /// The title row of a submenu, which leads back.
    pub(super) back: Option<Rect>,
    pressed: Option<usize>,
}

/// What a panel shows besides its rows.
pub(super) struct Heading {
    pub(super) title: String,
    /// A submenu's title stands in a row that leads back.
    pub(super) leads_back: bool,
}

fn system_color(name: &str) -> Id {
    runtime::send(runtime::class_named("UIColor"), name, &[])
}

/// Builds the panel of `menu` with its rows; `turned`: the first element at the bottom, nearest to the finger.
pub(super) fn make(menu: Id, heading: &Heading, mut sections: Vec<Section>, turned: bool) -> Panel {
    if turned {
        sections.reverse();
        for section in sections.iter_mut().filter(|section| section.in_row == 1) {
            section.entries.reverse();
        }
    }
    let (class, style, corner) = if newer_looks() {
        ("UIGlassEffect", 0, NEWER_CORNER)
    } else {
        ("UIBlurEffect", MATERIAL, CORNER)
    };
    let effect = runtime::send(runtime::class_named(class), "effectWithStyle:", &[style]);
    let view = runtime::send(runtime::class_named("UIVisualEffectView"), "alloc", &[]);
    let view = runtime::send(view, "initWithEffect:", &[effect]);
    let layer = runtime::send(view, "layer", &[]);
    set_float_of(layer, "setCornerRadius:", corner);
    runtime::send(view, "setClipsToBounds:", &[1]);
    let rows_view = new_view_named("UIScrollView", Rect::new(0.0, 0.0, WIDTH, ROW_HEIGHT));
    runtime::send(rows_view, "setUserInteractionEnabled:", &[0]);
    let mut builder = Builder {
        rows_view,
        top: 0.0,
        rows: Vec::new(),
        marked: sections
            .iter()
            .flat_map(|section| &section.entries)
            .any(|entry| entry.state != 0),
    };
    let back = builder.heading(heading);
    let mut is_first = !heading.leads_back && heading.title.is_empty();
    for section in &sections {
        if !std::mem::replace(&mut is_first, false) {
            builder.thick_line();
        }
        builder.section(section);
    }
    let (rows_height, rows) = (builder.top, builder.rows);
    let content = Size {
        width: WIDTH,
        height: rows_height,
    };
    send_struct(rows_view, "setContentSize:", content);
    let holder = runtime::send(view, "contentView", &[]);
    runtime::send(holder, "addSubview:", &[rows_view]);
    counted::release(rows_view);
    Panel {
        view,
        rows_view,
        rows_height,
        rows,
        menu: counted::retain(menu),
        back,
        pressed: None,
    }
}

struct Builder {
    rows_view: Id,
    top: f64,
    rows: Vec<Row>,
    marked: bool,
}

impl Builder {
    fn heading(&mut self, heading: &Heading) -> Option<Rect> {
        if heading.leads_back {
            let row = Rect::new(0.0, 0.0, WIDTH, ROW_HEIGHT);
            let title = Rect::new(MARKED_EDGE, 0.0, WIDTH - MARKED_EDGE - EDGE, ROW_HEIGHT);
            self.label(&heading.title, (BOLD_FONT, TITLE_FONT.1), "labelColor", title);
            self.symbol(
                "chevron.down",
                13.0,
                Point {
                    x: 18.0,
                    y: ROW_HEIGHT / 2.0,
                },
                "labelColor",
            );
            self.top = ROW_HEIGHT;
            return Some(row);
        }
        if !heading.title.is_empty() {
            self.small_title(&heading.title);
        }
        None
    }

    /// The gray title of a menu or a part of one.
    fn small_title(&mut self, title: &str) {
        let room = WIDTH - 2.0 * EDGE;
        let height = text_height(title, HEADER_FONT, room, 0);
        let frame = Rect::new(EDGE, self.top + 8.0, room, height);
        let label = self.label(title, HEADER_FONT, "secondaryLabelColor", frame);
        runtime::send(label, "setNumberOfLines:", &[0]);
        self.top += height + 16.0;
        self.thin_line(0.0);
    }

    fn section(&mut self, section: &Section) {
        if !section.title.is_empty() && !section.is_palette {
            self.small_title(&section.title);
        }
        if section.in_row > 1 {
            let many = section.in_row.min(section.entries.len());
            for entries in section.entries.chunks(many) {
                self.side_by_side(entries, section);
            }
            return;
        }
        for (at, entry) in section.entries.iter().enumerate() {
            if at > 0 {
                self.thin_line(if self.marked { MARKED_EDGE } else { EDGE });
            }
            self.row(entry);
        }
    }

    fn row(&mut self, entry: &Entry) {
        let left = if self.marked { MARKED_EDGE } else { EDGE };
        let has_end = entry.image != 0 || entry.kind != Kind::Action;
        let room = WIDTH - left - if has_end { PICTURE_ROOM + 6.0 } else { EDGE };
        let title_height = text_height(&entry.title, TITLE_FONT, room, 2);
        let below = match entry.subtitle.is_empty() {
            true => 0.0,
            false => text_height(&entry.subtitle, SUBTITLE_FONT, room, 2) + 1.0,
        };
        let height = (title_height + below + 2.0 * ABOVE_TITLE).max(ROW_HEIGHT);
        let frame = Rect::new(0.0, self.top, WIDTH, height);
        let shade = self.shade(frame);
        let color = color_of(entry);
        let text_top = self.top + (height - title_height - below) / 2.0;
        let title = self.label(
            &entry.title,
            TITLE_FONT,
            color,
            Rect::new(left, text_top, room, title_height),
        );
        runtime::send(title, "setNumberOfLines:", &[2]);
        if below > 0.0 {
            let place = Rect::new(left, text_top + title_height + 1.0, room, below - 1.0);
            let subtitle = self.label(&entry.subtitle, SUBTITLE_FONT, "secondaryLabelColor", place);
            runtime::send(subtitle, "setNumberOfLines:", &[2]);
        }
        let middle = self.top + height / 2.0;
        let mark = match entry.state {
            0 => "",
            1 => "checkmark",
            _ => "minus",
        };
        if !mark.is_empty() {
            self.symbol(mark, 13.0, Point { x: 19.0, y: middle }, color);
        }
        let end = Point {
            x: WIDTH - EDGE - PICTURE_SIZE / 2.0 + 2.0,
            y: middle,
        };
        match entry.kind {
            Kind::Submenu if entry.image == 0 => self.symbol("chevron.right", 13.0, end, color),
            Kind::Submenu => {
                self.picture(entry.image, end, PICTURE_SIZE, color);
                self.symbol("chevron.right", 11.0, Point { x: 19.0, y: middle }, color);
            }
            Kind::Waiting => self.spinner(end),
            Kind::Action => self.picture(entry.image, end, PICTURE_SIZE, color),
        }
        self.end_row(frame, entry, shade);
        self.top += height;
    }

    /// Elements next to each other: pictures alone, or with small titles below them.
    fn side_by_side(&mut self, entries: &[Entry], section: &Section) {
        let titled = section.in_row == 3;
        let height = if titled { SIDE_BY_SIDE_HEIGHT } else { ROW_HEIGHT };
        let width = WIDTH / entries.len() as f64;
        let size = if section.is_palette {
            PALETTE_PICTURE
        } else {
            PICTURE_SIZE
        };
        for (at, entry) in entries.iter().enumerate() {
            let frame = Rect::new(at as f64 * width, self.top, width, height);
            let shade = self.shade(frame);
            let color = color_of(entry);
            let middle = frame.origin.x + width / 2.0;
            let picture_middle = self.top + if titled { 24.0 } else { height / 2.0 };
            if entry.state != 0 {
                self.shade_chosen(middle, picture_middle, size + 10.0);
            }
            let has_text = titled || entry.image == 0;
            if entry.image != 0 {
                self.picture(
                    entry.image,
                    Point {
                        x: middle,
                        y: picture_middle,
                    },
                    size,
                    color,
                );
            }
            if has_text {
                let text_height = text_height(&entry.title, SMALL_FONT, width - 8.0, 1);
                let top = if titled {
                    self.top + 42.0
                } else {
                    picture_middle - text_height / 2.0
                };
                let place = Rect::new(frame.origin.x + 4.0, top, width - 8.0, text_height);
                let label = self.label(&entry.title, SMALL_FONT, color, place);
                runtime::send(label, "setTextAlignment:", &[CENTERED]);
            }
            if at > 0 && !section.is_palette {
                self.line(Rect::new(frame.origin.x, self.top, THIN_LINE, height), "separatorColor");
            }
            self.end_row(frame, entry, shade);
        }
        self.top += height;
    }

    fn end_row(&mut self, frame: Rect, entry: &Entry, shade: Id) {
        self.rows.push(Row {
            frame,
            entry: entry.clone(),
            shade,
        });
    }

    // ----- The parts of rows -----

    fn add(&self, view: Id) -> Id {
        runtime::send(self.rows_view, "addSubview:", &[view]);
        counted::release(view);
        view
    }

    fn shade(&self, frame: Rect) -> Id {
        let shade = self.add(new_view_named("UIView", frame));
        runtime::send(shade, "setBackgroundColor:", &[colored(PRESSED_COLOR)]);
        runtime::send(shade, "setHidden:", &[1]);
        shade
    }

    /// The round mark behind a chosen picture.
    fn shade_chosen(&self, across: f64, down: f64, size: f64) {
        let frame = Rect::new(across - size / 2.0, down - size / 2.0, size, size);
        let shade = self.add(new_view_named("UIView", frame));
        runtime::send(shade, "setBackgroundColor:", &[colored(PRESSED_COLOR)]);
        set_float_of(runtime::send(shade, "layer", &[]), "setCornerRadius:", size / 2.0);
    }

    fn label(&self, text: &str, look: (&str, f64), color: &str, frame: Rect) -> Id {
        let label = self.add(new_view_named("UILabel", frame));
        runtime::send(label, "setText:", &[string::hand_out(text)]);
        runtime::send(label, "setFont:", &[font(look.0, look.1)]);
        runtime::send(label, "setTextColor:", &[system_color(color)]);
        runtime::send(label, "setLineBreakMode:", &[CUT_END]);
        label
    }

    fn picture(&self, image: Id, middle: Point, most: f64, color: &str) {
        if image == 0 {
            return;
        }
        let symbol_configuration = if is_symbol_image(image) {
            symbol_configuration_for_font(font(TITLE_FONT.0, TITLE_FONT.1))
        } else {
            0
        };
        let Size { width, height } = image_points(resolve_symbol_image(image, symbol_configuration));
        let fit = (most / width.max(1.0)).min(most / height.max(1.0)).min(1.0);
        let (width, height) = (width * fit, height * fit);
        let frame = Rect::new(middle.x - width / 2.0, middle.y - height / 2.0, width, height);
        let view = self.add(new_view_named("UIImageView", frame));
        if symbol_configuration != 0 {
            runtime::send(view, "setPreferredSymbolConfiguration:", &[symbol_configuration]);
        }
        runtime::send(view, "setContentMode:", &[FIT]);
        runtime::send(view, "setTintColor:", &[system_color(color)]);
        runtime::send(view, "setImage:", &[image]);
    }

    fn symbol(&self, name: &str, size: f64, middle: Point, color: &str) {
        let image = runtime::send(
            runtime::class_named("UIImage"),
            "systemImageNamed:",
            &[string::hand_out(name)],
        );
        if image != 0 {
            let image = runtime::send(image, "imageWithRenderingMode:", &[TEMPLATE]);
            self.picture(image, middle, size, color);
        }
    }

    fn spinner(&self, middle: Point) {
        let frame = Rect::new(middle.x - 10.0, middle.y - 10.0, 20.0, 20.0);
        let spinner = self.add(new_view_named("UIActivityIndicatorView", frame));
        send_point(spinner, "setCenter:", middle);
        runtime::send(spinner, "startAnimating", &[]);
    }

    fn line(&self, frame: Rect, color: &str) {
        let line = self.add(new_view_named("UIView", frame));
        runtime::send(line, "setBackgroundColor:", &[system_color(color)]);
    }

    fn thin_line(&mut self, left: f64) {
        self.line(Rect::new(left, self.top, WIDTH - left, THIN_LINE), "separatorColor");
        self.top += THIN_LINE;
    }

    fn thick_line(&mut self) {
        let frame = Rect::new(0.0, self.top, WIDTH, THICK_LINE);
        self.line(frame, "tertiarySystemFillColor");
        self.top += THICK_LINE;
    }
}

fn text_height(text: &str, look: (&str, f64), width: f64, lines: isize) -> f64 {
    let one = text_box("Ag", &(look.0.into(), look.1), f64::INFINITY, 1, CUT_END as isize).1;
    text_box(text, &(look.0.into(), look.1), width, lines, CUT_END as isize)
        .1
        .max(one)
}

fn color_of(entry: &Entry) -> &'static str {
    match (entry.disabled, entry.destructive) {
        (true, _) => "tertiaryLabelColor",
        (false, true) => "systemRedColor",
        (false, false) => "labelColor",
    }
}

// ----- Touches and size -----

impl Panel {
    /// Gives the panel its place; rows that do not fit are scrolled to.
    pub(super) fn place(&self, frame: Rect) {
        set_frame(self.view, frame);
        set_frame(self.rows_view, Rect::new(0.0, 0.0, frame.size.width, frame.size.height));
        let scrolls = self.rows_height > frame.size.height + 0.5;
        runtime::send(self.rows_view, "setUserInteractionEnabled:", &[usize::from(scrolls)]);
    }

    pub(super) fn scrolls(&self) -> bool {
        self.rows_height > frame_of(self.view).size.height + 0.5
    }

    /// The row at a point among the rows, if it can be chosen.
    pub(super) fn row_at(&self, point: Point) -> Option<usize> {
        let at = self.rows.iter().position(|row| holds(&row.frame, point))?;
        let entry = &self.rows[at].entry;
        (!entry.disabled && entry.kind != Kind::Waiting).then_some(at)
    }

    /// Darkens the row under the finger; whether it is another one than before.
    pub(super) fn press(&mut self, row: Option<usize>) -> bool {
        if self.pressed == row {
            return false;
        }
        for (at, hidden) in [(self.pressed, 1), (row, 0)] {
            if let Some(row) = at.and_then(|at| self.rows.get(at)) {
                runtime::send(row.shade, "setHidden:", &[hidden]);
            }
        }
        self.pressed = row;
        true
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        counted::release(self.menu);
        counted::release(self.view);
    }
}

pub(super) fn holds(frame: &Rect, point: Point) -> bool {
    let (across, down) = (point.x - frame.origin.x, point.y - frame.origin.y);
    (0.0..frame.size.width).contains(&across) && (0.0..frame.size.height).contains(&down)
}
