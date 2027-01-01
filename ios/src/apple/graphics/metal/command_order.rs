//! Runs a command buffer's commands in order, with the processor's steps between the chip's.
//!
//! Used by `super::commands` once a buffer is committed. Uses `super::{backend, layer_frames,
//! metal_layer}`.
//!
//! Main parts, in order: `PresentOutcome` and `run_in_order`.

use super::backend::{backend, PresentRequest, RecordedCommand};
use super::layer_frames::{self, CompositePresent};
use crate::apple_objects::runtime::Id;

/// Completion state for one presented drawable after `run_in_order`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PresentOutcome {
    Shown,
    Dropped,
    /// Deferred to an open `CATransaction`; completion will fire upon publication.
    Deferred,
}

/// Runs a buffer's commands, stopping the chip's work around each step the processor does.
///
/// A buffer with such a step is only done once the chip has finished what follows the last one, since
/// apps read what the processor made as soon as the buffer completes. Returns one outcome per
/// request in `presents`.
pub(super) fn run_in_order(
    commands: &[RecordedCommand],
    presents: &[PresentRequest],
    drawables: &[Id],
) -> Result<Vec<PresentOutcome>, String> {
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
    let mut outcomes = Vec::new();
    if first < commands.len() || !presents.is_empty() {
        let has_composited = presents
            .iter()
            .any(|request| layer_frames::should_composite(request.layer));
        if has_composited {
            let mut direct = Vec::new();
            let mut direct_indices = Vec::new();
            let mut composited = Vec::new();
            for (index, &request) in presents.iter().enumerate() {
                if layer_frames::should_composite(request.layer) {
                    composited.push((index, request));
                } else {
                    direct_indices.push(index);
                    direct.push(request);
                }
            }
            let direct_shown = backend().execute_commands(&commands[first..], &direct)?;
            outcomes = vec![PresentOutcome::Dropped; presents.len()];
            for (index, was_shown) in direct_indices.into_iter().zip(direct_shown) {
                outcomes[index] = if was_shown {
                    PresentOutcome::Shown
                } else {
                    PresentOutcome::Dropped
                };
            }
            for (index, request) in composited {
                let drawable = drawables.get(index).copied().unwrap_or(0);
                outcomes[index] = match layer_frames::present_composited_metal(&request, drawable) {
                    CompositePresent::Done(true) => PresentOutcome::Shown,
                    CompositePresent::Done(false) => PresentOutcome::Dropped,
                    CompositePresent::Deferred => PresentOutcome::Deferred,
                };
            }
        } else {
            outcomes = backend()
                .execute_commands(&commands[first..], presents)?
                .into_iter()
                .map(|shown| {
                    if shown {
                        PresentOutcome::Shown
                    } else {
                        PresentOutcome::Dropped
                    }
                })
                .collect();
        }
        // `first` is past 0 only when the processor did a step.
        if first > 0 {
            backend().wait_until_done();
        }
    }
    Ok(outcomes)
}
