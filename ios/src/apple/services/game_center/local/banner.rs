//! Our own things over the game: the banner that slides in, and the layer the access point also lies on.
//!
//! Used by `super::{start, achievements, access_point, screens}`. Uses our own UIKit, `views::set_overlay`
//! and the run loop.
//!
//! The layer is a window of our own above the game's, which the game is never told of. Touches beside
//! what lies on it go on to the game.
//!
//! Main parts, in order: `show` and the game's own banner calls, the layer, the banner's card, its
//! movement, and `scaled`.

use std::sync::OnceLock;

use super::text;
use crate::apple::core_data::run_loop::later::later;
use crate::apple::core_data::run_loop::post_after;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::{color_of, font};
use crate::apple::screens::views::{animate_here, image_points, overlay, place_upright, screen_points, set_overlay};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

/// The full-screen view of our layer that lets touches through.
const LAYER: &str = "GamebridgeGameCenterLayer";
/// A `UIView`'s own size, to which the layer adds nothing.
const VIEW_SIZE: usize = 16;
const CARD_HEIGHT: f64 = 64.0;
const MOST_CARD_WIDTH: f64 = 360.0;
const EDGE: f64 = 12.0;
/// Below the status bar.
const TOP: f64 = 44.0;
const CORNER: f64 = 18.0;
const ICON_SIDE: f64 = 40.0;
const MOVE_SECONDS: f64 = 0.35;
/// How long a banner stays when nothing says otherwise.
const USUAL_SECONDS: f64 = 2.5;
const LONGEST_SECONDS: f64 = 30.0;
const CARD: [f64; 4] = [0.97, 0.97, 0.98, 0.96];
const INK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];
const FAINT: [f64; 4] = [0.35, 0.35, 0.38, 1.0];
const BADGE: [f64; 4] = [0.35, 0.34, 0.84, 1.0];
/// `NSTextAlignmentCenter`.
const CENTER: usize = 1;

/// Shows a banner with a title and a line under it. Any thread.
pub(super) fn show(title: &str, message: &str) {
    present(title.to_string(), message.to_string(), USUAL_SECONDS, 0);
}

pub(super) fn install() {
    class_methods(
        runtime::class_named("GKNotificationBanner"),
        &[
            ("showBannerWithTitle:message:completionHandler:", games_banner as usize),
            (
                "showBannerWithTitle:message:duration:completionHandler:",
                games_timed_banner as usize,
            ),
        ],
    );
}

extern "C" fn games_banner(_: Class, _: Sel, title: Id, message: Id, handler: usize) {
    present(super::words(title), super::words(message), USUAL_SECONDS, handler);
}

extern "C" fn games_timed_banner(_: Class, _: Sel, title: Id, message: Id, seconds: f64, handler: usize) {
    present(
        super::words(title),
        super::words(message),
        seconds.clamp(0.0, LONGEST_SECONDS),
        handler,
    );
}

/// Shows a banner for so long, then calls `handler`.
fn present(title: String, message: String, seconds: f64, handler: usize) {
    let handler = if handler == 0 {
        0
    } else {
        block_copy(handler as *mut _) as usize
    };
    later(move || put_up(&title, &message, seconds, handler));
}

fn bounds_of(view: Id) -> Rect {
    ask::<Rect>(view, "bounds")
}

/// Our own window, for when no other of ours is above the game's, and the layer's view.
fn parts() -> (Id, Id) {
    static MADE: OnceLock<(Id, Id)> = OnceLock::new();
    *MADE.get_or_init(|| {
        let class = define_class(LAYER, "UIView", VIEW_SIZE);
        methods(class, &[("pointInside:withEvent:", point_inside as usize)]);
        let bounds = screen_bounds();
        (new_view("UIWindow", bounds), new_view(LAYER, bounds))
    })
}

/// The view of our layer, put on the screen. Main thread only.
pub(super) fn layer() -> Id {
    let (window, view) = parts();
    let shown = match overlay() {
        0 => window,
        other => other,
    };
    place_upright(shown, view);
    runtime::send(shown, "addSubview:", &[view]);
    set_overlay(shown);
    view
}

/// Takes our window away again once nothing of ours lies on it. Main thread only.
pub(super) fn tidy() {
    let (window, view) = parts();
    if overlay() == window && super::items(runtime::send(view, "subviews", &[])).is_empty() {
        set_overlay(0);
    }
}

fn screen_bounds() -> Rect {
    let (width, height, _) = screen_points();
    Rect::new(0.0, 0.0, width, height)
}

/// Only where something of ours lies.
extern "C" fn point_inside(this: Id, _: Sel, point: Point, _event: Id) -> bool {
    let views = super::items(runtime::send(this, "subviews", &[]));
    views.into_iter().any(|view| {
        let frame = ask::<Rect>(view, "frame");
        let touchable = runtime::send(view, "isUserInteractionEnabled", &[]) & 0xFF != 0;
        let shown = runtime::send(view, "isHidden", &[]) & 0xFF == 0;
        touchable
            && shown
            && point.x >= frame.origin.x
            && point.y >= frame.origin.y
            && point.x < frame.origin.x + frame.size.width
            && point.y < frame.origin.y + frame.size.height
    })
}

pub(super) fn new_view(class_name: &str, frame: Rect) -> Id {
    let view = runtime::send(runtime::class_named(class_name), "alloc", &[]);
    let selector = runtime::sel("initWithFrame:");
    let Some(found) = runtime::imp_for(view, selector) else {
        return view;
    };
    // SAFETY: `initWithFrame:` takes a rectangle and gives the view.
    let init: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(found) };
    init(view, selector, frame)
}

/// A label of ours in `parent`.
pub(super) fn label(parent: Id, frame: Rect, words: &str, face: &str, size: f64, color: [f64; 4]) -> Id {
    let label = new_view("UILabel", frame);
    runtime::send(label, "setText:", &[text(words)]);
    runtime::send(label, "setFont:", &[font(face, size)]);
    runtime::send(label, "setTextColor:", &[color_of(color)]);
    runtime::send(parent, "addSubview:", &[label]);
    counted::release(label);
    label
}

/// Rounds a view's corners and colors it.
pub(super) fn round(view: Id, radius: f64, color: [f64; 4]) {
    runtime::send(view, "setBackgroundColor:", &[color_of(color)]);
    let layer = runtime::send(view, "layer", &[]);
    send_struct(layer, "setCornerRadius:", radius);
}

fn card(width: f64, title: &str, message: &str) -> Id {
    let card = new_view("UIView", Rect::new(0.0, 0.0, width, CARD_HEIGHT));
    round(card, CORNER, CARD);
    runtime::send(card, "setUserInteractionEnabled:", &[0]);
    let badge = new_view("UIView", Rect::new(EDGE, EDGE, ICON_SIDE, ICON_SIDE));
    round(badge, ICON_SIDE / 2.0, BADGE);
    runtime::send(card, "addSubview:", &[badge]);
    counted::release(badge);
    let star = label(
        badge,
        Rect::new(0.0, 0.0, ICON_SIDE, ICON_SIDE),
        "★",
        "Helvetica",
        22.0,
        [1.0; 4],
    );
    runtime::send(star, "setTextAlignment:", &[CENTER]);
    let left = EDGE * 2.0 + ICON_SIDE;
    let room = width - left - EDGE;
    let (first, second) = if message.is_empty() {
        (Rect::new(left, 0.0, room, CARD_HEIGHT), None)
    } else {
        (
            Rect::new(left, 12.0, room, 20.0),
            Some(Rect::new(left, 33.0, room, 18.0)),
        )
    };
    label(card, first, title, "Helvetica-Bold", 16.0, INK);
    if let Some(second) = second {
        label(card, second, message, "Helvetica", 14.0, FAINT);
    }
    card
}

fn put_up(title: &str, message: &str, seconds: f64, handler: usize) {
    let layer = layer();
    let room = bounds_of(layer).size;
    let width = (room.width - EDGE * 2.0).min(MOST_CARD_WIDTH);
    let card = card(width, title, message);
    let left = (room.width - width) / 2.0;
    let above = Rect::new(left, -CARD_HEIGHT, width, CARD_HEIGHT);
    let below = Rect::new(left, TOP, width, CARD_HEIGHT);
    send_struct(card, "setFrame:", above);
    runtime::send(layer, "addSubview:", &[card]);
    slide(card, below, None);
    post_after(
        MOVE_SECONDS + seconds,
        Box::new(move || {
            let gone = move |_| {
                runtime::send(card, "removeFromSuperview", &[]);
                counted::release(card);
                tidy();
                call(handler);
            };
            slide(card, above, Some(Box::new(gone)));
        }),
    );
}

fn slide(view: Id, frame: Rect, done: Option<Box<dyn FnOnce(bool) + Send>>) {
    animate_here(MOVE_SECONDS, None, || send_struct(view, "setFrame:", frame), done);
}

/// Calls the game's `void (^)(void)` and lets our copy go.
fn call(block: usize) {
    if block == 0 {
        return;
    }
    let header = block as *const BlockHeader;
    // SAFETY: a block's function takes the block first; this one takes nothing else.
    let invoke: extern "C" fn(usize) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(block);
    block_release(block as *mut _);
}

/// The same picture, at most `side` points wide and high.
pub(super) fn scaled(image: Id, side: f64) -> Id {
    let size = image_points(image);
    let longest = size.width.max(size.height);
    if longest <= side {
        return image;
    }
    let scale = ask::<f64>(image, "scale") * longest / side;
    let picture = runtime::send(image, "CGImage", &[]);
    super::super::player::image_at_scale(picture, scale).unwrap_or(image)
}
