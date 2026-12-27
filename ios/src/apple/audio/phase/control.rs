//! The thread that reads the scene, sets the voices' levels and tells the sound thread what to play.
//!
//! It has one turn after each turn of the sound thread and after each call that changes something.
//! Used by `super::{render, sound_events, engine_mixer}`. Uses `crate::apple::shared::counted`.
//!
//! Main parts, in order: waking the thread, then one turn.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::thread::Thread;

use super::{engine_mixer, render, sound_events};
use crate::apple::shared::counted;

static THREAD: OnceLock<Thread> = OnceLock::new();
/// Set when what plays has changed, so that a new plan is due.
static CHANGED: AtomicBool = AtomicBool::new(false);

/// Says that engines or events started, stopped or ended.
pub(super) fn changed() {
    CHANGED.store(true, Ordering::Release);
    THREAD
        .get_or_init(|| {
            std::thread::Builder::new()
                .name("ios-phase".into())
                .spawn(run)
                .expect("PHASE thread")
                .thread()
                .clone()
        })
        .unpark();
}

pub(super) fn wake_from_sound_thread() {
    if let Some(thread) = THREAD.get() {
        thread.unpark();
    }
}

fn run() {
    loop {
        let mark = counted::pool_mark();
        turn();
        counted::pool_drain(mark);
        render::reclaim();
        std::thread::park();
    }
}

fn turn() {
    let publish = CHANGED.swap(false, Ordering::AcqRel);
    sound_events::refresh();
    sound_events::serve_streams();
    if publish {
        render::publish(engine_mixer::plan());
    }
}
