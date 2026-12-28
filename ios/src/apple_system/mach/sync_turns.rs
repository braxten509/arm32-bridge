//! How a thread waiting in `dispatch_sync` runs its own block when the queue reaches it.
//!
//! As on an iPhone, the block runs on the thread that asked: `isMainThread`, thread-local values and
//! the queues it already holds stay true inside. Only the main queue runs blocks of others itself.
//! Used by `super::queues`. Uses only the test hook in `crate::apple::shared::test_gate`.
//!
//! Main parts, in order: the stages of a turn and `Turn` with the queue's side, then the caller's side.

use std::sync::{Condvar, Mutex};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// The block waits in the queue.
    Queued,
    /// The queue reached the block and stands still until the caller has run it.
    Called,
    /// The block ran.
    Finished,
}

/// What a waiting caller and the queue tell each other about one block.
pub(super) struct Turn {
    stage: Mutex<Stage>,
    changed: Condvar,
}

impl Turn {
    pub(super) fn new() -> Self {
        Turn {
            stage: Mutex::new(Stage::Queued),
            changed: Condvar::new(),
        }
    }

    /// The queue's side: lets the caller run the block and returns once it has.
    pub(super) fn call(&self) {
        self.enter(Stage::Called);
        self.wait_while(|stage| stage != Stage::Finished);
    }

    /// Says that the block ran.
    pub(super) fn finish(&self) {
        self.enter(Stage::Finished);
    }

    /// The caller's side: waits, and runs `work` here unless the main queue ran the block itself.
    pub(super) fn wait(&self, work: impl FnOnce()) {
        #[cfg(feature = "own_tests")]
        crate::apple::shared::test_gate::about_to_block();
        if self.wait_while(|stage| stage == Stage::Queued) == Stage::Called {
            work();
            self.finish();
        }
    }

    fn enter(&self, stage: Stage) {
        *self.stage.lock().unwrap() = stage;
        self.changed.notify_all();
    }

    fn wait_while(&self, still: impl Fn(Stage) -> bool) -> Stage {
        let mut stage = self.stage.lock().unwrap();
        while still(*stage) {
            stage = self.changed.wait(stage).unwrap();
        }
        *stage
    }
}
