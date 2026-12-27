//! `UIActivityIndicatorView`: the turning wheel that says something is going on.
//!
//! Used by `super::{register, refresh_control}`, `screens::views` (nib settings) and the storyboard decoders. Uses
//! `super::{control_parts, helpers}`, `graphics::{drawing, geometry}`, `core_data::collections`,
//! `shared::{object, properties}` and `apple_objects::runtime`.
//!
//! The wheel is an image view inside with one picture for each spoke, so it turns like any animated picture.
//!
//! Main parts, in order: sizes and styles, `register`, making the wheel, and the methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::auto_layout::own_size_changed;
use super::control_parts::{kept_part, view_init};
use super::helpers::{frame_of, set_frame};
use crate::apple::core_data::collections;
use crate::apple::graphics::drawing::{color_rgba, wheel_picture};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const VIEW_INSTANCE_SIZE: usize = 16;
/// The large styles: the old white one and the new one, and the old gray one.
const WHITE_LARGE: isize = 0;
const WHITE: isize = 1;
const LARGE: isize = 101;
const LARGE_SIDE: f64 = 37.0;
/// The one of an empty page that is loading, which has no public name.
pub(super) const PAGE: isize = 16;
const PAGE_SIDE: f64 = 32.0;
const SMALL_SIDE: f64 = 20.0;
const SPOKES: usize = 8;
const TURN_SECONDS: f64 = 1.0;
const PLAIN_WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
const GRAY: [f64; 4] = [0.6, 0.6, 0.6, 1.0];
const WHEEL: &str = "wheel";

/// The pictures of a wheel by its side and color, each made once.
type Wheels = HashMap<(u32, [u8; 4]), Id>;
static WHEELS: Mutex<Option<Wheels>> = Mutex::new(None);

pub(super) fn register() {
    let spinner = define_class("UIActivityIndicatorView", "UIView", VIEW_INSTANCE_SIZE);
    methods(
        spinner,
        &[
            ("initWithActivityIndicatorStyle:", init_with_style as usize),
            ("startAnimating", start as usize),
            ("stopAnimating", stop as usize),
            ("isAnimating", animating as usize),
            ("hidesWhenStopped", hides_when_stopped as usize),
            ("setHidesWhenStopped:", set_hides_when_stopped as usize),
            ("activityIndicatorViewStyle", style as usize),
            ("setActivityIndicatorViewStyle:", set_style as usize),
            ("color", color as usize),
            ("setColor:", set_color as usize),
            ("layoutSubviews", layout as usize),
            ("sizeThatFits:", size_that_fits as usize),
        ],
    );
}

pub(super) fn side_of(style: isize) -> f64 {
    match style {
        WHITE_LARGE | LARGE => LARGE_SIDE,
        PAGE => PAGE_SIDE,
        _ => SMALL_SIDE,
    }
}

fn own_color(this: Id) -> [f64; 4] {
    let usual = match style(this, 0) {
        WHITE_LARGE | WHITE => PLAIN_WHITE,
        _ => GRAY,
    };
    color_rgba(color(this, 0)).unwrap_or(usual)
}

/// The list of pictures for a wheel, the first with its strongest spoke on top.
pub(super) fn wheel(side: f64, rgba: [f64; 4]) -> Id {
    let key = (
        side as u32,
        rgba.map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8),
    );
    let known = |wheels: &Option<Wheels>| wheels.as_ref().and_then(|made| made.get(&key).copied());
    if let Some(made) = known(&WHEELS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())) {
        return made;
    }
    let pictures: Vec<Id> = (0..SPOKES)
        .map(|step| wheel_picture(side, SPOKES, step, rgba))
        .collect();
    let list = collections::array_from(&pictures);
    let mut wheels = WHEELS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *wheels.get_or_insert_with(HashMap::new).entry(key).or_insert(list)
}

/// Puts the wheel in the middle, in the right size and color, turning or standing still.
fn refresh(this: Id) {
    let side = side_of(style(this, 0));
    let pictures = wheel(side, own_color(this));
    let part = kept_part(this, WHEEL, this, "UIImageView");
    let size = frame_of(this).size;
    let place = Rect::new((size.width - side) / 2.0, (size.height - side) / 2.0, side, side);
    if frame_of(part) != place {
        set_frame(part, place);
    }
    if property_get(part, "wheelPictures") != Some(pictures as u64) {
        property_set(part, "wheelPictures", pictures as u64);
        runtime::send(part, "stopAnimating", &[]);
        runtime::send(part, "setImage:", &[collections::array_items(pictures)[0]]);
        runtime::send(part, "setAnimationImages:", &[pictures]);
        send_struct(part, "setAnimationDuration:", TURN_SECONDS);
    }
    let turning = runtime::send(part, "isAnimating", &[]) & 0xFF != 0;
    if animating(this, 0) != turning {
        let message = if turning { "stopAnimating" } else { "startAnimating" };
        runtime::send(part, message, &[]);
    }
}

/// Hides a spinner that stands still, unless the game wants it seen.
pub(crate) fn spinner_show(this: Id) {
    let hidden = !animating(this, 0) && hides_when_stopped(this, 0);
    runtime::send(this, "setHidden:", &[usize::from(hidden)]);
    if !hidden || property_get(this, WHEEL).is_some() {
        refresh(this);
    }
}

extern "C" fn init_with_style(this: Id, _: Sel, style: isize) -> Id {
    let side = side_of(style);
    property_set(this, "style", style as u64);
    view_init(this, Rect::new(0.0, 0.0, side, side))
}

extern "C" fn size_that_fits(this: Id, _: Sel, _size: Size) -> Size {
    let side = side_of(style(this, 0));
    Size {
        width: side,
        height: side,
    }
}

extern "C" fn layout(this: Id, _: Sel) {
    if animating(this, 0) || !hides_when_stopped(this, 0) {
        refresh(this);
    }
}

extern "C" fn animating(this: Id, _: Sel) -> bool {
    property_get(this, "animating").is_some_and(|value| value != 0)
}

define_property!(
    hides_when_stopped,
    store_hides_when_stopped,
    "hidesWhenStopped",
    bool,
    true
);
// Small and white until told otherwise.
define_property!(style, store_style, "style", isize, WHITE);

extern "C" fn color(this: Id, _: Sel) -> Id {
    property_get(this, "color").unwrap_or(0) as Id
}

extern "C" fn set_color(this: Id, _: Sel, color: Id) {
    property_set_object(this, "color", color);
    spinner_show(this);
}

extern "C" fn set_style(this: Id, selector: Sel, style: isize) {
    store_style(this, selector, style);
    own_size_changed(this);
    spinner_show(this);
}

extern "C" fn set_hides_when_stopped(this: Id, selector: Sel, hides: u8) {
    store_hides_when_stopped(this, selector, hides);
    spinner_show(this);
}

extern "C" fn start(this: Id, _: Sel) {
    property_set(this, "animating", 1);
    spinner_show(this);
}

extern "C" fn stop(this: Id, _: Sel) {
    property_set(this, "animating", 0);
    spinner_show(this);
}
