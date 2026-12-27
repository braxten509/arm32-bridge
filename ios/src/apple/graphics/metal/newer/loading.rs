//! Metal's fast resource loading: file handles, the I/O command queue and its command buffers.
//!
//! Used by `super::register`. A buffer's loads run in order when it is committed, after the events it
//! waits for. Uses `super::{compression, waiting}`, `super::super::{buffers, textures, events}`,
//! `shared`, `core_data` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, file handles, the queue, the command buffer and its loads.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::super::{
    alloc_tracked, buffers, define_metal_class, events, textures, write_error, MetalOrigin, MetalRegion, MetalSize,
};
use super::{compression, waiting};
use crate::apple::core_data::string;
use crate::apple::shared::object::methods;
use crate::apple::shared::{counted, done_blocks, properties};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const ERROR_DOMAIN: &str = "MTLIOError";
/// `MTLIOErrorURLInvalid` and `MTLIOErrorInternal`.
const ERROR_URL: isize = 1;
const ERROR_INTERNAL: isize = 2;
/// `MTLIOStatus`.
const PENDING: isize = 0;
const CANCELLED: isize = 1;
const FAILED: isize = 2;
const COMPLETE: isize = 3;

/// One load or signal of a command buffer.
enum Load {
    Bytes {
        pointer: usize,
        size: usize,
        file: Arc<Vec<u8>>,
        offset: usize,
    },
    Buffer {
        buffer: Id,
        at: usize,
        size: usize,
        file: Arc<Vec<u8>>,
        offset: usize,
    },
    Texture {
        texture: Id,
        region: MetalRegion,
        level: usize,
        slice: usize,
        row_bytes: usize,
        image_bytes: usize,
        file: Arc<Vec<u8>>,
        offset: usize,
    },
    Status {
        buffer: Id,
        at: usize,
    },
    Signal {
        event: Id,
        value: u64,
    },
}

#[derive(Default)]
struct Commands {
    queue: Id,
    loads: Vec<Load>,
    waits: Vec<(Id, u64)>,
    handlers: Vec<usize>,
    status: isize,
    committed: bool,
    cancelled: bool,
    error: Id,
}

static COMMANDS: Mutex<Option<HashMap<Id, Commands>>> = Mutex::new(None);
static FILES: Mutex<Option<HashMap<Id, Arc<Vec<u8>>>>> = Mutex::new(None);

fn commands() -> MutexGuard<'static, Option<HashMap<Id, Commands>>> {
    COMMANDS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn files() -> MutexGuard<'static, Option<HashMap<Id, Arc<Vec<u8>>>>> {
    FILES.lock().unwrap_or_else(PoisonError::into_inner)
}

fn with<T: Default>(buffer: Id, work: impl FnOnce(&mut Commands) -> T) -> T {
    let mut all = commands();
    all.as_mut()
        .and_then(|all| all.get_mut(&buffer))
        .map_or_else(T::default, work)
}

pub(super) fn register() {
    methods(
        runtime::class_named("MTLDevice"),
        &[
            ("newIOCommandQueueWithDescriptor:error:", new_queue as usize),
            ("newIOFileHandleWithURL:error:", new_handle as usize),
            ("newIOHandleWithURL:error:", new_handle as usize),
            (
                "newIOFileHandleWithURL:compressionMethod:error:",
                new_packed_handle as usize,
            ),
            (
                "newIOHandleWithURL:compressionMethod:error:",
                new_packed_handle as usize,
            ),
        ],
    );
    define_metal_class("MTLIOFileHandle", "NSObject", &["MTLIOFileHandle"]);
    methods(
        runtime::class_named("MTLIOFileHandle"),
        &[("label", label_of as usize), ("setLabel:", set_label as usize)],
    );
    let queue = define_metal_class("MTLIOCommandQueue", "NSObject", &["MTLIOCommandQueue"]);
    methods(
        queue,
        &[
            ("commandBuffer", new_commands as usize),
            ("commandBufferWithUnretainedReferences", new_commands as usize),
            ("enqueueBarrier", nothing as usize),
            ("label", label_of as usize),
            ("setLabel:", set_label as usize),
        ],
    );
    let buffer = define_metal_class("MTLIOCommandBuffer", "NSObject", &["MTLIOCommandBuffer"]);
    methods(
        buffer,
        &[
            (
                "loadBytes:size:sourceHandle:sourceHandleOffset:",
                load_bytes as usize,
            ),
            (
                "loadBuffer:offset:size:sourceHandle:sourceHandleOffset:",
                load_buffer as usize,
            ),
            (
                "loadTexture:slice:level:size:sourceBytesPerRow:sourceBytesPerImage:destinationOrigin:sourceHandle:sourceHandleOffset:",
                load_texture as usize,
            ),
            ("copyStatusToBuffer:offset:", copy_status as usize),
            ("addCompletedHandler:", add_handler as usize),
            ("waitForEvent:value:", wait_for_event as usize),
            ("signalEvent:value:", signal_event as usize),
            ("addBarrier", nothing as usize),
            ("pushDebugGroup:", nothing_one as usize),
            ("popDebugGroup", nothing as usize),
            ("enqueue", nothing as usize),
            ("commit", commit as usize),
            ("tryCancel", try_cancel as usize),
            ("waitUntilCompleted", wait as usize),
            ("status", status as usize),
            ("error", error_of as usize),
            ("label", label_of as usize),
            ("setLabel:", set_label as usize),
        ],
    );
}

extern "C" fn label_of(this: Id, _: Sel) -> Id {
    properties::property_get(this, "label").unwrap_or(0) as Id
}

extern "C" fn set_label(this: Id, _: Sel, label: Id) {
    properties::property_set_object(this, "label", label);
}

extern "C" fn nothing(_: Id, _: Sel) {}
extern "C" fn nothing_one(_: Id, _: Sel, _first: usize) {}

extern "C" fn new_queue(this: Id, _: Sel, _descriptor: Id, _error: *mut Id) -> Id {
    let queue = alloc_tracked("MTLIOCommandQueue");
    properties::property_set_object(queue, "device", this);
    queue
}

// ----- File handles -----

fn open(url: Id, packed: bool, out_error: *mut Id) -> Id {
    let path = if url == 0 { 0 } else { runtime::send(url, "path", &[]) };
    let bytes = (path != 0).then(|| std::fs::read(string::get(path)).ok()).flatten();
    let bytes = match bytes {
        Some(bytes) if packed => compression::read_file(&bytes),
        other => other,
    };
    let Some(bytes) = bytes else {
        write_error(out_error, ERROR_DOMAIN, ERROR_URL, "The file cannot be read");
        return 0;
    };
    let handle = runtime::alloc_instance(runtime::class_named("MTLIOFileHandle"));
    files().get_or_insert_with(HashMap::new).insert(handle, Arc::new(bytes));
    counted::track(handle, |dead| {
        if let Some(all) = files().as_mut() {
            all.remove(&dead);
        }
    });
    handle
}

extern "C" fn new_handle(_: Id, _: Sel, url: Id, out_error: *mut Id) -> Id {
    open(url, false, out_error)
}

extern "C" fn new_packed_handle(_: Id, _: Sel, url: Id, _method: isize, out_error: *mut Id) -> Id {
    open(url, true, out_error)
}

fn file_of(handle: Id) -> Option<Arc<Vec<u8>>> {
    files().as_ref()?.get(&handle).cloned()
}

// ----- Command buffers -----

extern "C" fn new_commands(this: Id, _: Sel) -> Id {
    let buffer = runtime::alloc_instance(runtime::class_named("MTLIOCommandBuffer"));
    commands().get_or_insert_with(HashMap::new).insert(
        buffer,
        Commands {
            queue: this,
            ..Commands::default()
        },
    );
    counted::track(buffer, free_commands);
    counted::autorelease(buffer)
}

fn free_commands(buffer: Id) {
    let gone = commands().as_mut().and_then(|all| all.remove(&buffer));
    let Some(gone) = gone else { return };
    gone.handlers
        .into_iter()
        .for_each(|block| block_release(block as *mut BlockHeader));
    gone.loads.iter().for_each(release_load);
    if gone.error != 0 {
        counted::release(gone.error);
    }
}

fn release_load(load: &Load) {
    match load {
        Load::Bytes { .. } => {}
        Load::Buffer { buffer, .. } | Load::Status { buffer, .. } => counted::release(*buffer),
        Load::Texture { texture, .. } => counted::release(*texture),
        Load::Signal { event, .. } => counted::release(*event),
    }
}

fn add(buffer: Id, load: Option<Load>) {
    let Some(load) = load else {
        with(buffer, |state| state.status = FAILED);
        return;
    };
    let mut all = commands();
    match all.as_mut().and_then(|all| all.get_mut(&buffer)) {
        Some(state) if !state.committed => state.loads.push(load),
        _ => release_load(&load),
    }
}

extern "C" fn load_bytes(this: Id, _: Sel, pointer: *mut u8, size: usize, handle: Id, offset: usize) {
    let load = file_of(handle).map(|file| Load::Bytes {
        pointer: pointer as usize,
        size,
        file,
        offset,
    });
    add(this, load);
}

extern "C" fn load_buffer(this: Id, _: Sel, buffer: Id, at: usize, size: usize, handle: Id, offset: usize) {
    let load = file_of(handle).map(|file| Load::Buffer {
        buffer: counted::retain(buffer),
        at,
        size,
        file,
        offset,
    });
    add(this, load);
}

extern "C" fn load_texture(
    this: Id,
    _: Sel,
    texture: Id,
    slice: usize,
    level: usize,
    size: MetalSize,
    row_bytes: usize,
    image_bytes: usize,
    origin: MetalOrigin,
    handle: Id,
    offset: usize,
) {
    let load = file_of(handle).map(|file| Load::Texture {
        texture: counted::retain(texture),
        region: MetalRegion { origin, size },
        level,
        slice,
        row_bytes,
        image_bytes,
        file,
        offset,
    });
    add(this, load);
}

extern "C" fn copy_status(this: Id, _: Sel, buffer: Id, at: usize) {
    add(
        this,
        Some(Load::Status {
            buffer: counted::retain(buffer),
            at,
        }),
    );
}

extern "C" fn signal_event(this: Id, _: Sel, event: Id, value: u64) {
    add(
        this,
        Some(Load::Signal {
            event: counted::retain(event),
            value,
        }),
    );
}

extern "C" fn wait_for_event(this: Id, _: Sel, event: Id, value: u64) {
    with(this, |state| state.waits.push((event, value)));
}

extern "C" fn add_handler(this: Id, _: Sel, handler: usize) {
    if handler == 0 {
        return;
    }
    let block = block_copy(handler as *mut BlockHeader) as usize;
    let finished = with(this, |state| {
        if state.status == PENDING {
            state.handlers.push(block);
            false
        } else {
            true
        }
    });
    if finished {
        done_blocks::tell(block, &[this]);
        block_release(block as *mut BlockHeader);
    }
}

extern "C" fn commit(this: Id, _: Sel) {
    let (queue, waits) = with(this, |state| {
        if state.committed {
            return (0, Vec::new());
        }
        state.committed = true;
        (state.queue, std::mem::take(&mut state.waits))
    });
    if queue == 0 {
        return;
    }
    counted::retain(this);
    waiting::submit_job(queue, waits, Box::new(move || run(this)));
}

/// Writes `size` bytes of a file at `offset` into memory, if the file has them.
fn source(file: &[u8], offset: usize, size: usize) -> Option<&[u8]> {
    file.get(offset..offset.checked_add(size)?)
}

fn run_load(load: &Load, status_now: isize) -> bool {
    match load {
        Load::Bytes {
            pointer,
            size,
            file,
            offset,
        } => source(file, *offset, *size).is_some_and(|bytes| {
            // SAFETY: the game gives `size` bytes of its own at `pointer`.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), *pointer as *mut u8, bytes.len()) };
            true
        }),
        Load::Buffer {
            buffer,
            at,
            size,
            file,
            offset,
        } => {
            let room = buffers::buffer_memory(*buffer);
            match (source(file, *offset, *size), room) {
                (Some(bytes), Some((address, length))) if at.saturating_add(*size) <= length => {
                    // SAFETY: the range was checked against the buffer's length.
                    unsafe {
                        std::ptr::copy_nonoverlapping(bytes.as_ptr(), (address as *mut u8).add(*at), bytes.len());
                    }
                    buffers::sync_buffer_to_gpu(*buffer);
                    true
                }
                _ => false,
            }
        }
        Load::Texture {
            texture,
            region,
            level,
            slice,
            row_bytes,
            image_bytes,
            file,
            offset,
        } => {
            let per_image = match *image_bytes {
                0 => row_bytes * region.size.height,
                bytes => bytes,
            };
            let needed = per_image.saturating_mul(region.size.depth.max(1));
            let available = file.get(*offset..).unwrap_or_default();
            let bytes = &available[..needed.min(available.len())];
            if bytes.is_empty() {
                return false;
            }
            textures::upload_texture_region(*texture, *region, *level, *slice, bytes, *row_bytes, per_image);
            true
        }
        Load::Status { buffer, at } => {
            if let Some((address, length)) = buffers::buffer_memory(*buffer) {
                if at.saturating_add(8) <= length {
                    // SAFETY: the eight bytes lie inside the buffer.
                    unsafe { ((address + at) as *mut i64).write_unaligned(status_now as i64) };
                    buffers::sync_buffer_to_gpu(*buffer);
                }
            }
            true
        }
        Load::Signal { event, value } => {
            events::signal(*event, *value);
            true
        }
    }
}

fn run(buffer: Id) {
    let (loads, cancelled) = with(buffer, |state| (std::mem::take(&mut state.loads), state.cancelled));
    let mut result = if cancelled { CANCELLED } else { COMPLETE };
    for load in &loads {
        if !cancelled && !run_load(load, result) {
            result = FAILED;
        }
    }
    loads.iter().for_each(release_load);
    let error = if result == FAILED {
        counted::retain(super::super::make_error(ERROR_DOMAIN, ERROR_INTERNAL, "A load failed"))
    } else {
        0
    };
    let handlers = with(buffer, |state| {
        state.status = result;
        state.error = error;
        std::mem::take(&mut state.handlers)
    });
    for block in handlers {
        done_blocks::tell(block, &[buffer]);
        block_release(block as *mut BlockHeader);
    }
    waiting::finished();
    counted::release(buffer);
}

extern "C" fn try_cancel(this: Id, _: Sel) {
    with(this, |state| state.cancelled = true);
}

extern "C" fn wait(this: Id, _: Sel) {
    waiting::wait_until(move || with(this, |state| !state.committed || state.status != PENDING));
}

extern "C" fn status(this: Id, _: Sel) -> isize {
    with(this, |state| state.status)
}

extern "C" fn error_of(this: Id, _: Sel) -> Id {
    with(this, |state| state.error)
}
