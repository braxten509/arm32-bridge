//! `GLKViewController`: updates the game and draws its `GLKView` in every frame while it is shown.
//!
//! Used by `super::register`. Uses `super::view`, `crate::apple::core_data::{run_loop, string}`,
//! `crate::apple::screens::{storyboard, views}` and `crate::apple::shared`.
//!
//! Main parts, in order: `register`, the view, starting and stopping the frames, one frame,
//! pausing, and the times games read.
//!
//! The order in a frame (update, display, count) and the starting values were read from Apple's own controller.

use super::view;
use crate::apple::core_data::{run_loop, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::doors::graphics as doors;
use crate::doors::graphics::screen_points;

const CONTROLLER_INSTANCE_SIZE: usize = 8;
const DEFAULT_FRAMES_PER_SECOND: isize = 30;
const FLEXIBLE_WIDTH_AND_HEIGHT: usize = 18;

const LINK: &str = "glkDisplayLink";
const PAUSED: &str = "paused";
const PAUSED_BY_LEAVING: &str = "glkPausedByLeaving";
const FIRST_RESUME: &str = "glkFirstResume";
const LAST_RESUME: &str = "glkLastResume";
const LAST_UPDATE: &str = "glkLastUpdate";
const LAST_DRAW: &str = "glkLastDraw";

/// What the app tells when it goes to the back and comes to the front, and who hears it.
const APP_NEWS: [(&str, &str); 2] = [
    ("UIApplicationWillResignActiveNotification", "_glkAppLeaves:"),
    ("UIApplicationDidBecomeActiveNotification", "_glkAppIsBack:"),
];

/// Defines `GLKViewController`.
pub(super) fn register() {
    let controller = define_class("GLKViewController", "UIViewController", CONTROLLER_INSTANCE_SIZE);
    methods(
        controller,
        &[
            ("loadView", load_view as usize),
            ("viewWillAppear:", will_appear as usize),
            ("viewDidAppear:", will_appear as usize),
            ("viewWillDisappear:", will_disappear as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("preferredFramesPerSecond", wanted_frames as usize),
            ("setPreferredFramesPerSecond:", set_wanted_frames as usize),
            ("framesPerSecond", wanted_frames as usize),
            ("isPaused", paused as usize),
            ("paused", paused as usize),
            ("setPaused:", set_paused as usize),
            ("framesDisplayed", frames_displayed as usize),
            ("timeSinceFirstResume", since_first_resume as usize),
            ("timeSinceLastResume", since_last_resume as usize),
            ("timeSinceLastUpdate", since_last_update as usize),
            ("timeSinceLastDraw", since_last_draw as usize),
            ("pauseOnWillResignActive", pauses_when_left as usize),
            ("setPauseOnWillResignActive:", set_pauses_when_left as usize),
            ("resumeOnDidBecomeActive", resumes_when_back as usize),
            ("setResumeOnDidBecomeActive:", set_resumes_when_back as usize),
            ("glkView:drawInRect:", draw_nothing as usize),
            ("_glkTick:", tick as usize),
            (APP_NEWS[0].1, app_leaves as usize),
            (APP_NEWS[1].1, app_is_back as usize),
        ],
    );
}

define_property!(delegate, set_delegate, "delegate", assign, 0);
define_property!(
    wanted_frames,
    keep_wanted_frames,
    "preferredFramesPerSecond",
    isize,
    DEFAULT_FRAMES_PER_SECOND
);
define_property!(pauses_when_left, set_pauses_when_left, "pauseOnResign", bool, true);
define_property!(resumes_when_back, set_resumes_when_back, "resumeOnActive", bool, true);

/// The view of the game's interface file when there is one, else a new `GLKView` of the screen's size.
extern "C" fn load_view(this: Id, _: Sel) {
    if doors::has_interface_file(this) {
        doors::load_view(this);
        return;
    }
    let (width, height, _) = screen_points();
    let made = view::new_view(Rect::new(0.0, 0.0, width, height));
    runtime::send(made, "setAutoresizingMask:", &[FLEXIBLE_WIDTH_AND_HEIGHT]);
    runtime::send(made, "setDelegate:", &[this]);
    runtime::send(this, "setView:", &[made]);
    counted::release(made);
}

/// Starts the frames: once, however often the game's class says it appears.
extern "C" fn will_appear(this: Id, _: Sel, _animated: bool) {
    if property_get(this, LINK).unwrap_or(0) != 0 {
        return;
    }
    view::stop_drawing_when_asked(runtime::send(this, "view", &[]));
    let action = runtime::sel("_glkTick:") as usize;
    let link = runtime::send(
        runtime::class_named("CADisplayLink"),
        "displayLinkWithTarget:selector:",
        &[this, action],
    );
    property_set_object(this, LINK, link);
    set_wanted_frames(this, 0, wanted_frames(this, 0));
    runtime::send(link, "setPaused:", &[paused(this, 0) as usize]);
    let main_loop = runtime::send(runtime::class_named("NSRunLoop"), "mainRunLoop", &[]);
    let mode = string::make("kCFRunLoopCommonModes");
    runtime::send(link, "addToRunLoop:forMode:", &[main_loop, mode]);
    let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
    for (name, action) in APP_NEWS {
        let arguments = [this, runtime::sel(action) as usize, string::make(name), 0];
        runtime::send(center, "addObserver:selector:name:object:", &arguments);
    }
    if !paused(this, 0) {
        note_resume(this);
    }
}

/// Stops the frames, which also lets go of the controller.
extern "C" fn will_disappear(this: Id, _: Sel, _animated: bool) {
    let link = property_get(this, LINK).unwrap_or(0) as Id;
    if link == 0 {
        return;
    }
    let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
    for (name, _) in APP_NEWS {
        runtime::send(center, "removeObserver:name:object:", &[this, string::make(name), 0]);
    }
    runtime::send(link, "invalidate", &[]);
    property_set_object(this, LINK, 0);
}

/// One frame: the game's `-update` (or its delegate's), the view's picture, and the count.
extern "C" fn tick(this: Id, _: Sel, _link: Id) {
    if paused(this, 0) {
        return;
    }
    let started = run_loop::media_time();
    let delegate = delegate(this, 0);
    if runtime::responds(this, "update") {
        runtime::send(this, "update", &[]);
    } else if delegate != 0 && runtime::responds(delegate, "glkViewControllerUpdate:") {
        runtime::send(delegate, "glkViewControllerUpdate:", &[this]);
    }
    property_set(this, LAST_UPDATE, started.to_bits());
    let view = runtime::send(this, "view", &[]);
    if runtime::responds(view, "display") {
        let started = run_loop::media_time();
        runtime::send(view, "display", &[]);
        property_set(this, LAST_DRAW, started.to_bits());
    }
    let shown = frames_displayed(this, 0) + 1;
    property_set(this, "framesDisplayed", shown as u64);
}

extern "C" fn frames_displayed(this: Id, _: Sel) -> isize {
    property_get(this, "framesDisplayed").unwrap_or(0) as isize
}

extern "C" fn set_wanted_frames(this: Id, selector: Sel, frames: isize) {
    keep_wanted_frames(this, selector, frames);
    let link = property_get(this, LINK).unwrap_or(0) as Id;
    if link != 0 {
        runtime::send(link, "setPreferredFramesPerSecond:", &[frames as usize]);
    }
}

extern "C" fn paused(this: Id, _: Sel) -> bool {
    property_get(this, PAUSED).unwrap_or(0) != 0
}

extern "C" fn set_paused(this: Id, _: Sel, value: bool) {
    property_set(this, PAUSED_BY_LEAVING, 0);
    if paused(this, 0) == value {
        return;
    }
    // Record the new state before notifying the delegate so a re-entrant `setPaused:` call does not loop.
    property_set(this, PAUSED, value as u64);
    let delegate = delegate(this, 0);
    if delegate != 0 && runtime::responds(delegate, "glkViewController:willPause:") {
        runtime::send(delegate, "glkViewController:willPause:", &[this, value as usize]);
    }
    let link = property_get(this, LINK).unwrap_or(0) as Id;
    if link != 0 {
        runtime::send(link, "setPaused:", &[value as usize]);
    }
    if !value {
        note_resume(this);
    }
}

extern "C" fn app_leaves(this: Id, _: Sel, _news: Id) {
    if pauses_when_left(this, 0) && !paused(this, 0) {
        runtime::send(this, "setPaused:", &[1]);
        property_set(this, PAUSED_BY_LEAVING, 1);
    }
}

/// Goes on after a pause made here; a pause of the game's own stays.
extern "C" fn app_is_back(this: Id, _: Sel, _news: Id) {
    if resumes_when_back(this, 0) && property_get(this, PAUSED_BY_LEAVING).unwrap_or(0) != 0 {
        runtime::send(this, "setPaused:", &[0]);
    }
}

fn note_resume(this: Id) {
    let now = run_loop::media_time().to_bits();
    if property_get(this, FIRST_RESUME).is_none() {
        property_set(this, FIRST_RESUME, now);
    }
    property_set(this, LAST_RESUME, now);
}

/// Seconds since a noted time, but not longer than since the last resume: a pause is no game time.
fn since(this: Id, key: &'static str) -> f64 {
    let Some(resumed) = property_get(this, LAST_RESUME).map(f64::from_bits) else {
        return 0.0;
    };
    let noted = property_get(this, key).map_or(resumed, f64::from_bits);
    run_loop::media_time() - noted.max(resumed)
}

extern "C" fn since_first_resume(this: Id, _: Sel) -> f64 {
    let first = property_get(this, FIRST_RESUME).map(f64::from_bits);
    first.map_or(0.0, |first| run_loop::media_time() - first)
}

extern "C" fn since_last_resume(this: Id, _: Sel) -> f64 {
    since(this, LAST_RESUME)
}

extern "C" fn since_last_update(this: Id, _: Sel) -> f64 {
    since(this, LAST_UPDATE)
}

extern "C" fn since_last_draw(this: Id, _: Sel) -> f64 {
    since(this, LAST_DRAW)
}

extern "C" fn draw_nothing(_: Id, _: Sel, _view: Id, _rect: Rect) {}
