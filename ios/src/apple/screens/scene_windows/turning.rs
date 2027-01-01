//! Turning the interface while the app runs, and the coordinator view controllers animate alongside.
//!
//! Used by `super::geometry`. Uses `super::geometry`, `screens::views`, `graphics::geometry`,
//! `core_data::{foundation, run_loop}`, `shared`, `apple_objects::runtime` and `apple_system::mach`.
//!
//! Main parts, in order: which ways are allowed, `turn`, and the coordinator.

use std::sync::{Mutex, MutexGuard};

use super::geometry;
use crate::apple::core_data::{foundation, run_loop};
use crate::apple::graphics::geometry::{Rect, Size, Transform, IDENTITY};
use crate::apple::screens::views::{key_window, screen_direction, screen_points, send_rect, turn_interface, windows};
use crate::apple::shared::asking::ask;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};

const SECONDS: f64 = 0.3;
/// The order in which a new way is chosen when several would do.
const PREFERRED: [isize; 4] = [3, 4, 1, 2];
const UPRIGHT: [isize; 2] = [1, 2];
const COORDINATOR: &str = "_UIViewControllerTurnCoordinator";

/// The blocks a turn's view controllers asked to have run with its animation and after it.
#[derive(Default)]
struct Asked {
    animations: Vec<usize>,
    completions: Vec<usize>,
}

static ASKED: Mutex<Asked> = Mutex::new(Asked {
    animations: Vec::new(),
    completions: Vec::new(),
});

fn asked() -> MutexGuard<'static, Asked> {
    ASKED.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn application() -> Id {
    runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[])
}

// ----- Which ways are allowed -----

pub(super) fn current() -> isize {
    screen_direction()
}

/// The root view controller of a window and everything presented over it.
fn controllers(window: Id) -> Vec<Id> {
    let mut list = Vec::new();
    let mut next = runtime::send(window, "rootViewController", &[]);
    while next != 0 && !list.contains(&next) {
        list.push(next);
        next = runtime::send(next, "presentedViewController", &[]);
    }
    list
}

/// What both the app (its delegate first, else `Info.plist` defaults) and the screen on top allow,
/// as a `UIInterfaceOrientationMask`.
pub(super) fn allowed() -> usize {
    let window = key_window();
    let app_object = application();
    let delegate = runtime::send(app_object, "delegate", &[]);
    let ask = "application:supportedInterfaceOrientationsForWindow:";
    let app = if delegate != 0 && runtime::responds(delegate, ask) {
        let mask = runtime::send(delegate, ask, &[app_object, window]);
        if mask != 0 {
            mask
        } else {
            runtime::send(app_object, "supportedInterfaceOrientationsForWindow:", &[window])
        }
    } else {
        runtime::send(app_object, "supportedInterfaceOrientationsForWindow:", &[window])
    };
    let Some(&top) = controllers(window).last() else {
        return app;
    };
    match app & runtime::send(top, "supportedInterfaceOrientations", &[]) {
        0 => app,
        both => both,
    }
}

/// The way to face for a mask of acceptable ones: the present way if it is among them.
pub(super) fn pick(mask: usize) -> Option<isize> {
    let now = current();
    [now].into_iter().chain(PREFERRED).find(|way| mask & (1 << way) != 0)
}

// ----- Turning -----

fn send_size(controller: Id, size: Size, coordinator: Id) {
    let selector = runtime::sel("viewWillTransitionToSize:withTransitionCoordinator:");
    if let Some(found) = runtime::imp_for(controller, selector) {
        let tell: extern "C" fn(Id, Sel, Size, Id) = unsafe { std::mem::transmute(found) };
        tell(controller, selector, size, coordinator);
    }
}

fn scene_delegate_hears(scene: Id, previous_geometry: Id, from: isize) {
    let delegate = runtime::send(scene, "delegate", &[]);
    if delegate == 0 {
        return;
    }
    let older = "windowScene:didUpdateCoordinateSpace:interfaceOrientation:traitCollection:";
    if runtime::responds(delegate, older) {
        let screen = runtime::send(runtime::class_named("UIScreen"), "mainScreen", &[]);
        let traits = runtime::send(screen, "traitCollection", &[]);
        runtime::send(delegate, older, &[scene, screen, from as usize, traits]);
    }
    let newer = "windowScene:didUpdateEffectiveGeometry:";
    if runtime::responds(delegate, newer) {
        runtime::send(delegate, newer, &[scene, previous_geometry]);
    }
}

/// Makes the interface face `way`, telling everything that iOS tells on a turn.
pub(super) fn turn(scene: Id, way: isize) {
    let from = current();
    if way == from {
        return;
    }
    let swaps = UPRIGHT.contains(&from) != UPRIGHT.contains(&way);
    let (width, height, _) = screen_points();
    // Only windows that filled the screen keep filling it.
    let full: Vec<Id> = windows()
        .into_iter()
        .filter(|&window| {
            let bounds = ask::<Rect>(window, "bounds").size;
            swaps && (bounds.width - width).abs() < 0.5 && (bounds.height - height).abs() < 0.5
        })
        .collect();
    let size = Size {
        width: height,
        height: width,
    };
    let coordinator = runtime::send(runtime::class_named(COORDINATOR), "alloc", &[]);
    let coordinator = runtime::send(coordinator, "init", &[]);
    property_set(coordinator, "window", key_window() as u64);
    property_set(coordinator, "from", from as u64);
    property_set(coordinator, "to", way as u64);
    foundation::post(
        "UIApplicationWillChangeStatusBarOrientationNotification",
        application(),
        0,
    );
    for &window in &full {
        for controller in controllers(window) {
            send_size(controller, size, coordinator);
        }
    }
    let previous = runtime::send(scene, "effectiveGeometry", &[]);
    runtime::send(previous, "retain", &[]);
    geometry::changing(scene, || {
        turn_interface(way);
        geometry::tell_screen(way as i32);
    });
    for &window in &full {
        let whole = Rect::new(0.0, 0.0, size.width, size.height);
        send_rect(window, "setFrame:", whole);
        for controller in controllers(window) {
            send_rect(runtime::send(controller, "view", &[]), "setFrame:", whole);
        }
    }
    run_alongside(coordinator);
    scene_delegate_hears(scene, previous, from);
    runtime::send(previous, "release", &[]);
    foundation::post(
        "UIApplicationDidChangeStatusBarOrientationNotification",
        application(),
        0,
    );
}

fn run_block(block: usize, context: Id) {
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(block, context);
    mach::block_release(block as *mut BlockHeader);
}

/// Runs the kept animation blocks inside one animation, and the completions when it is over.
fn run_alongside(coordinator: Id) {
    let Asked {
        animations,
        completions,
    } = std::mem::take(&mut *asked());
    if !animations.is_empty() {
        let together = mach::closure_block(Box::new(move || {
            for block in animations {
                run_block(block, coordinator);
            }
        }));
        let class = runtime::class_named("UIView");
        let selector = runtime::sel("animateWithDuration:animations:");
        if let Some(found) = runtime::imp_for(class, selector) {
            let animate: extern "C" fn(Id, Sel, f64, usize) = unsafe { std::mem::transmute(found) };
            animate(class, selector, SECONDS, together);
        }
        mach::block_release(together as *mut BlockHeader);
    }
    run_loop::post_after(
        SECONDS,
        Box::new(move || {
            for block in completions {
                run_block(block, coordinator);
            }
            runtime::send(coordinator, "release", &[]);
        }),
    );
}

// ----- The coordinator -----

pub(super) fn register() {
    let class = define_class(COORDINATOR, "NSObject", 8);
    methods(
        class,
        &[
            ("animateAlongsideTransition:completion:", animate as usize),
            (
                "animateAlongsideTransitionInView:animation:completion:",
                animate_in as usize,
            ),
            // A turn is never driven by a finger, so these blocks have nothing to hear.
            ("notifyWhenInteractionChangesUsingBlock:", ignore as usize),
            ("notifyWhenInteractionEndsUsingBlock:", ignore as usize),
            ("isAnimated", yes as usize),
            ("isInteractive", no as usize),
            ("initiallyInteractive", no as usize),
            ("isInterruptible", no as usize),
            ("isCancelled", no as usize),
            ("presentationStyle", zero as usize),
            ("completionCurve", zero as usize),
            ("transitionDuration", seconds as usize),
            ("percentComplete", one as usize),
            ("completionVelocity", one as usize),
            ("containerView", container as usize),
            ("viewControllerForKey:", controller_for as usize),
            ("viewForKey:", view_for as usize),
            ("targetTransform", target_transform as usize),
        ],
    );
}

fn keep(list: &mut Vec<usize>, block: usize) {
    if block != 0 {
        list.push(mach::block_copy(block as *mut BlockHeader) as usize);
    }
}

extern "C" fn animate(_this: Id, _: Sel, animation: usize, completion: usize) -> bool {
    let mut asked = asked();
    keep(&mut asked.animations, animation);
    keep(&mut asked.completions, completion);
    true
}

extern "C" fn animate_in(this: Id, selector: Sel, _view: Id, animation: usize, completion: usize) -> bool {
    animate(this, selector, animation, completion)
}

extern "C" fn ignore(_this: Id, _: Sel, _block: usize) {}

extern "C" fn yes(_this: Id, _: Sel) -> bool {
    true
}

extern "C" fn no(_this: Id, _: Sel) -> bool {
    false
}

extern "C" fn zero(_this: Id, _: Sel) -> isize {
    0
}

extern "C" fn seconds(_this: Id, _: Sel) -> f64 {
    SECONDS
}

extern "C" fn one(_this: Id, _: Sel) -> f64 {
    1.0
}

extern "C" fn container(this: Id, _: Sel) -> Id {
    property_get(this, "window").unwrap_or(0) as Id
}

/// Both sides of a turn are the same controller, the window's root.
extern "C" fn controller_for(this: Id, selector: Sel, _key: Id) -> Id {
    runtime::send(container(this, selector), "rootViewController", &[])
}

extern "C" fn view_for(this: Id, selector: Sel, key: Id) -> Id {
    runtime::send(controller_for(this, selector, key), "view", &[])
}

/// The rotation of the window between the old way and the new one.
extern "C" fn target_transform(this: Id, _: Sel) -> Transform {
    let angle = |key| match property_get(this, key).unwrap_or(1) {
        2 => std::f64::consts::PI,
        3 => std::f64::consts::FRAC_PI_2,
        4 => -std::f64::consts::FRAC_PI_2,
        _ => 0.0,
    };
    let turned: f64 = angle("to") - angle("from");
    let (sine, cosine) = turned.sin_cos();
    Transform {
        a: cosine.round(),
        b: sine.round(),
        c: -sine.round(),
        d: cosine.round(),
        ..IDENTITY
    }
}
