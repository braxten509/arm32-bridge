//! Reference-counted `CGDataConsumer` objects backed by callbacks, `CFMutableData`, or file URLs.
//!
//! Used by `shapes::register`, `drawing` re-exports, and `graphics::image_files::destination`
//! (`CGImageDestinationCreateWithDataConsumer`). Uses `crate::apple::core_data::{data, string}`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: constants and `Consumer`/`Target`/`DataConsumerCallbacks` types,
//! public `write_consumer` helper, `register`, and `CGDataConsumer*` C entry points.

use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::{data, string};
use crate::apple::shared::object::define_class;
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, lock, Class, Id};
use crate::loader::symbols::Registry;

const CONSUMER_INSTANCE_SIZE: usize = 16;
const STATE_SLOT_OFFSET: usize = 8;

static CONSUMER_CLASS: OnceLock<Class> = OnceLock::new();
static CONSUMER_TYPE_ID: OnceLock<usize> = OnceLock::new();

/// Callback table passed to `CGDataConsumerCreate`, matching Apple's `CGDataConsumerCallbacks`.
#[repr(C)]
#[derive(Clone, Copy)]
struct DataConsumerCallbacks {
    put_bytes: usize,
    release_consumer: usize,
}

enum Target {
    Callbacks {
        info: usize,
        put_bytes: usize,
        release_consumer: usize,
    },
    MutableData(Id),
    FilePath {
        path: String,
        written: bool,
    },
}

enum WriteAction {
    Callbacks { info: usize, put_bytes: usize },
    MutableData(Id),
    FilePath { path: String, append: bool },
}

struct Consumer {
    target: Mutex<Option<Target>>,
}

/// Writes `bytes` into `consumer`, returning `true` when all bytes were accepted.
pub fn write_consumer(consumer: Id, bytes: &[u8]) -> bool {
    let Some(state) = consumer_state(consumer) else {
        return false;
    };
    // Extract the write target and drop the mutex before invoking user callbacks or ObjC methods.
    let action = {
        let mut guard = state.target.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match guard.as_mut() {
            Some(Target::Callbacks { info, put_bytes, .. }) => WriteAction::Callbacks {
                info: *info,
                put_bytes: *put_bytes,
            },
            Some(Target::MutableData(mutable_data)) => {
                counted::retain(*mutable_data);
                WriteAction::MutableData(*mutable_data)
            }
            Some(Target::FilePath { path, written }) => {
                let append = *written;
                *written = true;
                WriteAction::FilePath {
                    path: path.clone(),
                    append,
                }
            }
            None => return false,
        }
    };
    match action {
        WriteAction::Callbacks { info, put_bytes } => {
            if put_bytes == 0 {
                return false;
            }
            let callback: extern "C" fn(usize, *const u8, usize) -> usize = unsafe { std::mem::transmute(put_bytes) };
            let mut written = 0usize;
            while written < bytes.len() {
                let remaining = bytes.len() - written;
                let step = callback(info, unsafe { bytes.as_ptr().add(written) }, remaining);
                if step == 0 || step > remaining {
                    return false;
                }
                written += step;
            }
            true
        }
        WriteAction::MutableData(mutable_data) => {
            if !bytes.is_empty() {
                runtime::send(
                    mutable_data,
                    "appendBytes:length:",
                    &[bytes.as_ptr() as usize, bytes.len()],
                );
            }
            counted::release(mutable_data);
            true
        }
        WriteAction::FilePath { path, append } => {
            use std::io::Write;
            let file_result = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(!append)
                .append(append)
                .open(path.as_str());
            let Ok(mut file) = file_result else {
                return false;
            };
            file.write_all(bytes).is_ok()
        }
    }
}

/// Registers the `CGDataConsumer` class and all six `CGDataConsumer*` C functions.
pub(super) fn register(registry: &mut Registry) {
    let class = define_class("CGDataConsumer", "NSObject", CONSUMER_INSTANCE_SIZE);
    let type_id = type_ids::bind_counted_class(class);
    let _ = CONSUMER_CLASS.set(class);
    let _ = CONSUMER_TYPE_ID.set(type_id);

    registry.function("CGDataConsumerGetTypeID", data_consumer_get_type_id as usize);
    registry.function("CGDataConsumerCreate", data_consumer_create as usize);
    registry.function("CGDataConsumerCreateWithURL", data_consumer_create_with_url as usize);
    registry.function(
        "CGDataConsumerCreateWithCFData",
        data_consumer_create_with_cf_data as usize,
    );
    registry.function("CGDataConsumerRetain", data_consumer_retain as usize);
    registry.function("CGDataConsumerRelease", data_consumer_release as usize);
}

fn make_consumer(target: Target) -> Id {
    let Some(&class) = CONSUMER_CLASS.get() else {
        return 0;
    };
    let object = runtime::alloc_instance(class);
    let state = Box::new(Consumer {
        target: Mutex::new(Some(target)),
    });
    unsafe { *((object + STATE_SLOT_OFFSET) as *mut *mut Consumer) = Box::into_raw(state) };
    counted::track(object, free_consumer);
    object
}

fn consumer_state(consumer: Id) -> Option<&'static Consumer> {
    let &class = CONSUMER_CLASS.get()?;
    if consumer == 0 || lock().class_of(consumer) != class {
        return None;
    }
    unsafe { (*((consumer + STATE_SLOT_OFFSET) as *const *const Consumer)).as_ref() }
}

fn free_consumer(consumer: Id) {
    let Some(&class) = CONSUMER_CLASS.get() else {
        return;
    };
    if consumer == 0 || lock().class_of(consumer) != class {
        return;
    }
    let pointer = unsafe {
        std::mem::replace(
            &mut *((consumer + STATE_SLOT_OFFSET) as *mut *mut Consumer),
            std::ptr::null_mut(),
        )
    };
    if pointer.is_null() {
        return;
    }
    let boxed = unsafe { Box::from_raw(pointer) };
    let target = boxed
        .target
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take();
    match target {
        Some(Target::Callbacks {
            info, release_consumer, ..
        }) if release_consumer != 0 => {
            let release: extern "C" fn(usize) = unsafe { std::mem::transmute(release_consumer) };
            release(info);
        }
        Some(Target::MutableData(mutable_data)) => counted::release(mutable_data),
        _ => {}
    }
    runtime::object_finished(consumer);
}

fn file_url_path(url: Id) -> Option<String> {
    if url == 0 {
        return None;
    }
    if runtime::responds(url, "isFileURL") && (runtime::send(url, "isFileURL", &[]) & 0xFF) == 0 {
        return None;
    }
    if !runtime::responds(url, "path") {
        return None;
    }
    let path_object = runtime::send(url, "path", &[]);
    if path_object == 0 {
        return None;
    }
    let path = string::get(path_object);
    (!path.is_empty()).then_some(path)
}

extern "C" fn data_consumer_get_type_id() -> usize {
    CONSUMER_TYPE_ID.get().copied().unwrap_or(0)
}

extern "C" fn data_consumer_create(info: usize, callbacks: *const DataConsumerCallbacks) -> Id {
    if callbacks.is_null() {
        return 0;
    }
    let table = unsafe { *callbacks };
    if table.put_bytes == 0 {
        return 0;
    }
    make_consumer(Target::Callbacks {
        info,
        put_bytes: table.put_bytes,
        release_consumer: table.release_consumer,
    })
}

extern "C" fn data_consumer_create_with_url(url: Id) -> Id {
    let Some(path) = file_url_path(url) else {
        return 0;
    };
    make_consumer(Target::FilePath { path, written: false })
}

extern "C" fn data_consumer_create_with_cf_data(mutable_data: Id) -> Id {
    if !data::is_data(mutable_data) || !runtime::responds(mutable_data, "appendBytes:length:") {
        return 0;
    }
    counted::retain(mutable_data);
    make_consumer(Target::MutableData(mutable_data))
}

extern "C" fn data_consumer_retain(consumer: Id) -> Id {
    if consumer != 0 {
        counted::retain(consumer);
    }
    consumer
}

extern "C" fn data_consumer_release(consumer: Id) {
    if consumer != 0 {
        counted::release(consumer);
    }
}
