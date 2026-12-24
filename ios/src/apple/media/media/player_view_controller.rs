//! `AVPlayerViewController`: a screen that shows an `AVPlayer`'s video.
//!
//! Used by `super::register`. Uses `super::video_player`, `core_data::string`,
//! `graphics::geometry`, `shared::{object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the view, the player and settings, and closing.
//!
//! The controller's view is backed by an `AVPlayerLayer`; the video itself plays on the video
//! screen used by every `AVPlayer`. In place of iOS's playback controls a presented controller
//! has one "Done" button, so the player can always leave.

use super::video_player::close_video_of;
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `UIViewAutoresizingFlexibleWidth | UIViewAutoresizingFlexibleHeight`.
const FILLS_PARENT: usize = (1 << 1) | (1 << 4);
/// `UIControlEventTouchUpInside`.
const TOUCH_UP_INSIDE: usize = 1 << 6;
/// Where the Done button sits, below a phone's status bar.
const DONE_FRAME: Rect = Rect {
    origin: Point { x: 8.0, y: 28.0 },
    size: Size {
        width: 64.0,
        height: 44.0,
    },
};
const INSTANCE_SIZE: usize = 8;

/// Registers `AVPlayerViewController` and its view.
pub(super) fn register() {
    let view = define_class("GameBridgePlayerView", "UIView", 16);
    class_methods(view, &[("layerClass", layer_class as usize)]);
    let class = define_class("AVPlayerViewController", "UIViewController", INSTANCE_SIZE);
    methods(
        class,
        &[
            ("loadView", load_view as usize),
            ("viewWillAppear:", will_appear as usize),
            ("viewDidDisappear:", did_disappear as usize),
            ("gamebridgeDone:", done as usize),
            ("player", player as usize),
            ("setPlayer:", set_player as usize),
            ("showsPlaybackControls", shows_controls as usize),
            ("setShowsPlaybackControls:", set_shows_controls as usize),
            ("videoGravity", gravity as usize),
            ("setVideoGravity:", set_gravity as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("allowsPictureInPicturePlayback", picture_in_picture as usize),
            ("setAllowsPictureInPicturePlayback:", set_picture_in_picture as usize),
            ("entersFullScreenWhenPlaybackBegins", enters_full_screen as usize),
            (
                "setEntersFullScreenWhenPlaybackBegins:",
                set_enters_full_screen as usize,
            ),
            ("exitsFullScreenWhenPlaybackEnds", exits_full_screen as usize),
            ("setExitsFullScreenWhenPlaybackEnds:", set_exits_full_screen as usize),
            ("requiresLinearPlayback", linear as usize),
            ("setRequiresLinearPlayback:", set_linear as usize),
            ("updatesNowPlayingInfoCenter", now_playing as usize),
            ("setUpdatesNowPlayingInfoCenter:", set_now_playing as usize),
            ("contentOverlayView", overlay as usize),
            ("isReadyForDisplay", ready as usize),
            ("videoBounds", video_bounds as usize),
        ],
    );
}

define_property!(shows_controls, set_shows_controls_value, "showsControls", bool, true);
define_property!(delegate, set_delegate, "delegate", assign, 0);
define_property!(
    picture_in_picture,
    set_picture_in_picture,
    "pictureInPicture",
    bool,
    true
);
define_property!(
    enters_full_screen,
    set_enters_full_screen,
    "entersFullScreen",
    bool,
    false
);
define_property!(exits_full_screen, set_exits_full_screen, "exitsFullScreen", bool, false);
define_property!(linear, set_linear, "linearPlayback", bool, false);
define_property!(now_playing, set_now_playing, "updatesNowPlaying", bool, true);

extern "C" fn layer_class(_: Class, _: Sel) -> Class {
    runtime::class_named("AVPlayerLayer")
}

fn stored(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

/// Runs a `UIView` class message that takes a rectangle.
fn view_with_frame(class: &str, frame: Rect) -> Id {
    let object = runtime::send(runtime::class_named(class), "alloc", &[]);
    let selector = runtime::sel("initWithFrame:");
    match runtime::imp_for(object, selector) {
        Some(implementation) => {
            let function: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(implementation) };
            function(object, selector, frame)
        }
        None => object,
    }
}

fn screen_bounds() -> Rect {
    let screen = runtime::send(runtime::class_named("UIScreen"), "mainScreen", &[]);
    let selector = runtime::sel("bounds");
    match runtime::imp_for(screen, selector) {
        Some(implementation) => {
            let function: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(implementation) };
            function(screen, selector)
        }
        None => Rect::default(),
    }
}

/// Gives the view's layer the player, which is what makes the video show through.
fn connect(view: Id, player: Id) {
    let layer = runtime::send(view, "layer", &[]);
    runtime::send(layer, "setPlayer:", &[player]);
}

extern "C" fn load_view(this: Id, _: Sel) {
    let bounds = screen_bounds();
    let view = view_with_frame("GameBridgePlayerView", bounds);
    let black = runtime::send(runtime::class_named("UIColor"), "blackColor", &[]);
    runtime::send(view, "setBackgroundColor:", &[black]);
    runtime::send(view, "setAutoresizingMask:", &[FILLS_PARENT]);
    let content = overlay(this, runtime::sel("contentOverlayView"));
    runtime::send(view, "addSubview:", &[content]);
    let button = runtime::send(runtime::class_named("UIButton"), "buttonWithType:", &[0]);
    let selector = runtime::sel("setFrame:");
    if let Some(implementation) = runtime::imp_for(button, selector) {
        let function: extern "C" fn(Id, Sel, Rect) = unsafe { std::mem::transmute(implementation) };
        function(button, selector, DONE_FRAME);
    }
    runtime::send(button, "setTitle:forState:", &[string::make("Done"), 0]);
    let white = runtime::send(runtime::class_named("UIColor"), "whiteColor", &[]);
    runtime::send(button, "setTitleColor:forState:", &[white, 0]);
    runtime::send(
        button,
        "addTarget:action:forControlEvents:",
        &[this, runtime::sel("gamebridgeDone:"), TOUCH_UP_INSIDE],
    );
    runtime::send(button, "setHidden:", &[1]);
    runtime::send(view, "addSubview:", &[button]);
    property_set(this, "doneButton", button as u64);
    connect(view, player(this, runtime::sel("player")));
    runtime::send(this, "setView:", &[view]);
}

/// The Done button shows only on a presented controller with its controls on.
fn update_done(this: Id) {
    let button = stored(this, "doneButton");
    if button != 0 {
        let presented = runtime::send(this, "presentingViewController", &[]) != 0;
        let shown = presented && shows_controls(this, runtime::sel("showsPlaybackControls"));
        runtime::send(button, "setHidden:", &[usize::from(!shown)]);
    }
}

extern "C" fn will_appear(this: Id, _: Sel, _animated: u8) {
    update_done(this);
}

extern "C" fn set_shows_controls(this: Id, selector: Sel, on: u8) {
    set_shows_controls_value(this, selector, on);
    update_done(this);
}

/// Leaving the screen pauses the player and takes its video down, as on iOS.
extern "C" fn did_disappear(this: Id, _: Sel, _animated: u8) {
    let current = player(this, runtime::sel("player"));
    if current != 0 {
        runtime::send(current, "pause", &[]);
        close_video_of(current);
    }
}

extern "C" fn done(this: Id, _: Sel, _button: Id) {
    runtime::send(this, "dismissViewControllerAnimated:completion:", &[1, 0]);
}

extern "C" fn player(this: Id, _: Sel) -> Id {
    stored(this, "player")
}

extern "C" fn set_player(this: Id, _: Sel, value: Id) {
    property_set_object(this, "player", value);
    if runtime::send(this, "isViewLoaded", &[]) & 0xFF != 0 {
        connect(runtime::send(this, "view", &[]), value);
    }
}

extern "C" fn gravity(this: Id, _: Sel) -> Id {
    match stored(this, "videoGravity") {
        0 => string::make("AVLayerVideoGravityResizeAspect"),
        gravity => gravity,
    }
}

extern "C" fn set_gravity(this: Id, _: Sel, value: Id) {
    property_set_object(this, "videoGravity", value);
}

extern "C" fn overlay(this: Id, _: Sel) -> Id {
    match stored(this, "overlayView") {
        0 => {
            let view = view_with_frame("UIView", screen_bounds());
            runtime::send(view, "setAutoresizingMask:", &[FILLS_PARENT]);
            runtime::send(view, "setUserInteractionEnabled:", &[0]);
            property_set_object(this, "overlayView", view);
            view
        }
        view => view,
    }
}

extern "C" fn ready(this: Id, selector: Sel) -> bool {
    let current = player(this, selector);
    current != 0 && runtime::send(current, "currentItem", &[]) != 0
}

extern "C" fn video_bounds(this: Id, _: Sel) -> Rect {
    if runtime::send(this, "isViewLoaded", &[]) & 0xFF == 0 {
        return Rect::default();
    }
    let view = runtime::send(this, "view", &[]);
    let selector = runtime::sel("bounds");
    match runtime::imp_for(view, selector) {
        Some(implementation) => {
            let function: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(implementation) };
            function(view, selector)
        }
        None => Rect::default(),
    }
}
