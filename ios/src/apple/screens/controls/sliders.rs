//! `UISlider`: a track, the part of it that is filled, and a thumb the player drags.
//!
//! Used by `super::register`. Uses `super::{control, control_parts, helpers}`, `screens::touch`,
//! `graphics::{animation, geometry, layers}`, `shared::{object, properties}` and `apple_objects::runtime`.
//!
//! Games give a slider their own pictures or say where its parts go (`trackRectForBounds:`), so those
//! methods are asked every time the parts are placed.
//!
//! Main parts, in order: sizes and colors, `register`, placing the parts, where the parts are, dragging,
//! pictures, and the value with its range.

use super::auto_layout::own_size_changed;
use super::control::{
    control_set_enabled, control_state, has_any, send_actions, state_get, state_set_kept, take_kept_state_values,
};
use super::control_parts::{center_of, color_or, kept_part, paint, round, shadow, slide, view_init, VALUE_CHANGED};
use super::helpers::{get_flag, get_float, get_id, set_float, set_frame, view_class, Insets};
use super::slider_tracks;
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::graphics::animation::Value;
use crate::apple::graphics::drawing::color_rgba;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::tint_of;
use crate::apple::screens::touch;
use crate::apple::screens::traits::{shade, Shade};
use crate::apple::screens::views::{image_info, image_points, view_state};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const DEFAULT_LOWEST: f32 = 0.0;
const DEFAULT_HIGHEST: f32 = 1.0;
const TRACK_HEIGHT: f64 = 4.0;
/// The track's room at each end.
const TRACK_MARGIN: f64 = 2.0;
const THUMB_SIDE: f64 = 27.0;
/// Size reported by the default thumb for layout and fitting metrics.
const DEFAULT_THUMB_METRIC: f64 = 31.0;
/// With the looks of iOS 26: a thicker track, a wide pill for a thumb, the size that thumb counts for
/// (whatever picture the game gives it), and no alignment insets; unless the game gives the track pictures.
const NEWER_TRACK_HEIGHT: f64 = 6.0;
const NEWER_THUMB: Size = Size {
    width: 37.0,
    height: 24.0,
};
/// Of a narrow slider's track the usual thumb takes at most this much, so that a third is left to travel.
const NEWER_THUMB_SHARE: f64 = 2.0 / 3.0;
const NEWER_THUMB_METRIC: Size = Size {
    width: 37.0,
    height: HEIGHT,
};
const DEFAULT_WIDTH: f64 = 100.0;
const HEIGHT: f64 = 34.0;
/// Room between the pictures at the ends and the track.
const PICTURE_GAP: f64 = 8.0;
/// Horizontal room each end picture adds to the slider's minimum width.
const END_PICTURE_MARGIN: f64 = 11.0;
const ALIGNMENT_INSETS: Insets = Insets {
    top: 0.0,
    left: 2.0,
    bottom: 1.0,
    right: 2.0,
};
/// How far beside the thumb a finger may still take hold of it.
const TOUCH_MARGIN: f64 = 12.0;
const DISABLED_ALPHA: f64 = 0.5;
const STATE_NORMAL: usize = 0;
const WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
const BLUE: [f64; 4] = [0.0, 122.0 / 255.0, 1.0, 1.0];
const TRACK_GRAY: Shade = ([0.89, 0.89, 0.898, 1.0], [0.224, 0.224, 0.239, 1.0]);

const THUMB_PICTURE: &str = "sliderThumb";
const LEFT_PICTURE: &str = "sliderMinimumTrack";
const RIGHT_PICTURE: &str = "sliderMaximumTrack";

pub(super) fn register() {
    let slider = view_class("UISlider", "UIControl");
    methods(
        slider,
        &[
            ("initWithFrame:", init_with_frame as usize),
            ("value", value as usize),
            ("setValue:", set_value as usize),
            ("setValue:animated:", set_value_animated as usize),
            ("minimumValue", lowest as usize),
            ("setMinimumValue:", set_lowest as usize),
            ("maximumValue", highest as usize),
            ("setMaximumValue:", set_highest as usize),
            ("isContinuous", continuous as usize),
            ("setContinuous:", set_continuous as usize),
            ("minimumTrackTintColor", minimum_tint as usize),
            ("setMinimumTrackTintColor:", set_minimum_tint as usize),
            ("maximumTrackTintColor", maximum_tint as usize),
            ("setMaximumTrackTintColor:", set_maximum_tint as usize),
            ("thumbTintColor", thumb_tint as usize),
            ("setThumbTintColor:", set_thumb_tint as usize),
        ],
    );
    methods(
        slider,
        &[
            ("setThumbImage:forState:", set_thumb_image as usize),
            ("setMinimumTrackImage:forState:", set_left_image as usize),
            ("setMaximumTrackImage:forState:", set_right_image as usize),
            ("thumbImageForState:", thumb_image as usize),
            ("minimumTrackImageForState:", left_image as usize),
            ("maximumTrackImageForState:", right_image as usize),
            ("currentThumbImage", current_thumb_image as usize),
            ("currentMinimumTrackImage", current_left_image as usize),
            ("currentMaximumTrackImage", current_right_image as usize),
            ("minimumValueImage", minimum_value_image as usize),
            ("setMinimumValueImage:", set_minimum_value_image as usize),
            ("maximumValueImage", maximum_value_image as usize),
            ("setMaximumValueImage:", set_maximum_value_image as usize),
            ("minimumValueImageRectForBounds:", minimum_value_place as usize),
            ("maximumValueImageRectForBounds:", maximum_value_place as usize),
            ("trackRectForBounds:", track_place as usize),
            ("thumbRectForBounds:trackRect:value:", thumb_place as usize),
            ("layoutSubviews", layout as usize),
            ("sizeThatFits:", size_that_fits as usize),
            ("intrinsicContentSize", intrinsic_size as usize),
            ("alignmentRectInsets", alignment_insets as usize),
            ("dealloc", let_go as usize),
            ("setEnabled:", set_enabled as usize),
            ("setHighlighted:", set_highlighted as usize),
            ("tintColorDidChange", layout as usize),
            ("beginTrackingWithTouch:withEvent:", begin_tracking as usize),
            ("continueTrackingWithTouch:withEvent:", continue_tracking as usize),
            ("endTrackingWithTouch:withEvent:", end_tracking as usize),
        ],
    );
}

define_property!(continuous, set_continuous, "continuous", bool, true);
define_property!(minimum_tint, store_minimum_tint, "minimumTrackTintColor", id, 0);
define_property!(maximum_tint, store_maximum_tint, "maximumTrackTintColor", id, 0);
define_property!(thumb_tint, store_thumb_tint, "thumbTintColor", id, 0);

// ----- Placing the parts -----

fn bounds_of(this: Id) -> Rect {
    let size = view_state(this).frame.size;
    Rect::new(0.0, 0.0, size.width, size.height)
}

/// Asks a method that a game's own slider may have replaced.
fn ask_place(this: Id, message: &str) -> Rect {
    let selector = runtime::sel(message);
    let Some(found) = runtime::imp_for(this, selector) else {
        return Rect::default();
    };
    let ask: extern "C" fn(Id, Sel, Rect) -> Rect = unsafe { std::mem::transmute(found) };
    ask(this, selector, bounds_of(this))
}

fn thumb_at(this: Id, track: Rect, value: f32) -> Rect {
    let selector = runtime::sel("thumbRectForBounds:trackRect:value:");
    let Some(found) = runtime::imp_for(this, selector) else {
        return Rect::default();
    };
    let ask: extern "C" fn(Id, Sel, Rect, Rect, f32) -> Rect = unsafe { std::mem::transmute(found) };
    ask(this, selector, bounds_of(this), track, value)
}

/// Puts the track, its filled part, the thumb and the end pictures where the value says.
fn refresh(this: Id, slides: bool) {
    let track = ask_place(this, "trackRectForBounds:");
    let thumb = thumb_at(this, track, value(this, 0));
    let split = (thumb.origin.x + thumb.size.width / 2.0 - track.origin.x).clamp(0.0, track.size.width.max(0.0));
    let state = control_state(this);
    let right = kept_part(this, "sliderRightPart", this, "UIImageView");
    let left = kept_part(this, "sliderLeftPart", this, "UIImageView");
    let knob = kept_part(this, "sliderKnob", this, "UIImageView");
    let was_at = center_of(knob);

    let blue = color_rgba(tint_of(this)).unwrap_or(BLUE);
    let sides = [
        (left, LEFT_PICTURE, "minimumTrackTintColor", blue),
        (right, RIGHT_PICTURE, "maximumTrackTintColor", shade(TRACK_GRAY)),
    ];
    for (part, picture, tint, usual) in sides {
        let image = state_get(this, picture, state);
        // A picture's own height counts, and it is stretched over its side only.
        let height = if image != 0 {
            image_points(image).height
        } else {
            track.size.height
        };
        let middle = track.origin.y + track.size.height / 2.0;
        // A neutral point fills from itself to the thumb, over a track that lies all along.
        let (from, to) = match slider_tracks::neutral(this) {
            _ if part == right && slider_tracks::neutral(this).is_some() => (0.0, track.size.width),
            Some(neutral) if part == left => {
                let at = middle_at(this, track, neutral) - track.origin.x;
                (at.min(split), at.max(split))
            }
            _ if part == left => (0.0, split),
            _ => (split, track.size.width),
        };
        let place = Rect::new(
            track.origin.x + from,
            middle - height / 2.0,
            (to - from).max(0.0),
            height,
        );
        set_frame(part, place);
        show_picture(part, image);
        if image == 0 {
            paint(part, color_or(this, tint, usual));
            round(part, height / 2.0);
        } else {
            clear(part);
        }
    }

    let image = state_get(this, THUMB_PICTURE, state);
    set_frame(knob, thumb);
    show_picture(knob, image);
    if image == 0 {
        paint(knob, color_or(this, "thumbTintColor", WHITE));
        round(knob, thumb.size.height / 2.0);
        shadow(knob, 0.25, 2.0, 2.0);
    } else {
        clear(knob);
        shadow(knob, 0.0, 0.0, 0.0);
    }
    for (key, message, place) in [
        (
            "sliderLowPicture",
            "minimumValueImage",
            "minimumValueImageRectForBounds:",
        ),
        (
            "sliderHighPicture",
            "maximumValueImage",
            "maximumValueImageRectForBounds:",
        ),
    ] {
        let image = get_id(this, message);
        if image != 0 || get_id(this, key) != 0 {
            let part = kept_part(this, key, this, "UIImageView");
            set_frame(part, ask_place(this, place));
            show_picture(part, image);
        }
    }
    let alpha = if get_flag(this, "enabled", true) {
        1.0
    } else {
        DISABLED_ALPHA
    };
    for part in [left, right, knob] {
        send_struct(part, "setAlpha:", alpha);
    }
    runtime::send(knob, "setHidden:", &[usize::from(slider_tracks::is_thumbless(this))]);
    slider_tracks::lay_marks(this, track, &|part| middle_at(this, track, part));
    if slides {
        slide(knob, "position", Value::Point(was_at));
    }
}

/// Where the thumb's middle is when it stands at `part` of the way along the track.
fn middle_at(this: Id, track: Rect, part: f64) -> f64 {
    let (low, high) = (lowest(this, 0), highest(this, 0));
    let middle = |value| {
        let thumb = thumb_at(this, track, value);
        thumb.origin.x + thumb.size.width / 2.0
    };
    let first = middle(low);
    first + (middle(high) - first) * part
}

fn show_picture(part: Id, image: Id) {
    if property_get(part, "sliderShown").unwrap_or(0) as Id != image {
        property_set(part, "sliderShown", image as u64);
        runtime::send(part, "setImage:", &[image]);
    }
}

fn clear(part: Id) {
    runtime::send(part, "setBackgroundColor:", &[0]);
    round(part, 0.0);
}

/// Places the parts again when they were placed before; otherwise the first layout does it.
fn changed(this: Id) {
    if get_id(this, "sliderKnob") != 0 {
        refresh(this, false);
    }
}

extern "C" fn init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    let sized = if frame.size.width > 0.0 || frame.size.height > 0.0 {
        frame
    } else {
        Rect::new(frame.origin.x, frame.origin.y, DEFAULT_WIDTH, HEIGHT)
    };
    view_init(this, sized)
}

extern "C" fn layout(this: Id, _: Sel) {
    refresh(this, false);
}

struct Metrics {
    min_width: f64,
    content_height: f64,
    fits_height: f64,
    fixed_width: bool,
}

fn clean_size(size: Size) -> Size {
    Size {
        width: if size.width.is_finite() {
            size.width.max(0.0)
        } else {
            0.0
        },
        height: if size.height.is_finite() {
            size.height.max(0.0)
        } else {
            0.0
        },
    }
}

fn is_resizable(image: Id) -> bool {
    image_info(image).is_some_and(|info| info.caps.is_some())
}

fn metrics(this: Id) -> Metrics {
    // As Apple's: only the pictures of the normal state count, and the usual thumb only while no state has its own.
    let state = STATE_NORMAL;
    let thumb_id = state_get(this, THUMB_PICTURE, state);
    let thumb = if has_newer_look(this) {
        NEWER_THUMB_METRIC
    } else if thumb_id == 0 && has_any(this, THUMB_PICTURE) {
        Size::default()
    } else if thumb_id == 0 {
        Size {
            width: DEFAULT_THUMB_METRIC,
            height: DEFAULT_THUMB_METRIC,
        }
    } else {
        clean_size(image_points(thumb_id))
    };
    let left_id = state_get(this, LEFT_PICTURE, state);
    let right_id = state_get(this, RIGHT_PICTURE, state);
    let left_track = if left_id == 0 {
        Size::default()
    } else {
        clean_size(image_points(left_id))
    };
    let right_track = if right_id == 0 {
        Size::default()
    } else {
        clean_size(image_points(right_id))
    };
    let has_custom_track = left_id != 0 || right_id != 0;
    let fixed_width = has_custom_track && !is_resizable(left_id) && !is_resizable(right_id);
    let track_width = left_track.width.max(right_track.width);
    let track_height = if has_custom_track {
        left_track.height.max(right_track.height)
    } else {
        TRACK_HEIGHT
    };
    let min_end = clean_size(picture_size(this, "minimumValueImage"));
    let max_end = clean_size(picture_size(this, "maximumValueImage"));
    let end_width = |width: f64| if width > 0.0 { width + END_PICTURE_MARGIN } else { 0.0 };
    let min_width = thumb.width.max(track_width) + end_width(min_end.width) + end_width(max_end.width);
    let below = slider_tracks::room_below(this);
    let content_height = thumb.height.max(min_end.height).max(max_end.height).max(track_height) + below;
    let fits_height = if has_custom_track {
        content_height
    } else {
        content_height.max(HEIGHT + below)
    };
    Metrics {
        min_width,
        content_height,
        fits_height,
        fixed_width,
    }
}

/// Auto Layout content size for a plain `UISlider`, following thumb, end, and track heights.
pub(super) fn layout_size(this: Id) -> Option<Size> {
    if runtime::imp_for(this, runtime::sel("intrinsicContentSize")) != Some(intrinsic_size as usize) {
        return None;
    }
    let measured = metrics(this);
    Some(without_insets(this, &measured, measured.content_height))
}

/// The slider's own size inside its alignment insets, which a subclass may give itself.
fn without_insets(this: Id, measured: &Metrics, height: f64) -> Size {
    let insets: Insets = ask(this, "alignmentRectInsets");
    let width = if measured.fixed_width {
        (measured.min_width - insets.left - insets.right).max(0.0)
    } else {
        -1.0
    };
    Size {
        width,
        height: (height - insets.top - insets.bottom).max(0.0),
    }
}

extern "C" fn alignment_insets(this: Id, _: Sel) -> Insets {
    if has_newer_look(this) {
        Insets::default()
    } else {
        ALIGNMENT_INSETS
    }
}

/// Whether the slider is drawn and measured as iOS 26 does: a game's own track pictures keep the old way.
fn has_newer_look(this: Id) -> bool {
    newer_looks()
        && [LEFT_PICTURE, RIGHT_PICTURE]
            .iter()
            .all(|key| state_get(this, key, STATE_NORMAL) == 0)
}

fn track_height(this: Id) -> f64 {
    if has_newer_look(this) {
        NEWER_TRACK_HEIGHT
    } else {
        TRACK_HEIGHT
    }
}

fn track_margin(this: Id) -> f64 {
    if has_newer_look(this) {
        0.0
    } else {
        TRACK_MARGIN
    }
}

extern "C" fn intrinsic_size(this: Id, _: Sel) -> Size {
    let measured = metrics(this);
    without_insets(this, &measured, measured.fits_height)
}

extern "C" fn size_that_fits(this: Id, _: Sel, size: Size) -> Size {
    let measured = metrics(this);
    let offered = if size.width.is_finite() { size.width } else { 0.0 };
    let width = if measured.fixed_width {
        measured.min_width
    } else {
        offered.max(measured.min_width)
    };
    Size {
        width,
        height: measured.fits_height,
    }
}

// ----- Where the parts are -----

fn picture_size(this: Id, key: &'static str) -> Size {
    match get_id(this, key) {
        0 => Size::default(),
        image => image_points(image),
    }
}

extern "C" fn track_place(this: Id, _: Sel, bounds: Rect) -> Rect {
    let room = |key| match picture_size(this, key).width {
        width if width > 0.0 => width + PICTURE_GAP,
        _ => track_margin(this),
    };
    let (left, right) = (room("minimumValueImage"), room("maximumValueImage"));
    let below = slider_tracks::room_below(this);
    Rect::new(
        bounds.origin.x + left,
        bounds.origin.y + (bounds.size.height - below - track_height(this)) / 2.0,
        (bounds.size.width - left - right).max(0.0),
        track_height(this),
    )
}

/// The thumb reaches the ends of the track with its edge, not its middle.
extern "C" fn thumb_place(this: Id, _: Sel, _bounds: Rect, track: Rect, value: f32) -> Rect {
    // How far the thumb's outer edges can stand apart.
    let length = track.size.width + track_margin(this) * 2.0;
    let size = match state_get(this, THUMB_PICTURE, control_state(this)) {
        0 if has_newer_look(this) => Size {
            width: NEWER_THUMB.width.min(length * NEWER_THUMB_SHARE),
            height: NEWER_THUMB.height,
        },
        0 => Size {
            width: THUMB_SIDE,
            height: THUMB_SIDE,
        },
        image => image_points(image),
    };
    let (low, high) = (f64::from(lowest(this, 0)), f64::from(highest(this, 0)));
    let part = if high > low {
        ((f64::from(value) - low) / (high - low)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (from, run) = (track.origin.x - track_margin(this), length - size.width);
    Rect::new(
        from + run * part,
        track.origin.y + (track.size.height - size.height) / 2.0,
        size.width,
        size.height,
    )
}

extern "C" fn minimum_value_place(this: Id, _: Sel, bounds: Rect) -> Rect {
    let size = picture_size(this, "minimumValueImage");
    let top = bounds.origin.y + (bounds.size.height - size.height) / 2.0;
    Rect::new(bounds.origin.x, top, size.width, size.height)
}

extern "C" fn maximum_value_place(this: Id, _: Sel, bounds: Rect) -> Rect {
    let size = picture_size(this, "maximumValueImage");
    let top = bounds.origin.y + (bounds.size.height - size.height) / 2.0;
    let left = bounds.origin.x + bounds.size.width - size.width;
    Rect::new(left, top, size.width, size.height)
}

// ----- Dragging -----

fn finger(this: Id, touch_object: Id) -> Point {
    touch::location_in(touch_object, this)
}

/// Only a finger on the thumb takes hold of the slider.
extern "C" fn begin_tracking(this: Id, _: Sel, touch_object: Id, _event: Id) -> bool {
    let track = ask_place(this, "trackRectForBounds:");
    let thumb = thumb_at(this, track, value(this, 0));
    let at = finger(this, touch_object);
    let near = |place: f64, from: f64, long: f64| place >= from - TOUCH_MARGIN && place <= from + long + TOUCH_MARGIN;
    if !near(at.x, thumb.origin.x, thumb.size.width) || !near(at.y, thumb.origin.y, thumb.size.height) {
        return false;
    }
    set_float(this, "sliderHold", at.x - thumb.origin.x);
    true
}

extern "C" fn continue_tracking(this: Id, _: Sel, touch_object: Id, event: Id) -> bool {
    let track = ask_place(this, "trackRectForBounds:");
    let (first, last) = (
        thumb_at(this, track, lowest(this, 0)).origin.x,
        thumb_at(this, track, highest(this, 0)).origin.x,
    );
    if last <= first {
        return true;
    }
    let left = finger(this, touch_object).x - get_float(this, "sliderHold", 0.0);
    let part = slider_tracks::settled(this, ((left - first) / (last - first)).clamp(0.0, 1.0));
    let (low, high) = (f64::from(lowest(this, 0)), f64::from(highest(this, 0)));
    let wanted = (low + (high - low) * part) as f32;
    if wanted != value(this, 0) {
        put_value(this, wanted);
        refresh(this, false);
        if continuous(this, 0) {
            send_actions(this, VALUE_CHANGED, event);
        }
    }
    true
}

extern "C" fn end_tracking(this: Id, _: Sel, _touch: Id, event: Id) {
    if !continuous(this, 0) {
        send_actions(this, VALUE_CHANGED, event);
    }
}

// ----- Pictures and colors -----

macro_rules! state_picture {
    ($get:ident, $set:ident, $current:ident, $key:expr) => {
        extern "C" fn $set(this: Id, _: Sel, image: Id, state: usize) {
            state_set_kept(this, $key, state, image);
            own_size_changed(this);
            changed(this);
        }
        extern "C" fn $get(this: Id, _: Sel, state: usize) -> Id {
            state_get(this, $key, state)
        }
        extern "C" fn $current(this: Id, _: Sel) -> Id {
            state_get(this, $key, control_state(this))
        }
    };
}

state_picture!(thumb_image, set_thumb_image, current_thumb_image, THUMB_PICTURE);
state_picture!(left_image, set_left_image, current_left_image, LEFT_PICTURE);
state_picture!(right_image, set_right_image, current_right_image, RIGHT_PICTURE);

/// Lets go of the pictures before `UIControl` takes the slider down.
extern "C" fn let_go(this: Id, selector: Sel) {
    for picture in take_kept_state_values(this) {
        counted::release(picture);
    }
    let class = runtime::class_named("UIControl");
    let found = runtime::lock().lookup(class, selector);
    if let Some(found) = found {
        let end: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(found) };
        end(this, selector);
    }
}

extern "C" fn minimum_value_image(this: Id, _: Sel) -> Id {
    get_id(this, "minimumValueImage")
}

extern "C" fn set_minimum_value_image(this: Id, _: Sel, image: Id) {
    property_set_object(this, "minimumValueImage", image);
    own_size_changed(this);
    changed(this);
}

extern "C" fn maximum_value_image(this: Id, _: Sel) -> Id {
    get_id(this, "maximumValueImage")
}

extern "C" fn set_maximum_value_image(this: Id, _: Sel, image: Id) {
    property_set_object(this, "maximumValueImage", image);
    own_size_changed(this);
    changed(this);
}

extern "C" fn set_minimum_tint(this: Id, selector: Sel, color: Id) {
    store_minimum_tint(this, selector, color);
    changed(this);
}

extern "C" fn set_maximum_tint(this: Id, selector: Sel, color: Id) {
    store_maximum_tint(this, selector, color);
    changed(this);
}

extern "C" fn set_thumb_tint(this: Id, selector: Sel, color: Id) {
    store_thumb_tint(this, selector, color);
    changed(this);
}

extern "C" fn set_enabled(this: Id, selector: Sel, enabled: u8) {
    control_set_enabled(this, selector, enabled);
    changed(this);
}

extern "C" fn set_highlighted(this: Id, _: Sel, highlighted: u8) {
    property_set(this, "highlighted", u64::from(highlighted != 0));
    changed(this);
}

// ----- The value and its range -----

fn kept_number(this: Id, key: &'static str, usual: f32) -> f32 {
    property_get(this, key).map_or(usual, |bits| f32::from_bits(bits as u32))
}

fn put_value(this: Id, value: f32) {
    let value = value.min(highest(this, 0)).max(lowest(this, 0));
    // The track's marks may say where it can stop.
    let (low, high) = (lowest(this, 0), highest(this, 0));
    let value = match high - low {
        run if run > 0.0 => {
            let part = f64::from((value - low) / run);
            let settled = slider_tracks::settled(this, part);
            if settled == part {
                value
            } else {
                low + run * settled as f32
            }
        }
        _ => value,
    };
    property_set(this, "sliderValue", u64::from(value.to_bits()));
}

extern "C" fn value(this: Id, _: Sel) -> f32 {
    kept_number(this, "sliderValue", DEFAULT_LOWEST)
}

extern "C" fn set_value(this: Id, _: Sel, value: f32) {
    put_value(this, value);
    changed(this);
}

extern "C" fn set_value_animated(this: Id, _: Sel, value: f32, animated: u8) {
    put_value(this, value);
    if get_id(this, "sliderKnob") != 0 {
        refresh(this, animated != 0);
    }
}

extern "C" fn lowest(this: Id, _: Sel) -> f32 {
    kept_number(this, "sliderMinimum", DEFAULT_LOWEST)
}

/// The value stays inside the new range.
extern "C" fn set_lowest(this: Id, selector: Sel, number: f32) {
    property_set(this, "sliderMinimum", u64::from(number.to_bits()));
    set_value(this, selector, value(this, selector));
}

extern "C" fn highest(this: Id, _: Sel) -> f32 {
    kept_number(this, "sliderMaximum", DEFAULT_HIGHEST)
}

extern "C" fn set_highest(this: Id, selector: Sel, number: f32) {
    property_set(this, "sliderMaximum", u64::from(number.to_bits()));
    set_value(this, selector, value(this, selector));
}
