//! Zooming a `UIScrollView`: by two fingers, to a scale, or to a part of its content.
//!
//! Used by `super::scroll` (`register`) and by `scroll_gestures`, `scroll_drag` and `scroll` while two fingers
//! zoom. Uses `super::{helpers, scroll, scroll_bars, scroll_drag}`, `screens::{gestures, touch, views}`,
//! `graphics`, `shared` and `apple_objects::runtime`.
//!
//! The delegate names the view that is zoomed. It gets the scale as its transform and keeps its upper left
//! corner; the content becomes as large as that view then looks.
//!
//! Main parts, in order: `register`, the zoomed view, giving it a scale, the methods, and two fingers.

use std::collections::HashMap;
use std::sync::Mutex;

use super::helpers::{frame_of, get_flag, get_float, get_id, send_point, tell};
use super::scroll::{clamp_content_offset, content_offset_of};
use super::scroll_bars;
use super::scroll_drag::{ends_of, stretched};
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform, IDENTITY};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::gestures;
use crate::apple::screens::touch;
use crate::apple::screens::views::{animate_here, may_animate, view_state};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const SCALE: &str = "zoomScale";
const SECONDS: f64 = 0.3;
/// Past the least and greatest scale content follows two fingers by this power of how far they are past it.
const RESISTANCE: f64 = 0.4;

/// What two fingers hold in a scroll view they zoom.
#[derive(Clone, Copy)]
struct Pinch {
    view: Id,
    /// The place in the zoomed view, in its own points, that stays between the fingers.
    held: Point,
    start_scale: f64,
    /// Where the fingers are in what is seen of the scroll view.
    focus: Point,
}

static PINCHES: Mutex<Option<HashMap<Id, Pinch>>> = Mutex::new(None);

fn with_pinches<Answer>(work: impl FnOnce(&mut HashMap<Id, Pinch>) -> Answer) -> Answer {
    let mut table = PINCHES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(table.get_or_insert_with(HashMap::new))
}

pub(super) fn register(scroll: Class) {
    methods(
        scroll,
        &[
            ("zoomScale", scale as usize),
            ("setZoomScale:", set_scale as usize),
            ("setZoomScale:animated:", set_scale_animated as usize),
            ("zoomToRect:animated:", zoom_to_rect as usize),
            ("minimumZoomScale", least as usize),
            ("setMinimumZoomScale:", set_least as usize),
            ("maximumZoomScale", greatest as usize),
            ("setMaximumZoomScale:", set_greatest as usize),
            ("bouncesZoom", bounces as usize),
            ("setBouncesZoom:", set_bounces as usize),
            ("isZooming", is_zooming as usize),
            ("isZoomBouncing", is_bouncing as usize),
        ],
    );
}

define_property!(scale, keep_scale, "zoomScale", f64, 1.0);
define_property!(least, set_least, "minimumZoomScale", f64, 1.0);
define_property!(greatest, set_greatest, "maximumZoomScale", f64, 1.0);
define_property!(bounces, set_bounces, "bouncesZoom", bool, true);

extern "C" fn is_zooming(this: Id, _: Sel) -> bool {
    get_flag(this, "zooming", false)
}

extern "C" fn is_bouncing(this: Id, _: Sel) -> bool {
    get_flag(this, "zoomBouncing", false)
}

// ----- The zoomed view -----

/// The scales a scroll view may rest at.
fn range(scroll: Id) -> (f64, f64) {
    let low = least(scroll, 0);
    (low, greatest(scroll, 0).max(low))
}

/// Whether a scroll view's settings let it be zoomed.
pub(super) fn has_range(scroll: Id) -> bool {
    let (low, high) = range(scroll);
    low < high
}

/// The view the delegate wants zoomed, or 0.
fn zoomed_view(scroll: Id) -> Id {
    let delegate = get_id(scroll, "delegate");
    let question = "viewForZoomingInScrollView:";
    if delegate == 0 || !runtime::responds(delegate, question) {
        return 0;
    }
    runtime::send(delegate, question, &[scroll])
}

/// Whether two fingers may zoom a scroll view now.
pub(super) fn may_begin(scroll: Id) -> bool {
    has_range(scroll) && zoomed_view(scroll) != 0
}

/// Whether two fingers zoom a scroll view now.
pub(super) fn is_pinched(scroll: Id) -> bool {
    with_pinches(|pinches| pinches.contains_key(&scroll))
}

/// Reports whether `scroll` is running a programmatic or bounce-back zoom animation.
pub(super) fn is_zoom_animating(scroll: Id) -> bool {
    get_flag(scroll, "zoomAnimating", false)
}

/// Stops any active pinch or animated zoom on `scroll`.
pub(super) fn stop_zoom(scroll: Id) {
    with_pinches(|pinches| pinches.remove(&scroll));
    property_set(scroll, "zoomAnimating", 0);
    property_set(scroll, "zooming", 0);
    property_set(scroll, "zoomBouncing", 0);
    let view = zoomed_view(scroll);
    if view != 0 && runtime::responds(view, "layer") {
        let layer = runtime::send(view, "layer", &[]);
        if layer != 0 && runtime::responds(layer, "removeAllAnimations") {
            runtime::send(layer, "removeAllAnimations", &[]);
        }
    }
}

pub(super) fn forget(scroll: Id) {
    with_pinches(|pinches| pinches.remove(&scroll));
}

// ----- Giving it a scale -----

/// Whether the size of the content is just being changed by zooming, which places the content itself.
pub(super) fn is_placing(scroll: Id) -> bool {
    get_flag(scroll, "isPlacingZoom", false)
}

/// Gives the zoomed view a scale and then shows the content from `offset_for(where the view begins)` on.
fn place(scroll: Id, view: Id, scale: f64, offset_for: impl FnOnce(Point) -> Point) {
    let before: Rect = ask(view, "frame");
    let transform = Transform {
        a: scale,
        d: scale,
        ..IDENTITY
    };
    send_struct(view, "setTransform:", transform);
    let after: Rect = ask(view, "frame");
    let center: Point = ask(view, "center");
    send_point(
        view,
        "setCenter:",
        Point {
            x: center.x + before.origin.x - after.origin.x,
            y: center.y + before.origin.y - after.origin.y,
        },
    );
    keep_scale(scroll, 0, scale);
    property_set(scroll, "isPlacingZoom", 1);
    send_struct::<Size>(scroll, "setContentSize:", after.size);
    property_set(scroll, "isPlacingZoom", 0);
    send_point(scroll, "setContentOffset:", offset_for(before.origin));
    scroll_bars::follow(scroll);
    tell(get_id(scroll, "delegate"), "scrollViewDidZoom:", &[scroll]);
}

/// The offset that shows the place `held` of the zoomed view at `focus`, at rest or as far as fingers pull it.
fn offset_showing(scroll: Id, corner: Point, held: Point, scale: f64, focus: Point, is_pulled: bool) -> Point {
    let wanted = Point {
        x: corner.x + held.x * scale - focus.x,
        y: corner.y + held.y * scale - focus.y,
    };
    if !is_pulled || !get_flag(scroll, "bounces", true) {
        return clamp_content_offset(scroll, wanted);
    }
    let ((low, high), room) = (ends_of(scroll), frame_of(scroll).size);
    Point {
        x: stretched(wanted.x, (low.x, high.x), room.width),
        y: stretched(wanted.y, (low.y, high.y), room.height),
    }
}

/// The place in the zoomed view, in its own points, that is seen at `focus`.
fn place_at(scroll: Id, view: Id, focus: Point) -> Point {
    let (offset, corner, scale) = (
        content_offset_of(scroll),
        ask::<Rect>(view, "frame").origin,
        scale(scroll, 0),
    );
    Point {
        x: (offset.x + focus.x - corner.x) / scale,
        y: (offset.y + focus.y - corner.y) / scale,
    }
}

fn middle_of(scroll: Id) -> Point {
    let size = view_state(scroll).frame.size;
    Point {
        x: size.width / 2.0,
        y: size.height / 2.0,
    }
}

fn tell_begins(scroll: Id, view: Id) {
    tell(
        get_id(scroll, "delegate"),
        "scrollViewWillBeginZooming:withView:",
        &[scroll, view],
    );
}

fn tell_ended(scroll: Id, view: Id) {
    let delegate = get_id(scroll, "delegate");
    let name = "scrollViewDidEndZooming:withView:atScale:";
    if delegate == 0 || !runtime::responds(delegate, name) {
        return;
    }
    let selector = runtime::sel(name);
    if let Some(function) = runtime::imp_to_tell(delegate, selector) {
        // SAFETY: the delegate's method takes the scroll view, the zoomed view and a scale.
        let told: extern "C" fn(Id, Sel, Id, Id, f64) = unsafe { std::mem::transmute(function) };
        told(delegate, selector, scroll, view, scale(scroll, 0));
    }
}

/// Eases to a scale with `held` at `focus`, then calls `done`.
fn ease(scroll: Id, view: Id, scale: f64, held: Point, focus: Point, done: impl FnOnce() + Send + 'static) {
    // The movement may outlive the game's own hold on the scroll view.
    counted::retain(scroll);
    counted::retain(view);
    property_set(scroll, "zoomAnimating", 1);
    animate_here(
        SECONDS,
        None,
        || {
            place(scroll, view, scale, |corner| {
                offset_showing(scroll, corner, held, scale, focus, false)
            })
        },
        Some(Box::new(move |_| {
            property_set(scroll, "zoomAnimating", 0);
            done();
            counted::release(view);
            counted::release(scroll);
        })),
    );
}

// ----- The methods -----

/// Goes to a scale that shows the place `held` of the zoomed view in the middle.
fn go_to(scroll: Id, view: Id, scale: f64, held: Point, is_animated: bool) {
    let focus = middle_of(scroll);
    if !is_animated || !may_animate() {
        place(scroll, view, scale, |corner| {
            offset_showing(scroll, corner, held, scale, focus, false)
        });
        return;
    }
    tell_begins(scroll, view);
    ease(scroll, view, scale, held, focus, move || tell_ended(scroll, view));
}

extern "C" fn set_scale_animated(this: Id, _: Sel, scale: f64, animated: u8) {
    let view = zoomed_view(this);
    if view == 0 {
        return;
    }
    let (low, high) = range(this);
    let wanted = scale.clamp(low, high);
    if wanted == self::scale(this, 0) {
        return;
    }
    let held = place_at(this, view, middle_of(this));
    go_to(this, view, wanted, held, animated != 0);
}

extern "C" fn set_scale(this: Id, selector: Sel, scale: f64) {
    set_scale_animated(this, selector, scale, 0);
}

/// Shows a part of the zoomed view, given in its own points, as large as it fits; one without a size as
/// large as the view gets.
extern "C" fn zoom_to_rect(this: Id, _: Sel, rect: Rect, animated: u8) {
    let view = zoomed_view(this);
    let size = view_state(this).frame.size;
    if view == 0 || rect.size.width < 0.0 || rect.size.height < 0.0 {
        return;
    }
    let (low, high) = range(this);
    let fits = |room: f64, part: f64| if part > 0.0 { room / part } else { f64::INFINITY };
    let fitting = fits(size.width, rect.size.width).min(fits(size.height, rect.size.height));
    let held = Point {
        x: rect.origin.x + rect.size.width / 2.0,
        y: rect.origin.y + rect.size.height / 2.0,
    };
    go_to(this, view, fitting.clamp(low, high), held, animated != 0);
}

// ----- Two fingers -----

/// Where the fingers are in what is seen of a scroll view.
fn focus_of(scroll: Id, now: Point) -> Point {
    let (at, offset) = (touch::point_in_view(scroll, now), content_offset_of(scroll));
    Point {
        x: at.x - offset.x,
        y: at.y - offset.y,
    }
}

/// The scale two fingers that want `wanted` get: past its limits content follows them less and less.
fn pulled_scale(wanted: f64, (low, high): (f64, f64), is_bouncing: bool) -> f64 {
    let limit = wanted.clamp(low, high);
    if is_bouncing && limit > 0.0 && wanted > 0.0 {
        limit * (wanted / limit).powf(RESISTANCE)
    } else {
        limit
    }
}

/// Follows the scroll view's own pinch recognizer.
pub(super) fn pinched(scroll: Id, recognizer: Id) {
    let motion = gestures::motion_of(recognizer);
    match motion.state {
        gestures::BEGAN => {
            let view = zoomed_view(scroll);
            if view == 0 {
                return;
            }
            gestures::count_from_here(recognizer);
            let focus = focus_of(scroll, motion.now);
            let pinch = Pinch {
                view,
                held: place_at(scroll, view, focus),
                start_scale: scale(scroll, 0),
                focus,
            };
            with_pinches(|pinches| pinches.insert(scroll, pinch));
            property_set(scroll, "zooming", 1);
            tell_begins(scroll, view);
            scroll_bars::scrolling_began(scroll);
        }
        gestures::CHANGED => {
            let Some(mut pinch) = with_pinches(|pinches| pinches.get(&scroll).copied()) else {
                return;
            };
            pinch.focus = focus_of(scroll, motion.now);
            with_pinches(|pinches| pinches.insert(scroll, pinch));
            let is_soft = get_flag(scroll, "bouncesZoom", true);
            let scale = pulled_scale(pinch.start_scale * motion.scale, range(scroll), is_soft);
            place(scroll, pinch.view, scale, |corner| {
                offset_showing(scroll, corner, pinch.held, scale, pinch.focus, true)
            });
        }
        gestures::ENDED | gestures::CANCELLED => let_go(scroll),
        _ => {}
    }
}

/// Lets the content spring back to a scale and a place where it may rest.
fn let_go(scroll: Id) {
    let Some(pinch) = with_pinches(|pinches| pinches.remove(&scroll)) else {
        return;
    };
    property_set(scroll, "zooming", 0);
    let (low, high) = range(scroll);
    let now = get_float(scroll, SCALE, 1.0);
    let rest = now.clamp(low, high);
    let offset = content_offset_of(scroll);
    if !get_flag(scroll, "dragging", false) {
        scroll_bars::scrolling_ended(scroll);
    }
    if rest == now && clamp_content_offset(scroll, offset) == offset {
        tell_ended(scroll, pinch.view);
        return;
    }
    property_set(scroll, "zoomBouncing", u64::from(rest != now));
    ease(scroll, pinch.view, rest, pinch.held, pinch.focus, move || {
        property_set(scroll, "zoomBouncing", 0);
        tell_ended(scroll, pinch.view);
    });
}
