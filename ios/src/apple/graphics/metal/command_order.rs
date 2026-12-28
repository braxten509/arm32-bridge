//! Runs a command buffer's commands in order, with the processor's steps between the chip's.
//!
//! Used by `super::commands` once a buffer is committed. Uses `super::backend`.
//!
//! Main parts, in order: `run_in_order`.

use super::backend::{backend, PresentRequest, RecordedCommand};

/// Runs a buffer's commands, stopping the chip's work around each step the processor does.
///
/// A buffer with such a step is only done once the chip has finished what follows the last one, since
/// apps read what the processor made as soon as the buffer completes.
pub(super) fn run_in_order(commands: &[RecordedCommand], presents: &[PresentRequest]) -> Result<(), String> {
    let mut first = 0;
    for (index, command) in commands.iter().enumerate() {
        let RecordedCommand::Processor(step) = command else {
            continue;
        };
        if index > first {
            backend().execute_commands(&commands[first..index], &[])?;
        }
        // The step reads what the commands before it made.
        backend().wait_mark(backend().completion_mark());
        (step.0)();
        first = index + 1;
    }
    if first < commands.len() || !presents.is_empty() {
        backend().execute_commands(&commands[first..], presents)?;
        // `first` is past 0 only when the processor did a step.
        if first > 0 {
            backend().wait_until_done();
        }
    }
    Ok(())
}
