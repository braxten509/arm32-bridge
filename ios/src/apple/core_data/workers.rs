//! Persistent worker thread pool for parallel picture drawing and texture unpacking.
//!
//! Used by `crate::apple::graphics::drawing::{text, render}` so wide pixel rows run across CPU cores without
//! paying per-frame thread spawn overhead. Uses only the Rust standard library (`std::sync`,
//! `std::thread`, and `std::time`).
//!
//! Main parts, in order: pool constants and thread-local state, `Pool` and `Pieces` work-stealing
//! types, public `cores` and `split` functions, private `pool` initializer, and unit tests.

use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

const MAX_POOL_THREADS: usize = 8;

/// Runs per core a `split` call is divided into for work stealing.
const PIECES_PER_PART: usize = 4;

thread_local! {
    /// Whether this thread belongs to the worker pool (nested splits run inline).
    static IN_POOL: Cell<bool> = const { Cell::new(false) };
    /// How long this thread has waited for the pool's parts after doing its own (`IOS_DRAW_LOG`).
    pub static WAITED: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

type Job = Box<dyn FnOnce() + Send + 'static>;

struct Pool {
    jobs: Mutex<mpsc::Sender<Job>>,
    threads: usize,
}

/// One `split` call's slice pieces, claimed in turn by whichever thread is free.
struct Pieces {
    /// Each piece's first item address and element count.
    list: Vec<(usize, usize)>,
    /// Index of the next unclaimed piece.
    next: AtomicUsize,
    /// Count of finished pieces and whether any piece panicked.
    done: Mutex<(usize, bool)>,
    all_done: Condvar,
}

impl Pieces {
    /// Takes and runs pieces until none remain.
    ///
    /// Safety: `work` must point to the active closure for items of type `T`. It is only
    /// dereferenced after claiming a piece, and `split` waits until every piece finishes, so a
    /// worker that wakes late sees no remaining pieces and never touches `work`.
    unsafe fn work_on<'work, T>(&self, work: *const (dyn Fn(&mut [T]) + Sync + 'work)) {
        loop {
            let index = self.next.fetch_add(1, Ordering::Relaxed);
            let Some(&(start, length)) = self.list.get(index) else {
                return;
            };
            let work = unsafe { &*work };
            let piece = unsafe { std::slice::from_raw_parts_mut(start as *mut T, length) };
            let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(piece))).is_err();
            let mut done = self.done.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            done.0 += 1;
            done.1 |= panicked;
            if done.0 == self.list.len() {
                self.all_done.notify_all();
            }
        }
    }
}

/// Returns the number of cores [`split`] can use (worker threads plus the caller).
pub fn cores() -> usize {
    pool().threads + 1
}

/// Runs `work` across chunks of `items` on up to `parts` cores and waits for completion.
///
/// The runs are small and claimed dynamically so slower or late-waking cores take fewer chunks,
/// and the calling thread only waits for runs already in progress.
pub fn split<T: Send>(items: &mut [T], parts: usize, work: &(dyn Fn(&mut [T]) + Sync)) {
    let parts = parts.min(cores()).min(items.len()).max(1);
    if parts == 1 || IN_POOL.with(|flag| flag.get()) {
        work(items);
        return;
    }
    let per_piece = items.len().div_ceil(parts * PIECES_PER_PART);
    let list = items
        .chunks_mut(per_piece)
        .map(|chunk| (chunk.as_mut_ptr() as usize, chunk.len()))
        .collect();
    let pieces = Arc::new(Pieces {
        list,
        next: AtomicUsize::new(0),
        done: Mutex::new((0, false)),
        all_done: Condvar::new(),
    });
    {
        let jobs = pool().jobs.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let work_address = work as *const (dyn Fn(&mut [T]) + Sync);
        // Safety: a job only turns `work` back into a reference after claiming a piece, and this
        // call waits below until every piece is finished.
        let [data, vtable]: [usize; 2] =
            unsafe { std::mem::transmute::<*const (dyn Fn(&mut [T]) + Sync), [usize; 2]>(work_address) };
        for _ in 1..parts {
            let pieces = pieces.clone();
            let job: Box<dyn FnOnce() + Send> = Box::new(move || {
                let work =
                    unsafe { std::mem::transmute::<[usize; 2], *const (dyn Fn(&mut [T]) + Sync)>([data, vtable]) };
                unsafe { pieces.work_on(work) };
            });
            let job: Job = unsafe { std::mem::transmute::<Box<dyn FnOnce() + Send + '_>, Job>(job) };
            if let Err(mpsc::SendError(job)) = jobs.send(job) {
                job();
            }
        }
    }
    unsafe { pieces.work_on(work as *const (dyn Fn(&mut [T]) + Sync + '_)) };
    let began = Instant::now();
    let mut done = pieces.done.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    while done.0 < pieces.list.len() {
        done = pieces
            .all_done
            .wait(done)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
    WAITED.with(|waited| waited.set(waited.get() + began.elapsed()));
    if done.1 {
        panic!("a drawing part failed");
    }
}

fn pool() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    POOL.get_or_init(|| {
        let threads = std::thread::available_parallelism()
            .map_or(1, |count| count.get())
            .min(MAX_POOL_THREADS)
            .saturating_sub(1);
        let (send, receive) = mpsc::channel::<Job>();
        let receive = Arc::new(Mutex::new(receive));
        for i in 0..threads {
            let receive = receive.clone();
            let _ = std::thread::Builder::new()
                .name(format!("ios-draw-{i}"))
                .spawn(move || {
                    IN_POOL.with(|flag| flag.set(true));
                    loop {
                        let job = receive.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).recv();
                        match job {
                            Ok(job) => job(),
                            Err(_) => return,
                        }
                    }
                });
        }
        Pool {
            jobs: Mutex::new(send),
            threads,
        }
    })
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;
    use crate::apple::shared::test_gate::Gate;

    /// When pool cores are slower or wake late, the calling thread takes more than an equal share.
    #[own_test]
    fn the_caller_takes_up_the_work_of_slow_cores() {
        let mut items: Vec<u32> = (0..64).collect();
        let mine = AtomicUsize::new(0);
        let (taken, most_done) = (Gate::new(), Gate::new());
        let slow_cores = cores().min(8) - 1;
        split(&mut items, 8, &|part| {
            if IN_POOL.with(|flag| flag.get()) {
                // A slow core: it holds its piece until the caller has done more than half.
                taken.open();
                most_done.wait();
            } else {
                // Every slow core has its piece before the caller goes on to the next.
                taken.wait_for_opens(slow_cores);
                if mine.fetch_add(part.len(), Ordering::Relaxed) + part.len() > 32 {
                    most_done.open();
                }
            }
            part.iter_mut().for_each(|x| *x += 1);
        });
        assert!(items.iter().enumerate().all(|(i, &x)| x == i as u32 + 1));
        let mine = mine.into_inner();
        assert!(mine > 32, "the caller did {mine} of 64");
    }

    #[own_test]
    fn every_item_is_worked_once_and_no_thread_is_started_per_call() {
        let mut items: Vec<u32> = (0..1000).collect();
        split(&mut items, 8, &|part| part.iter_mut().for_each(|x| *x += 1));
        assert!(items.iter().enumerate().all(|(i, &x)| x == i as u32 + 1));
        // The pool's threads stay the same from call to call.
        let names = Mutex::new(std::collections::HashSet::new());
        for _ in 0..50 {
            split(&mut items, 8, &|part| {
                names.lock().unwrap().insert(std::thread::current().id());
                part.iter_mut().for_each(|x| *x += 1);
            });
        }
        assert!(names.into_inner().unwrap().len() <= cores());
        assert!(items.iter().enumerate().all(|(i, &x)| x == i as u32 + 51));
    }
}
