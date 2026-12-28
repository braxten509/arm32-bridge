//! `UISegmentedControl`: a row of segments of which one is chosen (or, if momentary, pressed).
//!
//! Used by `super::register`. Uses `super::{control, control_parts, fonts, helpers, segments}`,
//! `core_data::collections`, `graphics::{animation, geometry}`, `screens::touch`,
//! `shared::{object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: sizes and colours, `register`, layout and drawing of the parts, and the
//! choosing of a segment by touch or by the game.
//!
//! The segments themselves (titles, images, widths) are kept by `segments`.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::auto_layout::own_size_changed;
use super::control::{control_set_enabled, send_actions, state_get, state_set_kept};
use super::control_parts::{
    add_part, center_of, color_or, kept_part, paint, round, shadow, slide, view_init, write, VALUE_CHANGED,
};
use super::fonts::{font, font_name_and_size, MEDIUM_FONT, SYSTEM_FONT};
use super::helpers::{frame_of, get_flag, get_id, set_frame, text_of, view_class, Insets};
use super::segments::{self, Segment};
use crate::apple::core_data::collections;
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::graphics::animation::Value;
use crate::apple::graphics::drawing::{rich_box, Rich, Style};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::touch;
use crate::apple::screens::traits::{shade, Shade};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UISegmentedControlNoSegment`.
const NO_SEGMENT: isize = -1;
const HEIGHT: f64 = 32.0;
const BOTTOM_INSET: f64 = 1.0;
const ALIGNMENT_INSETS: Insets = Insets {
    top: 0.0,
    left: 0.0,
    bottom: BOTTOM_INSET,
    right: 0.0,
};
const CORNER: f64 = 9.0;
const PILL_CORNER: f64 = 7.0;
const PILL_INSET: f64 = 2.0;
const TITLE_SIZE: f64 = 13.0;
const TAIL_TRUNCATION: isize = 4;
/// Room beside a title or image when the control sizes itself.
const SEGMENT_PADDING: f64 = 18.0;
const DIVIDER_WIDTH: f64 = 1.0;
/// With the looks of iOS 26 dividers take no room, and no segment is narrower than this.
const NEWER_LEAST_WIDTH: f64 = 32.0;
/// Rounding errors smaller than this do not count as another point.
const WIDTH_ERROR: f64 = 1e-3;
const DIVIDER_HEIGHT: f64 = 16.0;
const DISABLED_ALPHA: f64 = 0.5;
const FILL: Shade = ([0.463, 0.463, 0.502, 0.12], [0.463, 0.463, 0.502, 0.24]);
const PILL: Shade = ([1.0, 1.0, 1.0, 1.0], [0.388, 0.388, 0.4, 1.0]);
const DIVIDER: Shade = ([0.56, 0.56, 0.58, 0.3], [0.56, 0.56, 0.58, 0.3]);
const TITLE: Shade = ([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]);
const DISABLED_TITLE: Shade = ([0.0, 0.0, 0.0, 0.3], [1.0, 1.0, 1.0, 0.3]);
/// `UIControlStateNormal` and `UIControlStateSelected`, the title looks a game may set.
const STATE_NORMAL: usize = 0;
const STATE_SELECTED: usize = 4;
/// `UIViewContentModeCenter`.
const CONTENT_MODE_CENTER: usize = 4;

/// Registers `UISegmentedControl`.
pub(super) fn register() {
    let class = view_class("UISegmentedControl", "UIControl");
    methods(
        class,
        &[
            ("initWithFrame:", init_with_frame as usize),
            ("initWithItems:", init_with_items as usize),
            ("sizeThatFits:", size_that_fits as usize),
            ("intrinsicContentSize", intrinsic_size as usize),
            ("alignmentRectInsets", alignment_insets as usize),
            ("viewForFirstBaselineLayout", first_baseline_view as usize),
            ("viewForLastBaselineLayout", last_baseline_view as usize),
            ("layoutSubviews", layout as usize),
            ("setEnabled:", set_enabled as usize),
            ("selectedSegmentIndex", selected_index as usize),
            ("setSelectedSegmentIndex:", set_selected_index as usize),
            ("isMomentary", momentary as usize),
            ("setMomentary:", set_momentary as usize),
            ("apportionsSegmentWidthsByContent", apportions as usize),
            ("setApportionsSegmentWidthsByContent:", set_apportions as usize),
            ("tintColor", tint as usize),
            ("setTintColor:", set_tint as usize),
            ("selectedSegmentTintColor", pill_tint as usize),
            ("setSelectedSegmentTintColor:", set_pill_tint as usize),
            ("segmentedControlStyle", bar_style as usize),
            ("setSegmentedControlStyle:", set_bar_style as usize),
            ("setTitleTextAttributes:forState:", set_title_attributes as usize),
            ("titleTextAttributesForState:", title_attributes as usize),
            ("setBackgroundImage:forState:barMetrics:", set_background_image as usize),
            ("backgroundImageForState:barMetrics:", background_image as usize),
            (
                "setDividerImage:forLeftSegmentState:rightSegmentState:barMetrics:",
                set_divider_image as usize,
            ),
            (
                "dividerImageForLeftSegmentState:rightSegmentState:barMetrics:",
                divider_image as usize,
            ),
            ("endTrackingWithTouch:withEvent:", end_tracking as usize),
        ],
    );
    segments::register(class);
}

define_property!(momentary, set_momentary, "momentary", bool, false);
define_property!(apportions, set_apportions_value, "apportions", bool, false);
define_property!(tint, set_tint_value, "tintColor", id, 0);
define_property!(pill_tint, set_pill_tint_value, "pillTintColor", id, 0);
define_property!(bar_style, set_bar_style, "segmentStyle", isize, 0);

/// The chosen segment, or `NO_SEGMENT`.
pub(super) extern "C" fn selected_index(this: Id, _: Sel) -> isize {
    property_get(this, "selectedSegment").map_or(NO_SEGMENT, |index| index as isize)
}

/// Stores the chosen segment without drawing or telling anyone.
pub(super) fn store_selected(this: Id, index: isize) {
    property_set(this, "selectedSegment", index as u64);
}

/// The title attributes' font and colour for a segment that is or is not chosen.
fn title_look(this: Id, chosen: bool) -> (Id, [f64; 4]) {
    let state = if chosen { STATE_SELECTED } else { STATE_NORMAL };
    let attributes = state_get(this, "titleAttributes", state);
    let entry = |name: &str| {
        if attributes == 0 {
            0
        } else {
            collections::dictionary_named(attributes, name)
        }
    };
    let title_font = match entry("NSFont") {
        0 => font(if chosen { MEDIUM_FONT } else { SYSTEM_FONT }, TITLE_SIZE),
        own => own,
    };
    let color = crate::apple::graphics::drawing::color_rgba(entry("NSColor")).unwrap_or(shade(TITLE));
    (title_font, color)
}

/// How wide a segment's own contents are, measured in the wider of normal and selected title fonts.
fn content_width(this: Id, segment: &Segment) -> f64 {
    if segment.image != 0 {
        let width = crate::apple::screens::views::image_points(segment.image).width;
        return if width.is_finite() { width.max(0.0) } else { 0.0 };
    }
    let title = text_of(segment.title);
    if title.is_empty() {
        return 0.0;
    }
    let measure = |chosen: bool| {
        let (title_font, _) = title_look(this, chosen);
        let style = Style {
            font: font_name_and_size(title_font),
            ..Style::default()
        };
        let (width, _) = rich_box(&Rich::plain(&title, style), f64::INFINITY, 1, TAIL_TRUNCATION);
        if width.is_finite() {
            width.max(0.0)
        } else {
            0.0
        }
    };
    measure(false).max(measure(true))
}

fn divider_width(this: Id) -> f64 {
    let image = state_get(this, "dividerImage", STATE_NORMAL << 16 | STATE_NORMAL);
    if image != 0 {
        let width = crate::apple::screens::views::image_points(image).width;
        if width.is_finite() && width >= 0.0 {
            return width;
        }
    }
    if newer_looks() {
        0.0
    } else {
        DIVIDER_WIDTH
    }
}

/// How wide a segment wants to be: its contents in whole points, and the room beside them.
fn natural_width(this: Id, segment: &Segment) -> f64 {
    let width = (content_width(this, segment) - WIDTH_ERROR).ceil() + SEGMENT_PADDING;
    if newer_looks() {
        width.max(NEWER_LEAST_WIDTH)
    } else {
        width
    }
}

/// Each segment's width in a control `total` points wide: set widths first, the rest shared evenly
/// (or by their contents).
fn widths(this: Id, list: &[Segment], total: f64) -> Vec<f64> {
    let total = total - list.len().saturating_sub(1) as f64 * divider_width(this);
    let fixed: f64 = list.iter().map(|segment| segment.width.max(0.0)).sum();
    let free = list.iter().filter(|segment| segment.width <= 0.0).count() as f64;
    let room = (total - fixed).max(0.0);
    let weight = |segment: &Segment| {
        if apportions(this, 0) {
            natural_width(this, segment)
        } else {
            1.0
        }
    };
    let weights: f64 = list.iter().filter(|segment| segment.width <= 0.0).map(weight).sum();
    list.iter()
        .map(|segment| {
            if segment.width > 0.0 {
                segment.width
            } else if weights > 0.0 {
                room * weight(segment) / weights
            } else {
                room / free.max(1.0)
            }
        })
        .collect()
}

/// The size that shows every segment's contents.
pub(super) fn natural_size(this: Id) -> Size {
    let list = segments::list(this);
    if list.is_empty() {
        return Size {
            width: 0.0,
            height: HEIGHT,
        };
    }
    let widest = list
        .iter()
        .map(|segment| natural_width(this, segment))
        .fold(0.0, f64::max);
    let dividers = list.len().saturating_sub(1) as f64 * divider_width(this);
    let width = list
        .iter()
        .map(|segment| {
            if segment.width > 0.0 {
                segment.width
            } else if apportions(this, 0) {
                natural_width(this, segment)
            } else {
                widest
            }
        })
        .sum::<f64>()
        + dividers;
    Size {
        width: width.ceil(),
        height: HEIGHT,
    }
}

/// Reusable child views inside one `UISegmentedControl`'s body so redraws do not leak views.
#[derive(Clone)]
struct SegmentParts {
    background_image: Id,
    dividers_layer: Id,
    pill: Id,
    content_layer: Id,
    dividers: Vec<Id>,
    labels: Vec<Id>,
    images: Vec<Id>,
}

fn segment_parts_table() -> &'static Mutex<HashMap<Id, SegmentParts>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, SegmentParts>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn ensure_parts(this: Id, body: Id, count: usize) -> SegmentParts {
    let existing = segment_parts_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .cloned();
    let mut parts = match existing {
        Some(parts) => parts,
        None => SegmentParts {
            background_image: add_part(body, "UIImageView", Rect::default()),
            dividers_layer: add_part(body, "UIView", Rect::default()),
            pill: add_part(body, "UIView", Rect::default()),
            content_layer: add_part(body, "UIView", Rect::default()),
            dividers: Vec::new(),
            labels: Vec::new(),
            images: Vec::new(),
        },
    };
    while parts.dividers.len() < count {
        parts
            .dividers
            .push(add_part(parts.dividers_layer, "UIView", Rect::default()));
    }
    while parts.labels.len() < count {
        parts
            .labels
            .push(add_part(parts.content_layer, "UILabel", Rect::default()));
    }
    while parts.images.len() < count {
        parts
            .images
            .push(add_part(parts.content_layer, "UIImageView", Rect::default()));
    }
    segment_parts_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(this, parts.clone());
    parts
}

/// Updates the segments' reusable parts; `from` slides the chosen segment's marker from where it was.
pub(super) fn refresh(this: Id, from: Option<Point>) {
    let body = kept_part(this, "segmentBody", this, "UIView");
    let size = frame_of(this).size;
    let full = Rect::new(0.0, 0.0, size.width, size.height);
    set_frame(body, full);
    let list = segments::list(this);
    let parts = ensure_parts(this, body, list.len());
    set_frame(parts.dividers_layer, full);
    set_frame(parts.content_layer, full);
    let background = state_get(this, "backgroundImage", STATE_NORMAL);
    if background == 0 {
        runtime::send(parts.background_image, "setHidden:", &[1]);
        paint(body, color_or(this, "segmentBackground", shade(FILL)));
        round(body, if newer_looks() { size.height / 2.0 } else { CORNER });
    } else {
        set_frame(parts.background_image, full);
        runtime::send(parts.background_image, "setImage:", &[background]);
        runtime::send(parts.background_image, "setHidden:", &[0]);
    }
    let widths = widths(this, &list, size.width);
    let selected = if momentary(this, 0) {
        NO_SEGMENT
    } else {
        selected_index(this, 0)
    };
    let between = divider_width(this);
    let mut has_pill = false;
    let mut x = 0.0;
    for (index, (segment, width)) in list.iter().zip(&widths).enumerate() {
        let chosen = index as isize == selected;
        let area = Rect::new(x, 0.0, *width, size.height);
        let divider = parts.dividers[index];
        if chosen {
            has_pill = true;
            runtime::send(divider, "setHidden:", &[1]);
            let inside = Rect::new(
                x + PILL_INSET,
                PILL_INSET,
                (width - 2.0 * PILL_INSET).max(0.0),
                (size.height - 2.0 * PILL_INSET).max(0.0),
            );
            set_frame(parts.pill, inside);
            let color = color_or(this, "pillTintColor", color_or(this, "tintColor", shade(PILL)));
            paint(parts.pill, color);
            round(
                parts.pill,
                if newer_looks() {
                    inside.size.height / 2.0
                } else {
                    PILL_CORNER
                },
            );
            shadow(parts.pill, 0.12, 4.0, 2.0);
            runtime::send(parts.pill, "setHidden:", &[0]);
            if let Some(from) = from {
                slide(parts.pill, "position", Value::Point(from));
            }
            property_set(this, "pillPart", parts.pill as u64);
        } else if index > 0 && index as isize != selected + 1 {
            let line = Rect::new(
                x - (between + 1.0) / 2.0,
                (size.height - DIVIDER_HEIGHT) / 2.0,
                1.0,
                DIVIDER_HEIGHT,
            );
            set_frame(divider, line);
            paint(divider, shade(DIVIDER));
            runtime::send(divider, "setHidden:", &[0]);
        } else {
            runtime::send(divider, "setHidden:", &[1]);
        }
        let inner = Rect::new(
            area.origin.x + segment.offset.width,
            segment.offset.height,
            area.size.width,
            area.size.height,
        );
        let (title_font, mut color) = title_look(this, chosen);
        if !segment.enabled {
            color = shade(DISABLED_TITLE);
        }
        let label = parts.labels[index];
        let image = parts.images[index];
        if segment.image != 0 {
            runtime::send(label, "setHidden:", &[1]);
            set_frame(image, inner);
            runtime::send(image, "setContentMode:", &[CONTENT_MODE_CENTER]);
            runtime::send(image, "setImage:", &[segment.image]);
            let alpha = if segment.enabled { 1.0 } else { DISABLED_ALPHA };
            send_struct(image, "setAlpha:", alpha);
            runtime::send(image, "setHidden:", &[0]);
        } else {
            runtime::send(image, "setHidden:", &[1]);
            write(label, inner, &text_of(segment.title), title_font, color);
            runtime::send(label, "setHidden:", &[0]);
        }
        x += width + between;
    }
    for index in list.len()..parts.dividers.len() {
        runtime::send(parts.dividers[index], "setHidden:", &[1]);
        runtime::send(parts.labels[index], "setHidden:", &[1]);
        runtime::send(parts.images[index], "setHidden:", &[1]);
    }
    if !has_pill {
        runtime::send(parts.pill, "setHidden:", &[1]);
        property_set(this, "pillPart", 0);
    }
    let alpha = if get_flag(this, "enabled", true) {
        1.0
    } else {
        DISABLED_ALPHA
    };
    send_struct(body, "setAlpha:", alpha);
}

extern "C" fn init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    let this = view_init(this, frame);
    refresh(this, None);
    this
}

/// `-initWithItems:`: titles and images, sized to fit them.
extern "C" fn init_with_items(this: Id, _: Sel, items: Id) -> Id {
    let this = view_init(this, Rect::default());
    segments::take_items(this, &collections::array_items(items));
    let size = natural_size(this);
    view_init(this, Rect::new(0.0, 0.0, size.width, size.height));
    refresh(this, None);
    this
}

extern "C" fn size_that_fits(this: Id, _: Sel, _size: Size) -> Size {
    natural_size(this)
}

extern "C" fn intrinsic_size(this: Id, _: Sel) -> Size {
    let size = natural_size(this);
    let height = (size.height - BOTTOM_INSET).max(0.0);
    // Without segments it does not mind how wide it is.
    if size.width > 0.0 {
        Size {
            width: size.width,
            height,
        }
    } else {
        Size { width: -1.0, height }
    }
}

extern "C" fn alignment_insets(_this: Id, _: Sel) -> Insets {
    ALIGNMENT_INSETS
}

fn baseline_view(this: Id, last: bool) -> Id {
    let list = segments::list(this);
    if list.is_empty() {
        return this;
    }
    let body = kept_part(this, "segmentBody", this, "UIView");
    let parts = ensure_parts(this, body, list.len());
    let index = if last { list.len() - 1 } else { 0 };
    parts.labels.get(index).copied().unwrap_or(this)
}

/// The font of the first or last segment's title, whose line the control stands on.
pub(super) fn line_font(this: Id, last: bool) -> Id {
    let index = if last {
        segments::list(this).len().saturating_sub(1)
    } else {
        0
    };
    title_look(this, selected_index(this, 0) == index as isize).0
}

/// Whether `method` is this file's own answer to which view a line of text stands in.
pub(super) fn is_own_line_view(method: usize) -> bool {
    method == first_baseline_view as usize || method == last_baseline_view as usize
}

extern "C" fn first_baseline_view(this: Id, _: Sel) -> Id {
    baseline_view(this, false)
}

extern "C" fn last_baseline_view(this: Id, _: Sel) -> Id {
    baseline_view(this, true)
}

extern "C" fn layout(this: Id, _: Sel) {
    refresh(this, None);
}

extern "C" fn set_enabled(this: Id, selector: Sel, enabled: u8) {
    control_set_enabled(this, selector, enabled);
    refresh(this, None);
}

/// Chooses a segment for the game: no event is sent.
extern "C" fn set_selected_index(this: Id, _: Sel, index: isize) {
    let count = segments::list(this).len() as isize;
    store_selected(this, if (0..count).contains(&index) { index } else { NO_SEGMENT });
    refresh(this, None);
}

extern "C" fn set_apportions(this: Id, selector: Sel, on: u8) {
    set_apportions_value(this, selector, on);
    own_size_changed(this);
    refresh(this, None);
}

extern "C" fn set_tint(this: Id, selector: Sel, color: Id) {
    set_tint_value(this, selector, color);
    refresh(this, None);
}

extern "C" fn set_pill_tint(this: Id, selector: Sel, color: Id) {
    set_pill_tint_value(this, selector, color);
    refresh(this, None);
}

extern "C" fn set_title_attributes(this: Id, _: Sel, attributes: Id, state: usize) {
    state_set_kept(this, "titleAttributes", state, attributes);
    own_size_changed(this);
    refresh(this, None);
}

extern "C" fn title_attributes(this: Id, _: Sel, state: usize) -> Id {
    state_get(this, "titleAttributes", state)
}

extern "C" fn set_background_image(this: Id, _: Sel, image: Id, state: usize, _metrics: isize) {
    state_set_kept(this, "backgroundImage", state, image);
    refresh(this, None);
}

extern "C" fn background_image(this: Id, _: Sel, state: usize, _metrics: isize) -> Id {
    state_get(this, "backgroundImage", state)
}

extern "C" fn set_divider_image(this: Id, _: Sel, image: Id, left: usize, right: usize, _metrics: isize) {
    state_set_kept(this, "dividerImage", left << 16 | right, image);
    own_size_changed(this);
}

extern "C" fn divider_image(this: Id, _: Sel, left: usize, right: usize, _metrics: isize) -> Id {
    state_get(this, "dividerImage", left << 16 | right)
}

/// A finger lifted on an enabled segment chooses it and sends the change.
extern "C" fn end_tracking(this: Id, _: Sel, touch_object: Id, event: Id) {
    if touch_object == 0 {
        return;
    }
    let at = touch::location_in(touch_object, this);
    let size = frame_of(this).size;
    if at.x < 0.0 || at.x >= size.width || at.y < 0.0 || at.y >= size.height {
        return;
    }
    let list = segments::list(this);
    let between = divider_width(this);
    let mut right = -between;
    let index = widths(this, &list, size.width).iter().position(|width| {
        right += width + between;
        at.x < right
    });
    let Some(index) = index.filter(|&index| list[index].enabled) else {
        return;
    };
    if !momentary(this, 0) && selected_index(this, 0) == index as isize {
        return;
    }
    let pill = get_id(this, "pillPart");
    let from = (pill != 0).then(|| center_of(pill));
    store_selected(this, index as isize);
    refresh(this, from);
    send_actions(this, VALUE_CHANGED, event);
}
