//! Frees Apple's own objects (texts, lists, a frame's drawing objects) that nobody uses any more.
//!
//! Used by `super::game_objects` and `super::counted`, which count the holders of these objects, and
//! by the modules whose classes are listed with `sweep_class`. Uses `super::process_memory` to look
//! through the memory, and `crate::apple_system::heap`.
//!
//! Much of our code knows such an object without holding it. So an object without holders is not
//! freed at once: from time to time a thread looks through all of the process's memory for the
//! addresses of these objects. One that stands nowhere, twice in a row, cannot be used again.
//!
//! The lists here hold every address turned around, or they would be found themselves.
//!
//! Main parts, in order: listing classes, `offer` and `offer_remainder`, the thread and when it works, and one sweep.

use std::sync::atomic::AtomicUsize;
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use super::counted::{self, add_class, has_class};
use super::{game_objects, process_memory};
use crate::apple_objects::runtime::Id;
use crate::apple_system::heap;

const SWEPT_CLASS_SLOTS: usize = 256;
/// So many new objects without holders are worth a sweep at once.
const MANY: usize = 100_000;
/// So many are worth one after `PATIENCE`.
const SOME: usize = 2_000;
const PATIENCE: Duration = Duration::from_secs(60);
/// Sweeps in a row that must not find an object before it is freed.
const NEEDED_SWEEPS: u8 = 2;
/// The sweeping thread steps back for everything else.
const LOW_PRIORITY: libc::c_int = 10;

static SWEPT_CLASSES: [AtomicUsize; SWEPT_CLASS_SLOTS] = [const { AtomicUsize::new(0) }; SWEPT_CLASS_SLOTS];
/// Swept classes whose contents are let go as soon as their last holder leaves.
static RELEASING_CLASSES: [AtomicUsize; SWEPT_CLASS_SLOTS] = [const { AtomicUsize::new(0) }; SWEPT_CLASS_SLOTS];
static CLEAN_UPS: Mutex<Vec<(usize, fn(Id))>> = Mutex::new(Vec::new());
/// Objects without holders that came since the last sweep, turned around.
static OFFERED: Mutex<Vec<usize>> = Mutex::new(Vec::new());
static ENOUGH: Condvar = Condvar::new();

/// An object without holders, turned around, and how many sweeps in a row did not find it.
struct Unheld {
    turned: usize,
    missed: u8,
}

/// The objects of exactly this class are freed once nothing uses them; `clean_up` lets go of what
/// one holds beside its properties.
pub fn sweep_class(class: usize, clean_up: fn(Id)) {
    if class != 0 && add_class(&SWEPT_CLASSES, class) {
        CLEAN_UPS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((class, clean_up));
    }
}

/// Like `sweep_class`, but runs `clean_up` and drops associated objects and properties right when
/// the last reference ends while the sweeper frees the empty shell later.
pub fn sweep_releasing_class(class: usize, clean_up: fn(Id)) {
    if class != 0 && add_class(&SWEPT_CLASSES, class) {
        add_class(&RELEASING_CLASSES, class);
        CLEAN_UPS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((class, clean_up));
    }
}

/// Whether objects of this class are freed here.
#[inline]
pub(super) fn is_swept_class(class: usize) -> bool {
    class != 0 && has_class(&SWEPT_CLASSES, class)
}

fn clean_up_for(class: usize) -> Option<fn(Id)> {
    let clean_ups = CLEAN_UPS.lock().unwrap_or_else(PoisonError::into_inner);
    clean_ups
        .iter()
        .find(|&&(swept, _)| swept == class)
        .map(|&(_, run)| run)
}

/// The last holder of an object let go of it.
pub(super) fn offer(object: Id) {
    // SAFETY: a counted object, which starts with its class.
    let class = unsafe { *(object as *const usize) };
    if class != 0 && has_class(&RELEASING_CLASSES, class) {
        counted::finish_releasing(object, clean_up_for(class));
    }
    static WORKS: OnceLock<bool> = OnceLock::new();
    if !*WORKS.get_or_init(begin) {
        return;
    }
    let mut offered = OFFERED.lock().unwrap_or_else(PoisonError::into_inner);
    offered.push(!object);
    if offered.len() == MANY {
        ENOUGH.notify_one();
    }
}

/// An object ended and let go of all it held: only its own small block is left to free.
pub(super) fn offer_remainder(object: Id) {
    if game_objects::counts_from_birth() {
        game_objects::note_unheld(object);
        offer(object);
    }
}

/// Starts the thread, where the system lets a process look through its own memory.
fn begin() -> bool {
    if !process_memory::can_read() {
        crate::log!("memory cannot be looked through here: unused texts and lists stay");
        return false;
    }
    let started = std::thread::Builder::new().name("sweeper".into()).spawn(work);
    started.is_ok()
}

fn work() {
    // SAFETY: a plain request for this thread alone; it may be refused.
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, LOW_PRIORITY) };
    let mut unheld: Vec<Unheld> = Vec::new();
    loop {
        unheld.extend(wait_for_enough().into_iter().map(|turned| Unheld { turned, missed: 0 }));
        sweep(&mut unheld);
    }
}

fn wait_for_enough() -> Vec<usize> {
    let mut offered = OFFERED.lock().unwrap_or_else(PoisonError::into_inner);
    let began = Instant::now();
    while offered.len() < MANY && !(offered.len() >= SOME && began.elapsed() >= PATIENCE) {
        offered = ENOUGH
            .wait_timeout(offered, PATIENCE)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
    std::mem::take(&mut offered)
}

/// Looks for every object without holders and frees those that were not found often enough.
fn sweep(unheld: &mut Vec<Unheld>) {
    let began = Instant::now();
    // One that somebody holds again comes back here by itself when it is let go of.
    unheld.retain(|entry| game_objects::is_unheld(!entry.turned));
    for entry in unheld.iter() {
        game_objects::begin_search(!entry.turned);
    }
    let Some(lowest) = unheld.iter().map(|entry| !entry.turned).min() else {
        return;
    };
    let highest = unheld.iter().map(|entry| !entry.turned).max().unwrap_or(lowest);
    let Some(looked_through) = process_memory::each_word_between(lowest, highest, game_objects::note_found) else {
        // Not all of it could be read, so nothing is certain.
        return unheld.iter_mut().for_each(|entry| entry.missed = 0);
    };
    let before = unheld.len();
    let mut found = 0;
    unheld.retain_mut(|entry| {
        let object = !entry.turned;
        if !game_objects::is_unheld(object) {
            return false;
        }
        if game_objects::was_found(object) {
            found += 1;
            entry.missed = 0;
            return true;
        }
        entry.missed += 1;
        if entry.missed < NEEDED_SWEEPS {
            return true;
        }
        free(object);
        false
    });
    crate::log!(
        "sweep: {} of {before} unused objects freed, {found} still named somewhere; {} MB looked through in {} ms",
        before - unheld.len(),
        looked_through >> 20,
        began.elapsed().as_millis()
    );
}

fn free(object: Id) {
    // SAFETY: a counted object, which starts with its class.
    let class = unsafe { *(object as *const usize) };
    if !has_class(&RELEASING_CLASSES, class) {
        counted::finish_swept(object, clean_up_for(class));
    }
    game_objects::end_object(object);
    heap::free(object as *mut libc::c_void);
}
