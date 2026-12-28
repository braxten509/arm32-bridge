//! Blocking waits, which must not stop the 32-bit code of other threads.
//!
//! Used by `crate::apple::core_data::{operations, run_loop}`. Uses a door to the 32-bit translator.
//!
//! Main parts, in order: `waiting`.

/// Runs a blocking wait without holding the 32-bit guest lock in GIL mode (`ARM32_PARALLEL=0`).
pub fn waiting<R>(wait: impl FnOnce() -> R) -> R {
    let (mut wait, mut answer) = (Some(wait), None);
    crate::doors::base::wait_apart(&mut || answer = wait.take().map(|wait| wait()));
    answer.expect("the wait has run")
}
