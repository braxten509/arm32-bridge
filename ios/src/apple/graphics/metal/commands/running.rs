//! How a committed command buffer runs: in pieces cut where it signals or waits for an event.
//!
//! Used by `super` (commit), and through it `super::super::newer::waiting`, which runs the pieces in
//! their queue's order. Uses `super::super::{command_order, events, handlers}`.
//!
//! Metal keeps events in the order of the encoders: what comes before a signal is done before it, and
//! only what comes after a wait is held back. So two buffers that each signal one event and then wait
//! for the other's both go on. Each piece is handed over before its signals are raised.
//!
//! Main parts, in order: `Boundary` and `Piece`, `cut`, `scheduled`, `run_committed`.

use std::collections::VecDeque;

use super::super::backend::{backend, PresentRequest, RecordedCommand};
use super::super::buffers::{sync_buffer_from_gpu, sync_buffers_to_gpu};
use super::super::command_order::{run_in_order, PresentOutcome};
use super::super::constants::{COMMAND_STATUS_COMPLETED, COMMAND_STATUS_ERROR, COMMAND_STATUS_SCHEDULED};
use super::super::handlers::{self, When};
use super::super::metal_layer::{drawable_mark_presented, mark_drawables_finishing};
use super::super::{events, layer_frames, linear_textures, newer::waiting, surface_textures};
use super::{command_buffers, execution_error, nanoseconds_now, ChipPicture};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// Events and the values they are to take or to have.
pub(in crate::apple::graphics::metal) type Values = Vec<(Id, u64)>;

/// A place in a command buffer where it signals or waits for an event.
pub(super) struct Boundary {
    /// Commands recorded before it.
    pub(super) at: usize,
    /// Held until the buffer is committed, or for a signal until it is raised.
    pub(super) event: Id,
    pub(super) value: u64,
    pub(super) waits: bool,
}

/// Commands that run together, and what they raise once handed over.
pub(super) struct Piece {
    commands: Vec<RecordedCommand>,
    pub(super) signals: Values,
}

/// Cuts the commands at the events. Returns the pieces and, for each, what it waits for.
pub(super) fn cut(mut commands: Vec<RecordedCommand>, boundaries: Vec<Boundary>) -> (VecDeque<Piece>, Vec<Values>) {
    let total = commands.len();
    // Where each piece ends, what it waits for and what it signals.
    let mut cuts: Vec<(usize, Values, Values)> = Vec::new();
    let (mut waits, mut signals) = (Values::new(), Values::new());
    let (mut start, mut signal_at) = (0, 0);
    for boundary in boundaries {
        // A piece ends where it signals: what comes later belongs to the next.
        if !signals.is_empty() && (boundary.waits || boundary.at != signal_at) {
            cuts.push((signal_at, std::mem::take(&mut waits), std::mem::take(&mut signals)));
            start = signal_at;
        }
        if boundary.waits {
            // What was recorded before the wait does not wait.
            if boundary.at > start {
                cuts.push((boundary.at, std::mem::take(&mut waits), Values::new()));
                start = boundary.at;
            }
            waits.push((boundary.event, boundary.value));
        } else {
            signals.push((boundary.event, boundary.value));
            signal_at = boundary.at;
        }
    }
    if !signals.is_empty() {
        cuts.push((signal_at, std::mem::take(&mut waits), std::mem::take(&mut signals)));
        start = signal_at;
    }
    if total > start || !waits.is_empty() || cuts.is_empty() {
        cuts.push((total, waits, Values::new()));
    }
    let mut pieces = VecDeque::new();
    let mut awaited = Vec::new();
    let mut taken = 0;
    for (end, waits, signals) in cuts {
        let rest = commands.split_off((end - taken).min(commands.len()));
        pieces.push_back(Piece {
            commands: std::mem::replace(&mut commands, rest),
            signals,
        });
        awaited.push(waits);
        taken = end;
    }
    (pieces, awaited)
}

/// Marks a buffer scheduled and has its handlers told, once.
pub(super) fn scheduled(this: Id) {
    let blocks = {
        let mut guard = command_buffers()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = guard.get_mut(&this) else { return };
        if state.status >= COMMAND_STATUS_SCHEDULED {
            return;
        }
        state.status = COMMAND_STATUS_SCHEDULED;
        std::mem::take(&mut state.scheduled_handlers)
    };
    handlers::call_later(this, blocks, Vec::new(), When::Scheduled);
    waiting::finished();
}

/// One piece taken up to run, with what of the buffer it needs.
struct Turn {
    piece: Piece,
    last: bool,
    /// An earlier piece failed, so nothing more is drawn.
    failed: bool,
    started: u64,
    sync_in: Vec<Id>,
    sync_out: Vec<Id>,
    presents: Vec<PresentRequest>,
    drawables: Vec<Id>,
    resources: Vec<Id>,
    pictures: Vec<ChipPicture>,
    after: Vec<super::AfterRun>,
}

fn take_turn(this: Id) -> Option<Turn> {
    let mut guard = command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = guard.get_mut(&this)?;
    let piece = state.pieces.pop_front()?;
    let last = state.pieces.is_empty();
    if state.times.0 == 0 {
        state.times.0 = nanoseconds_now();
    }
    let mut turn = Turn {
        piece,
        last,
        failed: state.failure.is_some(),
        started: state.times.0,
        sync_in: state.sync_in_buffers.clone(),
        sync_out: state.sync_out_buffers.clone(),
        presents: Vec::new(),
        drawables: Vec::new(),
        resources: Vec::new(),
        pictures: Vec::new(),
        after: Vec::new(),
    };
    if last {
        turn.presents = std::mem::take(&mut state.presents);
        turn.drawables = std::mem::take(&mut state.presented_drawables);
        turn.resources = std::mem::take(&mut state.resources).into_iter().collect();
        turn.pictures = std::mem::take(&mut state.pictures);
        turn.after = std::mem::take(&mut state.after_run);
    }
    Some(turn)
}

/// Runs the next piece of a committed buffer; `waiting.rs` calls this once its events have come.
pub(in crate::apple::graphics::metal) fn run_committed(this: Id) {
    let Some(turn) = take_turn(this) else { return };
    // The chip reads what the processor wrote up to here; a buffer the chip writes is read back
    // whole, so it needs the processor's bytes first too.
    let written_only = turn.sync_out.iter().filter(|&id| !turn.sync_in.contains(id));
    sync_buffers_to_gpu(turn.sync_in.iter().chain(written_only).copied());
    linear_textures::follow();
    surface_textures::follow();
    if turn.last && !turn.failed {
        // Nothing can hold these presents back any more, unless one is composited and waits for a
        // `CATransaction`.
        let shown_now = turn.drawables.iter().zip(&turn.presents);
        mark_drawables_finishing(
            shown_now
                .filter(|(_, request)| {
                    request.transaction_id.is_none() || !layer_frames::should_composite(request.layer)
                })
                .map(|(&drawable, _)| drawable),
        );
    }
    let (result, presented_outcomes) = if turn.failed {
        (Ok(()), Vec::new())
    } else {
        match run_in_order(&turn.piece.commands, &turn.presents, &turn.drawables) {
            Ok(outcomes) => (Ok(()), outcomes),
            Err(message) => (Err(message), Vec::new()),
        }
    };
    // The chip may still be working: whatever tells the game so waits for this mark.
    let mark = backend().completion_mark();
    if !turn.after.is_empty() {
        backend().wait_mark(mark);
    }
    // What the chip wrote is the processor's once it is told, by a signal or by completion.
    for &buffer in &turn.sync_out {
        sync_buffer_from_gpu(buffer);
    }
    linear_textures::write_back();
    surface_textures::note_gpu_writes(&turn.piece.commands);
    if !turn.last {
        if let Some(state) = command_buffers()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_mut(&this)
        {
            state.mark = mark;
            if let Err(message) = result {
                state.failure.get_or_insert(message);
            }
        }
        scheduled(this);
        for (event, value) in turn.piece.signals {
            events::raise(event, value, mark);
        }
        return;
    }
    finish(this, turn, result, presented_outcomes, mark);
}

fn finish(this: Id, turn: Turn, result: Result<(), String>, presented_outcomes: Vec<PresentOutcome>, mark: u64) {
    scheduled(this);
    let ended = nanoseconds_now().max(turn.started + 1);
    drop(turn.pictures);
    turn.after.into_iter().for_each(|work| work(turn.started, ended));
    for (index, &drawable) in turn.drawables.iter().enumerate() {
        let outcome = if result.is_ok() {
            presented_outcomes
                .get(index)
                .copied()
                .unwrap_or(PresentOutcome::Dropped)
        } else {
            PresentOutcome::Dropped
        };
        match outcome {
            PresentOutcome::Shown => drawable_mark_presented(drawable, true),
            PresentOutcome::Dropped => drawable_mark_presented(drawable, false),
            PresentOutcome::Deferred => {}
        }
    }
    let earlier = command_buffers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
        .and_then(|state| state.failure.take());
    // Built before locking: making an `NSError` sends messages.
    let (status, error) = match earlier.or(result.err()) {
        None => (COMMAND_STATUS_COMPLETED, 0),
        Some(message) => {
            crate::log!("Metal: command buffer execution failed: {message}");
            let error = execution_error(this, &message);
            (COMMAND_STATUS_ERROR, counted::retain(error))
        }
    };
    let completed = {
        let mut guard = command_buffers()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = guard.get_mut(&this) else { return };
        state.status = status;
        state.error = error;
        state.times = (turn.started, ended);
        state.mark = mark;
        std::mem::take(&mut state.completed_handlers)
    };
    for (event, value) in turn.piece.signals {
        events::raise(event, value, mark);
    }
    turn.drawables.into_iter().for_each(counted::release);
    handlers::call_later(this, completed, turn.resources, When::Completed(mark));
}
