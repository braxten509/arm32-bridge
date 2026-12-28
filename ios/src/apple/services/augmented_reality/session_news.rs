//! What a session tells: its delegate on the delegate's queue, the views that show it on the main thread.
//!
//! Used by `session`, `camera_feed` and the AR views. Uses `apple::shared` and `apple_objects::runtime`.
//!
//! A frame is left out for a delegate that still has the one before, as an iPhone drops frames a game is
//! too slow for. Everything else is told, in order.
//!
//! Main parts, in order: `News`, the views that watch, `tell` and `fail`, and the messages themselves.

use std::sync::atomic::Ordering;
use std::sync::{Mutex, PoisonError};

use super::session_anchors::Anchor;
use super::{anchors, errors, kept_weakly, object_of, session};
use crate::apple::core_data::run_loop::{self, Work};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id};

/// Set on a view while a call to look at its session is on its way.
const WOKEN: &str = "augmentedWoken";

/// What happened to a session.
pub(super) enum News {
    /// The camera object whose tracking state is new, and the run it belongs to.
    Tracking(Id, u64),
    Added(Vec<Anchor>),
    Moved(Vec<Anchor>),
    Removed(Vec<Anchor>),
    Interrupted,
    Resumed,
    Failed(isize),
    /// A frame, and the run it belongs to.
    Frame(Id, u64),
}

impl News {
    /// The same news for a view's delegate, which hears of the session but not of anchors and frames.
    fn for_observers(&self) -> Option<News> {
        match self {
            News::Tracking(camera, run) => Some(News::Tracking(*camera, *run)),
            News::Interrupted => Some(News::Interrupted),
            News::Resumed => Some(News::Resumed),
            News::Failed(code) => Some(News::Failed(*code)),
            _ => None,
        }
    }

    /// Whether this still holds: news of a run goes unsaid once the session is paused or run anew.
    fn current(&self, session: Id) -> bool {
        match self {
            News::Tracking(_, run) | News::Frame(_, run) => {
                session::with_state(session, |state| state.running && state.generation == *run) == Some(true)
            }
            _ => true,
        }
    }
}

// ----- Views -----

/// The views that show a session, as weak references whose places stay the same.
struct Watcher(Box<Id>);

static WATCHERS: Mutex<Vec<Watcher>> = Mutex::new(Vec::new());

/// Has a view called (`gamebridgeSessionMoved`) whenever something of its session changes.
pub(super) fn watch(view: Id) {
    let mut weak = Watcher(Box::new(0));
    counted::store_weak(&mut *weak.0, view);
    WATCHERS.lock().unwrap_or_else(PoisonError::into_inner).push(weak);
}

/// The views that show `session`, each held until the caller releases it.
fn views_of(session: Id) -> Vec<Id> {
    let held: Vec<Id> = {
        let mut watchers = WATCHERS.lock().unwrap_or_else(PoisonError::into_inner);
        let held: Vec<Id> = watchers
            .iter()
            .map(|watcher| counted::load_weak_retained(&*watcher.0))
            .collect();
        let mut alive = held.iter();
        watchers.retain(|_| alive.next().is_some_and(|&view| view != 0));
        held
    };
    let mut views = Vec::new();
    for view in held.into_iter().filter(|&view| view != 0) {
        if object_of(view, "session") == session {
            views.push(view);
        } else {
            counted::release(view);
        }
    }
    views
}

/// Has every view of a session look at it again, soon and on the main thread.
pub(super) fn wake_views(session: Id) {
    for view in views_of(session) {
        if property_get(view, WOKEN).unwrap_or(0) != 0 {
            counted::release(view);
            continue;
        }
        property_set(view, WOKEN, 1);
        on_main(move || {
            property_set(view, WOKEN, 0);
            runtime::send(view, "gamebridgeSessionMoved", &[]);
            counted::release(view);
        });
    }
}

fn on_main(work: impl FnOnce() + Send + 'static) {
    let pooled = move || {
        let mark = counted::pool_mark();
        work();
        counted::pool_drain(mark);
    };
    run_loop::post(Work::Native(Box::new(pooled)));
}

// ----- Telling -----

/// A run can't go on: the session stops and says why.
pub(super) fn fail(session: Id, code: isize) {
    session::halt(session);
    tell(session, News::Failed(code));
}

/// Keeps what `news` speaks of alive until it has been heard; anchors are held by the news itself.
fn hold(news: &News) {
    if let News::Tracking(object, _) | News::Frame(object, _) = news {
        counted::retain(*object);
    }
}

fn let_go(news: News) {
    if let News::Tracking(object, _) | News::Frame(object, _) = news {
        counted::release(object);
    }
}

pub(super) fn tell(session: Id, news: News) {
    hold(&news);
    let frame_on_its_way = if matches!(news, News::Frame(..)) {
        let flag = session::with_state(session, |state| state.frame_on_its_way.clone());
        match flag {
            Some(flag) if !flag.swap(true, Ordering::AcqRel) => Some(flag),
            _ => return let_go(news),
        }
    } else {
        None
    };
    tell_views(session, &news);
    counted::retain(session);
    let deliver = move || {
        hear(kept_weakly::held(session, "delegate"), session, &news);
        if let Some(flag) = frame_on_its_way {
            flag.store(false, Ordering::Release);
        }
        let_go(news);
        counted::release(session);
    };
    match object_of(session, "delegateQueue") {
        0 => on_main(deliver),
        queue => done_blocks::run(queue, deliver),
    }
}

/// The delegates of the views hear what a session's observer hears.
fn tell_views(session: Id, news: &News) {
    if news.for_observers().is_none() {
        return;
    }
    for view in views_of(session) {
        let Some(copy) = news.for_observers() else {
            continue;
        };
        hold(&copy);
        on_main(move || {
            hear(kept_weakly::held(view, "delegate"), session, &copy);
            let_go(copy);
            counted::release(view);
        });
    }
}

/// Sends a listener that is held for this the message of `news`, and lets go of it.
fn hear(listener: Id, session: Id, news: &News) {
    if listener == 0 {
        return;
    }
    if news.current(session) {
        send(listener, session, news);
    }
    counted::release(listener);
}

fn array_of(anchors: &[Anchor]) -> Id {
    let objects: Vec<Id> = anchors.iter().map(|anchor| anchor.object).collect();
    anchors::array_of(&objects)
}

fn send(listener: Id, session: Id, news: &News) {
    let message = match news {
        News::Tracking(..) => "session:cameraDidChangeTrackingState:",
        News::Added(_) => "session:didAddAnchors:",
        News::Moved(_) => "session:didUpdateAnchors:",
        News::Removed(_) => "session:didRemoveAnchors:",
        News::Interrupted => "sessionWasInterrupted:",
        News::Resumed => "sessionInterruptionEnded:",
        News::Failed(_) => "session:didFailWithError:",
        News::Frame(..) => "session:didUpdateFrame:",
    };
    if !runtime::responds(listener, message) {
        return;
    }
    let value = match news {
        News::Tracking(object, _) | News::Frame(object, _) => *object,
        News::Added(list) | News::Moved(list) | News::Removed(list) => array_of(list),
        News::Failed(code) => errors::error(*code),
        News::Interrupted | News::Resumed => 0,
    };
    if matches!(news, News::Interrupted | News::Resumed) {
        runtime::send(listener, message, &[session]);
    } else {
        runtime::send(listener, message, &[session, value]);
    }
}
