//! Multi-layer `nw_framer` protocol stack orchestration for `nw_connection_t`.
//!
//! Used by `super::framer_pipeline` to instantiate one `OS_nw_framer` per custom framer in a
//! connection's stack (supporting arbitrary stacking and dynamic `prepend_application_protocol`),
//! cascade decoded messages, EOF, and metadata upward, and cascade framed output downward.
//!
//! Uses `super::{connections, framer, framer_io, protocols}`, `crate::apple::shared::counted`,
//! and `crate::apple_objects::runtime::Id`.
//!
//! Main parts, in order: capacity limits, `ReadyFramedMessage` and `FramerStack`, startup/async/
//! wakeup/EOF runners, inbound/outbound cascade methods, and per-layer query helpers.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Instant;

use super::connections::ConnectionInner;
use super::framer::{
    allocate_framer_instance, detach_and_clean_framer, framer_instances, invoke_start_handler, invoke_stop_handler,
    run_layer_async_blocks, run_layer_due_wakeup, FramerInstanceState,
};
use super::framer_io::{pump_layer_input, push_layer_input, run_layer_output};
use super::protocols::{ProtocolKind, RetainedFramerOption};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

const MAX_BUFFERED_INBOUND_MESSAGES: usize = 128;
const MAX_BUFFERED_INBOUND_BYTES: usize = 4 * 1024 * 1024;

/// One decoded message emitted by the topmost framer, ready for `nw_connection_receive*`.
pub(super) struct ReadyFramedMessage {
    pub(super) bytes: Vec<u8>,
    pub(super) offset: usize,
    pub(super) metadata: Vec<(ProtocolKind, Id)>,
    pub(super) is_complete: bool,
}

impl Drop for ReadyFramedMessage {
    fn drop(&mut self) {
        release_metadata_list(&mut self.metadata);
    }
}

struct FramerLayer {
    definition: Id,
    framer_id: Id,
    inherited_metadata: Vec<(ProtocolKind, Id)>,
    held_delivered: VecDeque<ReadyFramedMessage>,
    eof_received: bool,
    eof_forwarded: bool,
}

impl Drop for FramerLayer {
    fn drop(&mut self) {
        release_metadata_list(&mut self.inherited_metadata);
        if self.framer_id != 0 {
            detach_and_clean_framer(self.framer_id);
            counted::release(self.framer_id);
            self.framer_id = 0;
        }
    }
}

/// Ordered stack of active `OS_nw_framer` layers (`layers[0]` is closest to the application).
pub(super) struct FramerStack {
    inner: Arc<ConnectionInner>,
    parameters_id: Id,
    local_endpoint: Id,
    remote_endpoint: Id,
    queue: usize,
    layers: Vec<FramerLayer>,
    /// Index of the highest layer whose `start_handler` has been called (`layers.len()` initially).
    started_from: usize,
    all_ready: bool,
    pub(super) ready_messages: VecDeque<ReadyFramedMessage>,
    pub(super) eof_propagated: bool,
    pub(super) truncated_eof: bool,
}

impl Drop for FramerStack {
    fn drop(&mut self) {
        self.layers.clear();
        for object in [
            self.parameters_id,
            self.local_endpoint,
            self.remote_endpoint,
            self.queue,
        ] {
            if object != 0 {
                counted::release(object);
            }
        }
    }
}

impl FramerStack {
    /// Builds a framer stack from `specs` (ordered top-to-bottom); retains all shared handles.
    pub(super) fn new(
        inner: Arc<ConnectionInner>,
        specs: &[Arc<RetainedFramerOption>],
        parameters_id: Id,
        local_endpoint: Id,
        remote_endpoint: Id,
        queue: usize,
    ) -> Self {
        for object in [parameters_id, local_endpoint, remote_endpoint, queue] {
            if object != 0 {
                counted::retain(object);
            }
        }
        let mut stack = Self {
            inner,
            parameters_id,
            local_endpoint,
            remote_endpoint,
            queue,
            layers: Vec::with_capacity(specs.len()),
            started_from: 0,
            all_ready: specs.is_empty(),
            ready_messages: VecDeque::new(),
            eof_propagated: false,
            truncated_eof: false,
        };
        for spec in specs {
            if let Some(layer) = stack.create_layer(spec) {
                stack.layers.push(layer);
            }
        }
        stack.started_from = stack.layers.len();
        stack.all_ready = stack.layers.is_empty();
        stack
    }

    pub(super) fn is_all_ready(&self) -> bool {
        self.all_ready
    }

    /// Reports whether buffered inbound messages or bytes across the stack have hit the cap.
    pub(super) fn is_inbound_at_cap(&self) -> bool {
        let mut messages = self.ready_messages.len();
        let mut bytes: usize = self
            .ready_messages
            .iter()
            .map(|message| message.bytes.len().saturating_sub(message.offset))
            .sum();
        let table = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for layer in &self.layers {
            messages = messages.saturating_add(layer.held_delivered.len());
            for held in &layer.held_delivered {
                bytes = bytes.saturating_add(held.bytes.len().saturating_sub(held.offset));
            }
            if let Some(state) = table.get(&layer.framer_id) {
                messages = messages
                    .saturating_add(state.input_queue.len())
                    .saturating_add(state.delivered_messages.len());
                for chunk in &state.input_queue {
                    bytes = bytes.saturating_add(chunk.bytes.len());
                }
                if let Some(pending) = &state.pending_no_copy_input {
                    bytes = bytes.saturating_add(pending.accumulated.len());
                }
                for (payload, _, _) in &state.delivered_messages {
                    bytes = bytes.saturating_add(payload.len());
                }
            }
        }
        messages >= MAX_BUFFERED_INBOUND_MESSAGES || bytes >= MAX_BUFFERED_INBOUND_BYTES
    }

    /// Returns the first failure code reported by any framer in the stack, if any.
    pub(super) fn first_failure(&self) -> Option<i32> {
        let table = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.layers
            .iter()
            .find_map(|layer| table.get(&layer.framer_id).and_then(|state| state.failed_error))
    }

    /// Returns the earliest scheduled wakeup deadline across all started framers.
    pub(super) fn next_wakeup_deadline(&self) -> Option<Instant> {
        let table = framer_instances()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.layers
            .iter()
            .skip(self.started_from)
            .filter_map(|layer| table.get(&layer.framer_id).and_then(|state| state.wakeup_deadline))
            .min()
    }

    /// Starts framers bottom-to-top, flushing lower held messages as soon as each upper starts.
    pub(super) fn advance_startup(&mut self, wire_out: &mut Vec<Vec<u8>>) {
        while !self.all_ready {
            if self.first_failure().is_some() {
                return;
            }
            if self.started_from < self.layers.len() {
                let current = self.started_from;
                let prepended = take_prepended_protocols(self.layers[current].framer_id);
                if !prepended.is_empty() {
                    let mut inserted = Vec::with_capacity(prepended.len());
                    for spec in &prepended {
                        if let Some(layer) = self.create_layer(spec) {
                            inserted.push(layer);
                        }
                    }
                    let count = inserted.len();
                    for (offset, layer) in inserted.into_iter().enumerate() {
                        self.layers.insert(current + offset, layer);
                    }
                    self.started_from += count;
                }
                if !is_framer_ready(self.layers[self.started_from].framer_id) {
                    return;
                }
            }
            if self.started_from == 0 {
                self.all_ready = true;
                self.flush_held_delivered(0, wire_out);
                self.propagate_eof(wire_out);
                return;
            }
            self.started_from -= 1;
            let framer_id = self.layers[self.started_from].framer_id;
            let definition_id = self.layers[self.started_from].definition;
            invoke_start_handler(definition_id, framer_id);
            self.drain_layer_outputs(wire_out);
            if self.started_from + 1 < self.layers.len() {
                self.flush_held_delivered(self.started_from + 1, wire_out);
            }
            self.propagate_eof(wire_out);
        }
    }

    /// Runs queued `nw_framer_async` blocks and due `wakeup_handler` callbacks across all layers.
    pub(super) fn run_async_and_wakeups(&mut self, wire_out: &mut Vec<Vec<u8>>) {
        let now = Instant::now();
        let count = self.layers.len();
        for index in (self.started_from..count).rev() {
            if self.first_failure().is_some() {
                return;
            }
            let framer_id = self.layers[index].framer_id;
            run_layer_async_blocks(framer_id);
            run_layer_due_wakeup(framer_id, now);
            self.cascade_delivered_from(index, wire_out);
            self.drain_layer_outputs(wire_out);
        }
        self.propagate_eof(wire_out);
    }

    /// Feeds incoming bytes (or EOF) from the underlying transport up through all started framers.
    pub(super) fn feed_from_transport(
        &mut self,
        bytes: &[u8],
        message_complete: bool,
        is_eof: bool,
        wire_out: &mut Vec<Vec<u8>>,
    ) {
        if self.layers.is_empty() || self.started_from >= self.layers.len() {
            if is_eof {
                self.eof_propagated = true;
            }
            return;
        }
        let bottom = self.layers.len() - 1;
        if is_eof {
            self.layers[bottom].eof_received = true;
        }
        push_layer_input(self.layers[bottom].framer_id, bytes, message_complete, is_eof);
        self.cascade_input_upward(bottom, wire_out);
        self.propagate_eof(wire_out);
        self.drain_layer_outputs(wire_out);
    }

    /// Passes an application send down through every framer, returning wire chunks for this send.
    pub(super) fn frame_application_send(
        &mut self,
        payload: Vec<u8>,
        is_complete: bool,
        framer_messages: &[(Id, Id)],
        extra_wire_out: &mut Vec<Vec<u8>>,
    ) -> Vec<Vec<u8>> {
        if self.layers.is_empty() {
            return vec![payload];
        }
        let mut current = Some(payload);
        for index in 0..self.layers.len() {
            let Some(bytes) = current else {
                break;
            };
            let definition = self.layers[index].definition;
            let framer_id = self.layers[index].framer_id;
            let matching_message = framer_messages
                .iter()
                .find(|(def_id, _)| *def_id == definition)
                .map_or(0, |(_, message)| *message);
            current = run_layer_output(framer_id, definition, bytes, matching_message, is_complete);
            if self.first_failure().is_some() {
                return Vec::new();
            }
        }
        self.drain_layer_outputs(extra_wire_out);
        current.into_iter().collect()
    }

    /// Drains any output queued outside an app send (e.g. from start/input/wakeup/async/stop).
    pub(super) fn drain_layer_outputs(&mut self, wire_out: &mut Vec<Vec<u8>>) {
        let count = self.layers.len();
        for index in self.started_from..count {
            let pending = take_output_buffer(self.layers[index].framer_id);
            if pending.is_empty() {
                continue;
            }
            let mut current = Some(pending);
            for lower in (index + 1)..count {
                let Some(bytes) = current else {
                    break;
                };
                let lower_framer = self.layers[lower].framer_id;
                let lower_definition = self.layers[lower].definition;
                current = run_layer_output(lower_framer, lower_definition, bytes, 0, true);
                if self.first_failure().is_some() {
                    return;
                }
            }
            if let Some(bytes) = current {
                wire_out.push(bytes);
            }
        }
    }

    /// Propagates per-layer EOF upward once each layer drains or exhausts unparseable trailing bytes.
    pub(super) fn propagate_eof(&mut self, wire_out: &mut Vec<Vec<u8>>) {
        if self.layers.is_empty() || self.started_from >= self.layers.len() {
            return;
        }
        let mut index = self.layers.len() - 1;
        loop {
            if self.first_failure().is_some() {
                return;
            }
            if self.layers[index].eof_received && !self.layers[index].eof_forwarded {
                pump_layer_input(self.layers[index].framer_id);
                self.cascade_delivered_from(index, wire_out);
                self.drain_layer_outputs(wire_out);
                let (finished, truncated) = layer_eof_status(self.layers[index].framer_id);
                if truncated {
                    self.truncated_eof = true;
                }
                if !finished || !self.layers[index].held_delivered.is_empty() {
                    break;
                }
                if index > self.started_from {
                    self.layers[index].eof_forwarded = true;
                    self.layers[index - 1].eof_received = true;
                    push_layer_input(self.layers[index - 1].framer_id, &[], false, true);
                } else if index == 0 && self.all_ready {
                    self.layers[0].eof_forwarded = true;
                    self.eof_propagated = true;
                }
            }
            if index == self.started_from {
                break;
            }
            index -= 1;
        }
    }

    /// Runs `stop_handler` top-to-bottom on graceful cancellation and drains any goodbye output.
    pub(super) fn stop_all(&mut self, wire_out: &mut Vec<Vec<u8>>) {
        let count = self.layers.len();
        for index in self.started_from..count {
            invoke_stop_handler(self.layers[index].framer_id);
            self.drain_layer_outputs(wire_out);
        }
    }

    /// Runs `cleanup_handler` and detaches every framer in the stack.
    pub(super) fn cleanup_all(&mut self) {
        for layer in &self.layers {
            detach_and_clean_framer(layer.framer_id);
        }
    }

    fn create_layer(&self, spec: &Arc<RetainedFramerOption>) -> Option<FramerLayer> {
        for object in [
            spec.definition,
            spec.options,
            self.parameters_id,
            self.local_endpoint,
            self.remote_endpoint,
            self.queue,
        ] {
            if object != 0 {
                counted::retain(object);
            }
        }
        let framer_id = allocate_framer_instance(FramerInstanceState {
            definition: spec.definition,
            options: spec.options,
            parameters: self.parameters_id,
            local_endpoint: self.local_endpoint,
            remote_endpoint: self.remote_endpoint,
            queue: self.queue,
            connection: Some(self.inner.clone()),
            ready: false,
            failed_error: None,
            passthrough_input: false,
            passthrough_output: false,
            input_queue: VecDeque::new(),
            input_eof: false,
            eof_notified: false,
            eof_exhausted: false,
            truncated_eof: false,
            min_input_bytes_needed: 0,
            pending_no_copy_input: None,
            output_buffer: Vec::new(),
            wrote_output_this_call: false,
            pending_output_message: Vec::new(),
            pending_output_is_complete: false,
            delivered_messages: VecDeque::new(),
            prepended_protocols: Vec::new(),
            wakeup_deadline: None,
            pending_async_blocks: VecDeque::new(),
            input_handler: 0,
            output_handler: 0,
            wakeup_handler: 0,
            stop_handler: 0,
            cleanup_handler: 0,
            stopped: false,
            cleaned_up: false,
        });
        (framer_id != 0).then_some(FramerLayer {
            definition: spec.definition,
            framer_id,
            inherited_metadata: Vec::new(),
            held_delivered: VecDeque::new(),
            eof_received: false,
            eof_forwarded: false,
        })
    }

    fn cascade_input_upward(&mut self, start_index: usize, wire_out: &mut Vec<Vec<u8>>) {
        let mut index = start_index;
        loop {
            if self.first_failure().is_some() {
                return;
            }
            pump_layer_input(self.layers[index].framer_id);
            self.cascade_delivered_from(index, wire_out);
            if index == self.started_from {
                break;
            }
            index -= 1;
        }
    }

    fn cascade_delivered_from(&mut self, index: usize, wire_out: &mut Vec<Vec<u8>>) {
        let delivered = take_delivered_inputs(self.layers[index].framer_id);
        if delivered.is_empty() {
            return;
        }
        let definition = self.layers[index].definition;
        let inherited = retain_metadata_list(&self.layers[index].inherited_metadata);
        if layer_input_drained(self.layers[index].framer_id) {
            release_metadata_list(&mut self.layers[index].inherited_metadata);
        }
        for (bytes, message_id, is_complete) in delivered {
            let mut combined = Vec::with_capacity(inherited.len() + 1);
            if message_id != 0 {
                combined.push((ProtocolKind::Framer(definition), message_id));
            }
            combined.extend(retain_metadata_list(&inherited));
            self.layers[index].held_delivered.push_back(ReadyFramedMessage {
                bytes,
                offset: 0,
                metadata: combined,
                is_complete,
            });
        }
        let mut owned_inherited = inherited;
        release_metadata_list(&mut owned_inherited);
        self.flush_held_delivered(index, wire_out);
    }

    fn flush_held_delivered(&mut self, index: usize, wire_out: &mut Vec<Vec<u8>>) {
        while let Some(mut item) = self.layers[index].held_delivered.pop_front() {
            if index == 0 && self.all_ready {
                self.ready_messages.push_back(item);
            } else if index > self.started_from {
                let metadata = std::mem::take(&mut item.metadata);
                let bytes = std::mem::take(&mut item.bytes);
                let is_complete = item.is_complete;
                release_metadata_list(&mut self.layers[index - 1].inherited_metadata);
                self.layers[index - 1].inherited_metadata = metadata;
                push_layer_input(self.layers[index - 1].framer_id, &bytes, is_complete, false);
                self.cascade_input_upward(index - 1, wire_out);
                self.drain_layer_outputs(wire_out);
            } else {
                self.layers[index].held_delivered.push_front(item);
                break;
            }
        }
    }
}

fn is_framer_ready(framer_id: Id) -> bool {
    framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&framer_id)
        .is_some_and(|state| state.ready)
}

fn take_prepended_protocols(framer_id: Id) -> Vec<Arc<RetainedFramerOption>> {
    framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&framer_id)
        .map(|state| std::mem::take(&mut state.prepended_protocols))
        .unwrap_or_default()
}

fn take_delivered_inputs(framer_id: Id) -> Vec<(Vec<u8>, Id, bool)> {
    framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&framer_id)
        .map(|state| state.delivered_messages.drain(..).collect())
        .unwrap_or_default()
}

fn take_output_buffer(framer_id: Id) -> Vec<u8> {
    framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&framer_id)
        .map(|state| std::mem::take(&mut state.output_buffer))
        .unwrap_or_default()
}

fn layer_input_drained(framer_id: Id) -> bool {
    framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&framer_id)
        .is_none_or(|state| state.input_queue.is_empty() && state.pending_no_copy_input.is_none())
}

fn layer_eof_status(framer_id: Id) -> (bool, bool) {
    framer_instances()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&framer_id)
        .map_or((true, false), |state| {
            let drained = state.input_queue.is_empty() && state.pending_no_copy_input.is_none();
            let finished = state.input_eof && (drained || state.eof_exhausted);
            (finished, state.truncated_eof)
        })
}

fn retain_metadata_list(list: &[(ProtocolKind, Id)]) -> Vec<(ProtocolKind, Id)> {
    list.iter()
        .map(|&(kind, metadata_id)| {
            if metadata_id != 0 {
                counted::retain(metadata_id);
            }
            (kind, metadata_id)
        })
        .collect()
}

fn release_metadata_list(list: &mut Vec<(ProtocolKind, Id)>) {
    for (_, metadata_id) in list.drain(..) {
        if metadata_id != 0 {
            counted::release(metadata_id);
        }
    }
}
