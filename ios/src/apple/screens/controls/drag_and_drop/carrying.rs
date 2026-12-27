//! A drag while a finger holds it: its picture follows, and the views below hear of it.
//!
//! Used by `super::interactions` and `super::landing`. Uses `super::{interactions, session}`, `controls::menus`,
//! `screens::{touch, views}`, `shared` and `apple_objects::runtime`.
//!
//! There is one drag at a time. Messages go out without anything locked, as programs may start or end things there.
//!
//! Main parts, in order: `Carried`, beginning, its picture, following the finger, the view below, and landing.

use std::sync::Mutex;

use super::interactions::{self, delegate_of, view_of, DRAG, DROP};
use super::{landing, session, Operation};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform, IDENTITY};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{frame_of, get_flag, get_id, new_view_named, tell};
use crate::apple::screens::controls::menus::{picture_of, place_in_window, tell_with_animator, Animator};
use crate::apple::screens::controls::text_drag;
use crate::apple::screens::touch::{hit_test, point_in_view};
use crate::apple::screens::views::{animate_here, may_animate};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};

const SECONDS: f64 = 0.25;
/// How much larger the picture gets when it is lifted, and how small it is when it lands.
const LIFTED: f64 = 1.05;
const LANDED: f64 = 0.2;

/// The drag that is going on.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Carried {
    session: Id,
    /// The interaction it comes from, and the one it is over.
    from: Id,
    over: Id,
    operation: Operation,
    window: Id,
    /// The picture under the finger, and how far its middle is from the finger.
    picture: Id,
    apart: Point,
    size: Size,
    /// Where the picture's middle was at first, to go back there.
    home: Point,
    has_moved: bool,
}

static CARRIED: Mutex<Option<Carried>> = Mutex::new(None);

fn carried() -> Option<Carried> {
    *CARRIED.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn change(action: impl FnOnce(&mut Carried)) {
    let mut carried = CARRIED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(carried) = carried.as_mut() {
        action(carried);
    }
}

// ----- Beginning -----

/// Lifts what an interaction's delegate offers for the finger's place.
pub(super) fn begin(from: Id, finger: Point) {
    let delegate = delegate_of(from);
    if carried().is_some() || delegate == 0 {
        return;
    }
    let session = session::made(finger);
    let items = tell(delegate, "dragInteraction:itemsForBeginningSession:", &[from, session]);
    let items = items.map_or(Vec::new(), collections::array_items);
    let place = place_in_window(view_of(from));
    let (false, Some((window, whole))) = (items.is_empty(), place) else {
        counted::release(session);
        return;
    };
    session::add_items(session, &items);
    let allows =
        |message: &str, usual: bool| tell(delegate, message, &[from, session]).map_or(usual, |yes| yes as u8 != 0);
    let moves = allows("dragInteraction:sessionAllowsMoveOperation:", true);
    runtime::send(session, "setAllowsMoveOperation:", &[usize::from(moves)]);
    let stays = allows("dragInteraction:sessionIsRestrictedToDraggingApplication:", false);
    runtime::send(session, "setRestrictedToDraggingApplication:", &[usize::from(stays)]);
    let (picture, home) = lifted(from, session, &items, window, whole);
    let message = "dragInteraction:willAnimateLiftWithAnimator:session:";
    if runtime::responds(delegate, message) {
        let animator = Animator::new(0);
        runtime::send(delegate, message, &[from, animator.0, session]);
        animator.run(SECONDS);
    }
    *CARRIED.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Carried {
        session,
        from: counted::retain(from),
        over: 0,
        operation: Operation::Cancel,
        window,
        picture,
        size: whole.size,
        apart: Point {
            x: home.x - finger.x,
            y: home.y - finger.y,
        },
        home,
        has_moved: false,
    });
    interactions::watch(from, window);
    crate::log!("a drag began with {} items: {}", items.len(), session::told(session));
}

// ----- Its picture -----

/// Puts the picture of the first item, with those of the next ones behind it, on the window; also says its middle.
fn lifted(from: Id, session: Id, items: &[Id], window: Id, whole: Rect) -> (Id, Point) {
    /// How far each item behind the first one shows.
    const BEHIND: f64 = 4.0;
    let holder = new_view_named("UIView", Rect::default());
    runtime::send(holder, "setUserInteractionEnabled:", &[0]);
    let mut middle = None;
    for (place, &item) in items.iter().take(3).enumerate().rev() {
        let message = "dragInteraction:previewForLiftingItem:session:";
        let preview = tell(delegate_of(from), message, &[from, item, session]);
        if preview == Some(0) {
            continue;
        }
        let preview = preview.unwrap_or(0);
        let (view, frame) = match preview {
            0 => (view_of(from), whole),
            preview => {
                let view = runtime::send(preview, "view", &[]);
                let known = place_in_window(view).map(|(_, frame)| frame);
                (view, known.unwrap_or_else(|| centered(whole, frame_of(view).size)))
            }
        };
        let picture = picture_of(view, preview, frame.size);
        middle = Some(middle_of(frame));
        let shift = place as f64 * BEHIND;
        send_struct(picture, "setCenter:", Point { x: shift, y: shift });
        runtime::send(holder, "addSubview:", &[picture]);
        counted::release(picture);
    }
    let middle = middle.unwrap_or(middle_of(whole));
    send_struct(holder, "setCenter:", middle);
    runtime::send(window, "addSubview:", &[holder]);
    if may_animate() {
        animate_here(
            SECONDS,
            Some(0.7),
            || send_struct(holder, "setTransform:", scaled(LIFTED)),
            None,
        );
    }
    (holder, middle)
}

fn middle_of(place: Rect) -> Point {
    Point {
        x: place.origin.x + place.size.width / 2.0,
        y: place.origin.y + place.size.height / 2.0,
    }
}

fn centered(whole: Rect, size: Size) -> Rect {
    Rect::new(
        whole.origin.x + (whole.size.width - size.width) / 2.0,
        whole.origin.y + (whole.size.height - size.height) / 2.0,
        size.width,
        size.height,
    )
}

fn scaled(scale: f64) -> Transform {
    Transform {
        a: scale,
        d: scale,
        ..IDENTITY
    }
}

// ----- Following the finger -----

pub(super) fn follow(from: Id, finger: Point) {
    let Some(now) = carried().filter(|now| now.from == from) else {
        return;
    };
    session::put_finger(now.session, finger);
    let middle = Point {
        x: finger.x + now.apart.x,
        y: finger.y + now.apart.y,
    };
    send_struct(now.picture, "setCenter:", middle);
    let delegate = delegate_of(from);
    if !now.has_moved {
        change(|carried| carried.has_moved = true);
        tell(delegate, "dragInteraction:sessionWillBegin:", &[from, now.session]);
    }
    tell(delegate, "dragInteraction:sessionDidMove:", &[from, now.session]);
    look_below(now.session, now.window, finger);
}

/// Once more what the finger's last place means, as what is below it may have scrolled on.
pub(super) fn rest(from: Id) {
    if let Some(now) = carried().filter(|now| now.from == from && now.has_moved) {
        look_below(now.session, now.window, session::finger(now.session));
    }
}

/// Another finger tapped while a drag is under way: the items there, if any, join it.
pub(super) fn tapped(from: Id, finger: Point) {
    let Some(now) = carried().filter(|now| now.from == from) else {
        return;
    };
    let class = runtime::class_named(DRAG);
    let mut view = hit_test(now.window, finger);
    while view != 0 {
        for one in collections::array_items(runtime::send(view, "interactions", &[])) {
            let is_on = runtime::is_kind_of(one, class) && get_flag(one, "enabled", false);
            let items = if is_on {
                items_to_add(one, now.session, point_in_view(view, finger))
            } else {
                Vec::new()
            };
            if !items.is_empty() {
                session::add_items(now.session, &items);
                return;
            }
        }
        view = runtime::send(view, "superview", &[]);
    }
}

fn items_to_add(interaction: Id, session: Id, point: Point) -> Vec<Id> {
    let delegate = delegate_of(interaction);
    let message = "dragInteraction:itemsForAddingToSession:withTouchAtPoint:";
    if delegate == 0 || !runtime::responds(delegate, message) {
        return Vec::new();
    }
    let selector = runtime::sel(message);
    let items = runtime::imp_to_tell(delegate, selector).map_or(0, |function| {
        let ask: extern "C" fn(Id, Sel, Id, Id, Point) -> Id = unsafe { std::mem::transmute(function) };
        ask(delegate, selector, interaction, session, point)
    });
    if items == 0 {
        return Vec::new();
    }
    collections::array_items(items)
}

// ----- The view below -----

/// The innermost view under a point that takes the session.
fn taker(session: Id, window: Id, finger: Point) -> Id {
    let class = runtime::class_named(DROP);
    let mut view = hit_test(window, finger);
    while view != 0 {
        // A text field or view takes drops without the program asking for it.
        text_drag::join(view);
        let interactions = collections::array_items(runtime::send(view, "interactions", &[]));
        let mut drops = interactions.into_iter().filter(|&one| runtime::is_kind_of(one, class));
        let takes = |&drop: &Id| {
            let delegate = delegate_of(drop);
            let asked = tell(delegate, "dropInteraction:canHandleSession:", &[drop, session]);
            delegate != 0 && asked.is_none_or(|yes| yes as u8 != 0)
        };
        if let Some(drop) = drops.find(takes) {
            return drop;
        }
        view = runtime::send(view, "superview", &[]);
    }
    0
}

fn look_below(session: Id, window: Id, finger: Point) {
    super::spring_loading::hover(window, finger);
    let over = taker(session, window, finger);
    let old = carried().map_or(0, |now| now.over);
    if old != over {
        if old != 0 {
            tell(delegate_of(old), "dropInteraction:sessionDidExit:", &[old, session]);
            counted::release(old);
        }
        change(|carried| {
            carried.over = counted::retain(over);
            carried.operation = Operation::Cancel;
        });
        if over != 0 {
            tell(delegate_of(over), "dropInteraction:sessionDidEnter:", &[over, session]);
        }
    }
    if over == 0 {
        return;
    }
    let proposal = tell(delegate_of(over), "dropInteraction:sessionDidUpdate:", &[over, session]).unwrap_or(0);
    let mut operation = match proposal {
        0 => Operation::Cancel,
        proposal => Operation::of(runtime::send(proposal, "operation", &[])),
    };
    if operation == Operation::Move && !get_flag(session, "allowsMoveOperation", true) {
        operation = Operation::Forbidden;
    }
    change(|carried| carried.operation = operation);
}

// ----- Landing -----

pub(super) fn let_go(from: Id, finger: Point) {
    let Some(now) = carried().filter(|now| now.from == from) else {
        return;
    };
    session::put_finger(now.session, finger);
    look_below(now.session, now.window, finger);
    end(true);
}

/// The system took the finger away.
pub(super) fn give_up(from: Id) {
    if carried().is_some_and(|now| now.from == from) {
        end(false);
    }
}

fn end(may_drop: bool) {
    super::spring_loading::cancel();
    let now = CARRIED.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take();
    let Some(now) = now else {
        return;
    };
    let drops = may_drop && now.over != 0 && now.operation.is_done();
    let operation = if drops { now.operation } else { Operation::Cancel };
    let ours = delegate_of(now.from);
    let words = [now.from, now.session, operation as usize];
    tell(ours, "dragInteraction:session:willEndWithOperation:", &words);
    if now.over != 0 {
        let theirs = delegate_of(now.over);
        let message = if drops {
            "dropInteraction:performDrop:"
        } else {
            "dropInteraction:sessionDidExit:"
        };
        tell(theirs, message, &[now.over, now.session]);
    }
    let landed = landing::take();
    let size = now.size;
    let chosen = landed
        .place
        .map(|place| (middle_of(place), landing::fitted(size, place.size)));
    let place = match drops {
        true => chosen.or_else(|| landing_place(&now)),
        false => Some((now.home, 1.0)),
    };
    let shows_change = |item: Id| {
        if drops {
            let message = "dropInteraction:item:willAnimateDropWithAnimator:";
            tell_with_animator(delegate_of(now.over), message, now.over, item, SECONDS);
        } else {
            let message = "dragInteraction:item:willAnimateCancelWithAnimator:";
            tell_with_animator(ours, message, now.from, item, SECONDS);
        }
    };
    session::items(now.session).into_iter().for_each(shows_change);
    landed.animators.into_iter().for_each(|animator| animator.run(SECONDS));
    interactions::stop_watching(now.from);
    let finished = move || {
        runtime::send(now.picture, "removeFromSuperview", &[]);
        if now.over != 0 {
            let theirs = delegate_of(now.over);
            if drops {
                tell(theirs, "dropInteraction:concludeDrop:", &[now.over, now.session]);
                tell(
                    ours,
                    "dragInteraction:sessionDidTransferItems:",
                    &[now.from, now.session],
                );
            }
            tell(theirs, "dropInteraction:sessionDidEnd:", &[now.over, now.session]);
        }
        tell(ours, "dragInteraction:session:didEndWithOperation:", &words);
        for object in [now.picture, now.over, now.from, now.session] {
            counted::release(object);
        }
    };
    if !may_animate() {
        return finished();
    }
    let work = || {
        if let Some((middle, scale)) = place {
            send_struct(now.picture, "setCenter:", middle);
            send_struct(now.picture, "setTransform:", scaled(scale));
        }
        if drops {
            send_struct(now.picture, "setAlpha:", 0.0f64);
        }
    };
    animate_here(SECONDS, None, work, Some(Box::new(move |_| finished())));
}

/// Where the picture goes when it is dropped, and how large it is there.
fn landing_place(now: &Carried) -> Option<(Point, f64)> {
    let message = "dropInteraction:previewForDroppingItem:withDefault:";
    let item = session::items(now.session).first().copied().unwrap_or(0);
    let class = runtime::class_named("UITargetedDragPreview");
    let usual = runtime::send(class, "alloc", &[]);
    let usual = counted::autorelease(runtime::send(usual, "initWithView:", &[now.picture]));
    let preview = tell(delegate_of(now.over), message, &[now.over, item, usual])?;
    if preview == 0 {
        return None;
    }
    let target = runtime::send(preview, "target", &[]);
    let container = get_id(target, "container");
    if preview == usual || container == 0 {
        return Some((session::finger(now.session), LANDED));
    }
    let (_, frame) = place_in_window(container)?;
    let center: Point = ask(target, "center");
    let bounds: Rect = ask(container, "bounds");
    let middle = Point {
        x: frame.origin.x + center.x - bounds.origin.x,
        y: frame.origin.y + center.y - bounds.origin.y,
    };
    Some((middle, 1.0))
}
