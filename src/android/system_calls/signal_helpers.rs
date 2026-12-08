//! Background signal helper pool for delivering signals to threads parked in blocking host calls.
//!
//! Used by `super::signals` (`request`, `BORROWS`). Uses `super::signals::has_deliverable`,
//! `super::threads::{identity, Identity}`, and `crate::engine::runtime`.
//!
//! A service thread checks 1 ms after a send: if the thread is still outside guest code with a
//! deliverable signal, a helper host thread borrows its identity and parked registers to run
//! the handler. The original thread waits on re-entry until the helper finishes.
//!
//! Main parts, in order: job/request queues, `request` entry point, service loop, and helper pool.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::signals::has_deliverable;
use super::threads::{identity, Identity};
use crate::engine::runtime::{self, Runner, OUTSIDE};

struct Job {
    identity: Arc<Identity>,
    target: Arc<Runner>,
}

/// Threads to look at again, with when.
static REQUESTS: (Mutex<Vec<(u32, Instant)>>, Condvar) = (Mutex::new(Vec::new()), Condvar::new());
/// Helpers waiting for work: (number, where to send it).
static IDLE: Mutex<Vec<(u32, Sender<Job>)>> = Mutex::new(Vec::new());
static NEXT_HELPER: AtomicU32 = AtomicU32::new(1);
/// Borrows started (shown with the stats).
pub(super) static BORROWS: AtomicU64 = AtomicU64::new(0);

const GRACE: Duration = Duration::from_millis(1);

pub(super) fn request(handle: u32) {
    static SERVICE: OnceLock<()> = OnceLock::new();
    SERVICE.get_or_init(|| {
        std::thread::Builder::new()
            .name("arm32-signals".into())
            .spawn(service)
            .expect("start the signal service");
    });
    let (requests, ready) = &REQUESTS;
    let mut requests = requests.lock().unwrap_or_else(|poison| poison.into_inner());
    if !requests.iter().any(|&(waiting, _)| waiting == handle) {
        requests.push((handle, Instant::now() + GRACE));
        ready.notify_one();
    }
}

fn service() {
    let (requests, ready) = &REQUESTS;
    loop {
        let due: Vec<u32> = {
            let mut requests = requests.lock().unwrap_or_else(|poison| poison.into_inner());
            loop {
                let now = Instant::now();
                match requests.iter().map(|&(_, at)| at).min() {
                    None => requests = ready.wait(requests).unwrap_or_else(|poison| poison.into_inner()),
                    Some(at) if at > now => {
                        requests = ready
                            .wait_timeout(requests, at - now)
                            .unwrap_or_else(|poison| poison.into_inner())
                            .0
                    }
                    Some(_) => break,
                }
            }
            let now = Instant::now();
            let due = requests
                .iter()
                .filter(|&&(_, at)| at <= now)
                .map(|&(handle, _)| handle)
                .collect();
            requests.retain(|&(_, at)| at > now);
            due
        };
        for handle in due {
            borrow(handle);
        }
    }
}

/// Starts a helper for `handle` if it is still stuck outside guest code with a deliverable signal.
fn borrow(handle: u32) {
    let Some(identity) = identity(handle) else { return };
    let Some(target) = identity
        .runner
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
    else {
        return;
    };
    if !has_deliverable(&identity) || target.state.load(Ordering::SeqCst) != OUTSIDE {
        return;
    }
    let (number, sender) = take_helper();
    if identity
        .borrower
        .compare_exchange(0, number, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        IDLE.lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push((number, sender));
        return;
    }
    // Pairs with the thread's entry: it stores IN_GUEST, then loads borrower.
    if target.state.load(Ordering::SeqCst) != OUTSIDE
        || target.suspension_requested()
        || !target.parked_valid.load(Ordering::Relaxed)
        || identity.exiting.load(Ordering::SeqCst)
    {
        runtime::clear_borrower(&identity); // it delivers them itself
        IDLE.lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push((number, sender));
        return;
    }
    BORROWS.fetch_add(1, Ordering::Relaxed);
    if let Err(failed) = sender.send(Job { identity, target }) {
        runtime::clear_borrower(&failed.0.identity);
    }
}

/// An idle helper, or a new one (each keeps its engine for later borrows).
fn take_helper() -> (u32, Sender<Job>) {
    if let Some(idle) = IDLE.lock().unwrap_or_else(|poison| poison.into_inner()).pop() {
        return idle;
    }
    let number = NEXT_HELPER.fetch_add(1, Ordering::Relaxed);
    let (sender, jobs) = channel::<Job>();
    let own = sender.clone();
    std::thread::Builder::new()
        .name(format!("arm32-signal-helper-{number}"))
        .spawn(move || helper(number, jobs, own))
        .expect("start a signal helper");
    (number, sender)
}

fn helper(number: u32, jobs: Receiver<Job>, own: Sender<Job>) {
    runtime::become_helper(number);
    for Job { identity, target } in jobs {
        runtime::deliver_for(&identity, &target);
        identity
            .helper_runner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take();
        runtime::clear_borrower(&identity);
        // A signal that came after the last delivery check: the thread
        // delivers it on its way back in, or a new borrow does.
        if has_deliverable(&identity) {
            target.attention.store(1, Ordering::SeqCst);
            request(identity.handle);
        }
        IDLE.lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push((number, own.clone()));
    }
}
