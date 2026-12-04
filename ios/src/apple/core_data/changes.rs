//! Change counter and dirty-object tracker for phone-screen picture rebuilds.
//!
//! Used by `crate::apple::shared::properties`, `super::run_loop`, and `crate::fw::{layers,
//! uikit, graphics, pictures}` whenever a view or layer mutation alters what `pictures::tick`
//! draws (roughly Apple's `CA::Layer::mark`). Uses `super::run_loop` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: dirty-limit constant and global/test state, `Changes` and `Dirty` types,
//! public marking and query functions, private cross-thread wake helper, and unit tests.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use crate::apple_objects::runtime::Id;

const MOST_DIRTY: usize = 8192;

/// Global change counter and dirty-object set for the running app.
static CHANGES: Changes = Changes::new();

/// Marks made on non-main threads so the main loop avoids sleeping past cross-thread updates.
static ELSEWHERE: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
thread_local! {
    /// Per-thread change counter for tests so parallel tests do not disturb each other's skip checks.
    static LOCAL: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Per-thread dirty-object set for tests.
    static DIRTY: std::cell::RefCell<Dirty> = const {
        std::cell::RefCell::new(Dirty {
            objects: Vec::new(),
            overflowed: false,
        })
    };
}

/// The change counter and the dirty-object set paired with it.
struct Changes {
    generation: AtomicU64,
    dirty: Mutex<Dirty>,
}

impl Changes {
    const fn new() -> Changes {
        Changes {
            generation: AtomicU64::new(0),
            dirty: Mutex::new(Dirty {
                objects: Vec::new(),
                overflowed: false,
            }),
        }
    }

    /// Marks `object` dirty and increments the counter under one lock (`between` is a test hook).
    ///
    /// Keeping both under the lock ensures any commit that reads this counter bump waits for the
    /// lock before taking the dirty set, so it can never observe the new generation without `object`.
    fn mark(&self, object: Id, between: impl FnOnce()) {
        let mut dirty = self.dirty.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        self.generation.fetch_add(1, Ordering::Relaxed);
        between();
        dirty.push(object);
    }

    fn take(&self) -> Option<Vec<Id>> {
        self.dirty
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
    }
}

/// Objects marked since the last commit; past `MOST_DIRTY` marks, the whole tree rebuilds.
struct Dirty {
    objects: Vec<Id>,
    overflowed: bool,
}

impl Dirty {
    fn push(&mut self, object: Id) {
        if self.objects.len() < MOST_DIRTY {
            self.objects.push(object);
        } else {
            self.overflowed = true;
        }
    }

    fn take(&mut self) -> Option<Vec<Id>> {
        let objects = std::mem::take(&mut self.objects);
        (!std::mem::replace(&mut self.overflowed, false)).then_some(objects)
    }
}

/// Marks `object` as changed so `pictures` can rebuild its subtree on the next commit.
pub fn changed(object: Id) {
    #[cfg(test)]
    {
        CHANGES.generation.fetch_add(1, Ordering::Relaxed);
        LOCAL.with(|counter| counter.set(counter.get() + 1));
        DIRTY.with(|dirty_set| dirty_set.borrow_mut().push(object));
    }
    #[cfg(not(test))]
    {
        CHANGES.mark(object, || {});
        wake_if_elsewhere();
    }
}

/// Returns how many marks non-main threads have recorded so the main loop skips sleeping.
pub fn elsewhere() -> u64 {
    ELSEWHERE.load(Ordering::Relaxed)
}

/// Bumps the counter without marking a specific object (for scroll steps, GL frames, or image loads).
pub fn touch() {
    CHANGES.generation.fetch_add(1, Ordering::Relaxed);
    #[cfg(test)]
    {
        LOCAL.with(|counter| counter.set(counter.get() + 1));
    }
    #[cfg(not(test))]
    wake_if_elsewhere();
}

/// Returns the global change counter across all threads.
pub fn generation() -> u64 {
    CHANGES.generation.load(Ordering::Relaxed)
}

/// Returns the generation counter used to skip unchanged commits (thread-local in unit tests).
pub fn commit_generation() -> u64 {
    #[cfg(test)]
    {
        LOCAL.with(|counter| counter.get())
    }
    #[cfg(not(test))]
    {
        CHANGES.generation.load(Ordering::Relaxed)
    }
}

/// Takes the objects marked since the last commit (`None` if overflowed and everything is dirty).
pub fn take_dirty() -> Option<Vec<Id>> {
    #[cfg(test)]
    {
        DIRTY.with(|dirty_set| dirty_set.borrow_mut().take())
    }
    #[cfg(not(test))]
    {
        CHANGES.take()
    }
}

/// Copies up to `most` pending dirty object IDs without clearing them (for diagnostic logging).
pub fn peek_dirty(most: usize) -> Vec<Id> {
    #[cfg(test)]
    {
        DIRTY.with(|dirty_set| dirty_set.borrow().objects.iter().take(most).copied().collect())
    }
    #[cfg(not(test))]
    {
        CHANGES
            .dirty
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .objects
            .iter()
            .take(most)
            .copied()
            .collect()
    }
}

/// Wakes the main run loop when a change happens on another thread (such as background decoding).
#[cfg(not(test))]
fn wake_if_elsewhere() {
    if !super::run_loop::is_main_thread() {
        ELSEWHERE.fetch_add(1, Ordering::Relaxed);
        super::run_loop::wake_main();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    /// A commit reads the counter and then takes the dirty set.
    ///
    /// Any cross-thread mark whose counter increment was observed must already be in the taken set,
    /// or the commit would reuse a stale node and later ticks would skip it.
    #[test]
    fn counted_mark_is_in_the_set_the_commit_takes() {
        let changes = &Changes::new();
        let (bumped, on_bump) = mpsc::channel();
        let (took, on_take) = mpsc::channel();
        let taken = std::thread::scope(|scope| {
            scope.spawn(move || {
                changes.mark(0x10, || {
                    bumped.send(()).unwrap();
                    // Paused until the commit has taken the set (or briefly while the take waits).
                    let _ = on_take.recv_timeout(Duration::from_millis(300));
                })
            });
            on_bump.recv().unwrap();
            let generation = changes.generation.load(Ordering::Relaxed);
            let taken = changes.take();
            took.send(()).ok();
            (generation, taken)
        });
        assert_eq!(taken, (1, Some(vec![0x10])));
    }
}
