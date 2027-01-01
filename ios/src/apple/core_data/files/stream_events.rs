//! State storage, file seek helper, and deferred `NSStreamDelegate` event posting for `NSStream`.
//!
//! Used by `super::streams` so `streams.rs` stays concise while scheduled streams deliver
//! standard `stream:handleEvent:` notifications (`OpenCompleted`, `HasBytesAvailable`,
//! `HasSpaceAvailable`, `ErrorOccurred`, `EndEncountered`) on their scheduled run loops.
//!
//! Uses `super::streams::stream_can_deliver`, `crate::apple::core_data::run_loop`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach::BlockHeader`.
//!
//! Main parts, in order: stream status/event constants, `StreamBacking` and `StreamState` types,
//! `open_and_seek`, readiness/follow-up event helpers, `post_events`, and the callback block.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Seek, SeekFrom};

use super::streams::{stream_can_deliver, stream_delegate_retained};
use crate::apple::core_data::run_loop;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::BlockHeader;

pub(super) const STREAM_STATUS_NOT_OPEN: usize = 0;
pub(super) const STREAM_STATUS_OPEN: usize = 2;
pub(super) const STREAM_STATUS_AT_END: usize = 5;
pub(super) const STREAM_STATUS_CLOSED: usize = 6;
pub(super) const STREAM_STATUS_ERROR: usize = 7;

pub(super) const EVENT_OPEN_COMPLETED: usize = 1 << 0;
pub(super) const EVENT_HAS_BYTES_AVAILABLE: usize = 1 << 1;
pub(super) const EVENT_HAS_SPACE_AVAILABLE: usize = 1 << 2;
pub(super) const EVENT_ERROR_OCCURRED: usize = 1 << 3;
pub(super) const EVENT_END_ENCOUNTERED: usize = 1 << 4;

const GLOBAL_BLOCK_FLAG: i32 = 1 << 28;

pub(super) enum StreamBacking {
    None,
    InputData {
        bytes: Vec<u8>,
        offset: usize,
    },
    InputFile {
        path: String,
        file: Option<File>,
        pending_offset: u64,
    },
    OutputMemory {
        bytes: Vec<u8>,
    },
    OutputBuffer {
        pointer: usize,
        capacity: usize,
        written: usize,
    },
    OutputFile {
        path: String,
        append: bool,
        file: Option<File>,
        pending_offset: Option<u64>,
    },
}

pub(super) struct StreamState {
    pub(super) status: usize,
    pub(super) error: Id,
    /// Zeroing weak slot storing the stream's explicit delegate (`0` means nil/cleared).
    pub(super) delegate_slot: Box<Id>,
    /// Distinguishes an unset delegate (defaults to `self`) from a cleared explicit delegate.
    pub(super) has_explicit_delegate: bool,
    pub(super) schedules: Vec<(Id, String)>,
    pub(super) properties: HashMap<String, Id>,
    pub(super) backing: StreamBacking,
}

impl StreamState {
    /// Returns the distinct run loop objects currently hosting this stream.
    pub(super) fn target_loops(&self) -> Vec<Id> {
        let mut loops = Vec::new();
        for &(target_loop, _) in &self.schedules {
            if !loops.contains(&target_loop) {
                loops.push(target_loop);
            }
        }
        loops
    }

    /// Adds a `(run_loop, mode)` schedule entry if not already present.
    pub(super) fn add_schedule(&mut self, target_loop: Id, mode: String) {
        if !self
            .schedules
            .iter()
            .any(|(existing_loop, existing_mode)| *existing_loop == target_loop && *existing_mode == mode)
        {
            self.schedules.push((target_loop, mode));
        }
    }

    /// Removes matching `(run_loop, mode)` schedule entries (wildcarding nil loop or empty mode).
    pub(super) fn remove_schedule(&mut self, target_loop: Id, mode: &str) {
        self.schedules.retain(|(existing_loop, existing_mode)| {
            let loop_matches = target_loop == 0 || *existing_loop == target_loop;
            let mode_matches = mode.is_empty() || existing_mode == mode;
            !(loop_matches && mode_matches)
        });
    }
}

impl Default for StreamState {
    fn default() -> Self {
        Self {
            status: STREAM_STATUS_NOT_OPEN,
            error: 0,
            delegate_slot: Box::new(0),
            has_explicit_delegate: false,
            schedules: Vec::new(),
            properties: HashMap::new(),
            backing: StreamBacking::None,
        }
    }
}

impl Drop for StreamState {
    fn drop(&mut self) {
        let slot: *mut Id = &mut *self.delegate_slot;
        counted::store_weak(slot, 0);
        if self.error != 0 {
            counted::release(self.error);
        }
        for (_, value) in self.properties.drain() {
            if value != 0 {
                counted::release(value);
            }
        }
    }
}

#[repr(C)]
struct StreamEventBlock {
    header: BlockHeader,
    stream: Id,
    target_loop: Id,
    event: usize,
}

/// Applies an optional pending file offset right after opening a file-backed stream.
pub(super) fn open_and_seek(opened: std::io::Result<File>, offset: Option<u64>) -> std::io::Result<File> {
    let mut file = opened?;
    if let Some(position) = offset {
        file.seek(SeekFrom::Start(position))?;
    }
    Ok(file)
}

/// Returns the readiness event for an open stream backing.
pub(super) fn ready_event(backing: &StreamBacking) -> usize {
    match backing {
        StreamBacking::InputData { bytes, offset } if *offset < bytes.len() => EVENT_HAS_BYTES_AVAILABLE,
        StreamBacking::InputData { .. } => EVENT_END_ENCOUNTERED,
        StreamBacking::InputFile { file: Some(_), .. } => EVENT_HAS_BYTES_AVAILABLE,
        StreamBacking::OutputMemory { .. } | StreamBacking::OutputFile { file: Some(_), .. } => {
            EVENT_HAS_SPACE_AVAILABLE
        }
        StreamBacking::OutputBuffer { capacity, written, .. } if *written < *capacity => EVENT_HAS_SPACE_AVAILABLE,
        StreamBacking::OutputBuffer { .. } => EVENT_END_ENCOUNTERED,
        _ => 0,
    }
}

/// Posts one deferred `-[delegate stream:handleEvent:]` call onto `target_loop` (or the main loop).
pub(super) fn post_event(stream: Id, target_loop: Id, event: usize) {
    if stream == 0 || event == 0 {
        return;
    }
    counted::keep(stream);
    let block = Box::into_raw(Box::new(StreamEventBlock {
        header: BlockHeader {
            isa: crate::apple_system::mach::global_block_class(),
            flags: GLOBAL_BLOCK_FLAG,
            reserved: 0,
            invoke: invoke_stream_event as usize,
            descriptor: std::ptr::null(),
        },
        stream,
        target_loop,
        event,
    }));
    let work = run_loop::Work::Block(block as usize);
    if target_loop != 0 {
        run_loop::post_to_object(target_loop, work);
    } else {
        run_loop::post(work);
    }
}

/// Posts `event` to every run loop recorded for `stream`.
pub(super) fn post_to_loops(stream: Id, loops: &[Id], event: usize) {
    if event == 0 {
        return;
    }
    for &target_loop in loops {
        post_event(stream, target_loop, event);
    }
}

extern "C" fn invoke_stream_event(block: *mut StreamEventBlock) {
    let boxed = unsafe { Box::from_raw(block) };
    if stream_can_deliver(boxed.stream, boxed.target_loop) {
        let (delegate, should_release) = stream_delegate_retained(boxed.stream);
        if delegate != 0 && runtime::responds(delegate, "stream:handleEvent:") {
            runtime::send(delegate, "stream:handleEvent:", &[boxed.stream, boxed.event]);
        }
        if should_release && delegate != 0 {
            counted::release(delegate);
        }
    }
    counted::release(boxed.stream);
}

/// Bridges `+[NSStream getStreamsToHostNamed:port:inputStream:outputStream:]` to CFNetwork.
pub(super) fn create_host_stream_pair(host: Id, port: isize, input_out: *mut Id, output_out: *mut Id) {
    if let Some((address, _)) = crate::loader::symbols::lookup("CFStreamCreatePairWithSocketToHost") {
        let create_pair: extern "C" fn(usize, Id, u32, *mut Id, *mut Id) = unsafe { std::mem::transmute(address) };
        let mut read_stream: Id = 0;
        let mut write_stream: Id = 0;
        let read_pointer = if input_out.is_null() {
            std::ptr::null_mut()
        } else {
            &mut read_stream as *mut Id
        };
        let write_pointer = if output_out.is_null() {
            std::ptr::null_mut()
        } else {
            &mut write_stream as *mut Id
        };
        create_pair(0, host, port.max(0) as u32, read_pointer, write_pointer);
        unsafe {
            if !input_out.is_null() {
                *input_out = if read_stream == 0 {
                    0
                } else {
                    counted::autorelease(read_stream)
                };
            }
            if !output_out.is_null() {
                *output_out = if write_stream == 0 {
                    0
                } else {
                    counted::autorelease(write_stream)
                };
            }
        }
        return;
    }
    if !input_out.is_null() {
        unsafe { *input_out = 0 };
    }
    if !output_out.is_null() {
        unsafe { *output_out = 0 };
    }
}
