//! State storage, file seek helper, and deferred `NSStreamDelegate` event posting for `NSStream`.
//!
//! Used by `super::streams` so `streams.rs` stays concise while scheduled streams deliver
//! standard `stream:handleEvent:` notifications (`OpenCompleted`, `HasBytesAvailable`,
//! `HasSpaceAvailable`, `ErrorOccurred`, `EndEncountered`) on the main run loop.
//!
//! Uses `crate::apple::core_data::run_loop`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach::BlockHeader`.
//!
//! Main parts, in order: stream status/event constants, `StreamBacking` and `StreamState` types,
//! `open_and_seek`, `ready_event`, `post_event`, and the block invocation callback.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Seek, SeekFrom};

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
    pub(super) delegate: Id,
    pub(super) scheduled: bool,
    pub(super) properties: HashMap<String, Id>,
    pub(super) backing: StreamBacking,
}

impl Default for StreamState {
    fn default() -> Self {
        Self {
            status: STREAM_STATUS_NOT_OPEN,
            error: 0,
            delegate: 0,
            scheduled: false,
            properties: HashMap::new(),
            backing: StreamBacking::None,
        }
    }
}

impl Drop for StreamState {
    fn drop(&mut self) {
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

/// Returns the initial readiness event for an open stream backing.
pub(super) fn ready_event(backing: &StreamBacking) -> usize {
    match backing {
        StreamBacking::InputData { bytes, offset } if *offset < bytes.len() => EVENT_HAS_BYTES_AVAILABLE,
        StreamBacking::InputData { .. } => EVENT_END_ENCOUNTERED,
        StreamBacking::InputFile { file: Some(_), .. } => EVENT_HAS_BYTES_AVAILABLE,
        StreamBacking::OutputMemory { .. } | StreamBacking::OutputFile { file: Some(_), .. } => {
            EVENT_HAS_SPACE_AVAILABLE
        }
        StreamBacking::OutputBuffer { capacity, written, .. } if *written < *capacity => EVENT_HAS_SPACE_AVAILABLE,
        _ => 0,
    }
}

/// Posts a deferred `-[delegate stream:handleEvent:]` call onto the main run loop.
pub(super) fn post_event(stream: Id, event: usize) {
    if stream == 0 || event == 0 {
        return;
    }
    counted::keep(stream);
    let block = Box::into_raw(Box::new(StreamEventBlock {
        header: BlockHeader {
            isa: 0,
            flags: GLOBAL_BLOCK_FLAG,
            reserved: 0,
            invoke: invoke_stream_event as usize,
            descriptor: std::ptr::null(),
        },
        stream,
        event,
    }));
    run_loop::post(run_loop::Work::Block(block as usize));
}

extern "C" fn invoke_stream_event(block: *mut StreamEventBlock) {
    let boxed = unsafe { Box::from_raw(block) };
    let delegate = runtime::send(boxed.stream, "delegate", &[]);
    if delegate != 0 && runtime::responds(delegate, "stream:handleEvent:") {
        runtime::send(delegate, "stream:handleEvent:", &[boxed.stream, boxed.event]);
    }
    counted::release(boxed.stream);
}
