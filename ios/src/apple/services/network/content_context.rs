//! Network framework message content contexts (`nw_content_context_t`) and global send constants.
//!
//! Used by `super::register` and `super::connections` to associate message framing, finality,
//! expiration, priority, antecedents, and per-protocol metadata with send and receive calls, and
//! to expose Apple's four global `_nw_*` data symbols.
//!
//! Uses `super::{protocols, support}`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach::BlockHeader`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: default-context constants, `ContentContextState`, `register`, internal
//! helpers (`default_message_context`, `is_idempotent_completion`, `context_is_final`,
//! `create_received_context`), and all `nw_content_context_*` C entry points.

use std::collections::HashMap;
use std::ffi::CString;
use std::sync::{Mutex, OnceLock};

use super::protocols::{self, ProtocolKind};
use super::support::{define_network_class, read_cstring};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::{BlockHeader, MALLOC_BLOCK_CLASS};
use crate::loader::symbols::{leak, Registry};

const DEFAULT_RELATIVE_PRIORITY: f64 = 0.5;
const BLOCK_IS_GLOBAL: i32 = 1 << 28;

struct ContentContextState {
    identifier: CString,
    is_final: bool,
    expiration_milliseconds: u64,
    relative_priority: f64,
    antecedent: Id,
    metadata: Vec<(ProtocolKind, Id)>,
}

static CONTEXT_CLASS: OnceLock<Class> = OnceLock::new();
static DEFAULT_MESSAGE_CONTEXT: OnceLock<Id> = OnceLock::new();
static DEFAULT_STREAM_CONTEXT: OnceLock<Id> = OnceLock::new();
static FINAL_SEND_CONTEXT: OnceLock<Id> = OnceLock::new();
static IDEMPOTENT_SEND_BLOCK: OnceLock<usize> = OnceLock::new();

fn contexts() -> &'static Mutex<HashMap<Id, ContentContextState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ContentContextState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers the four global `_nw_*` data symbols and all 10 `nw_content_context_*` functions.
pub(super) fn register(registry: &mut Registry) {
    let class = define_network_class("OS_nw_content_context");
    CONTEXT_CLASS.set(class).ok();

    let default_message = allocate_singleton_context("default_message", false);
    let default_stream = allocate_singleton_context("default_stream", false);
    let final_send = allocate_singleton_context("final_send", true);
    let idempotent_block = allocate_idempotent_block();

    DEFAULT_MESSAGE_CONTEXT.set(default_message).ok();
    DEFAULT_STREAM_CONTEXT.set(default_stream).ok();
    FINAL_SEND_CONTEXT.set(final_send).ok();
    IDEMPOTENT_SEND_BLOCK.set(idempotent_block).ok();

    registry.data("_nw_content_context_default_message", leak(default_message));
    registry.data("_nw_content_context_default_stream", leak(default_stream));
    registry.data("_nw_content_context_final_send", leak(final_send));
    registry.data("_nw_connection_send_idempotent_content", leak(idempotent_block));

    registry.function("nw_content_context_create", content_context_create as usize);
    registry.function(
        "nw_content_context_get_identifier",
        content_context_get_identifier as usize,
    );
    registry.function("nw_content_context_get_is_final", content_context_get_is_final as usize);
    registry.function("nw_content_context_set_is_final", content_context_set_is_final as usize);
    registry.function(
        "nw_content_context_set_expiration_milliseconds",
        content_context_set_expiration_milliseconds as usize,
    );
    registry.function(
        "nw_content_context_set_relative_priority",
        content_context_set_relative_priority as usize,
    );
    registry.function(
        "nw_content_context_set_antecedent",
        content_context_set_antecedent as usize,
    );
    registry.function(
        "nw_content_context_set_metadata_for_protocol",
        content_context_set_metadata_for_protocol as usize,
    );
    registry.function(
        "nw_content_context_copy_protocol_metadata",
        content_context_copy_protocol_metadata as usize,
    );
    registry.function(
        "nw_content_context_foreach_protocol_metadata",
        content_context_foreach_protocol_metadata as usize,
    );
}

/// Reports whether `completion` is the `NW_CONNECTION_SEND_IDEMPOTENT_CONTENT` sentinel block.
pub(super) fn is_idempotent_completion(completion: usize) -> bool {
    completion != 0 && IDEMPOTENT_SEND_BLOCK.get().copied() == Some(completion)
}

/// Reports whether `context` is marked final (including `_nw_content_context_final_send`).
pub(super) fn context_is_final(context: Id) -> bool {
    if context == 0 {
        return false;
    }
    if FINAL_SEND_CONTEXT.get().copied() == Some(context) {
        return true;
    }
    contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&context)
        .is_some_and(|state| state.is_final)
}

/// Returns a `+1` retained protocol metadata object for `wanted_kind` stored on `context`, or `0`.
pub(super) fn copy_context_metadata(context: Id, wanted_kind: ProtocolKind) -> Id {
    let found = contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&context)
        .and_then(|state| {
            state
                .metadata
                .iter()
                .find(|(kind, _)| *kind == wanted_kind)
                .map(|(_, metadata)| *metadata)
        })
        .unwrap_or(0);
    if found != 0 {
        counted::retain(found);
    }
    found
}

/// Returns `+1` retained `(definition_id, metadata_id)` pairs for all framer messages on `context`.
pub(super) fn copy_framer_messages(context: Id) -> Vec<(Id, Id)> {
    if context == 0 {
        return Vec::new();
    }
    let table = contexts().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get(&context) else {
        return Vec::new();
    };
    state
        .metadata
        .iter()
        .filter_map(|&(kind, metadata)| match kind {
            ProtocolKind::Framer(definition_id) if metadata != 0 => {
                counted::retain(metadata);
                Some((definition_id, metadata))
            }
            _ => None,
        })
        .collect()
}

/// Returns a `+1` retained receive content context carrying optional protocol metadata entries.
pub(super) fn create_received_context(is_final: bool, metadata: Vec<(ProtocolKind, Id)>) -> Id {
    if metadata.is_empty() {
        let singleton = if is_final {
            FINAL_SEND_CONTEXT.get().copied().unwrap_or(0)
        } else {
            DEFAULT_MESSAGE_CONTEXT.get().copied().unwrap_or(0)
        };
        return singleton;
    }
    let identifier = if is_final {
        CString::new("final_receive").unwrap()
    } else {
        CString::new("receive").unwrap()
    };
    allocate_tracked_context(ContentContextState {
        identifier,
        is_final,
        expiration_milliseconds: 0,
        relative_priority: DEFAULT_RELATIVE_PRIORITY,
        antecedent: 0,
        metadata,
    })
}

fn allocate_singleton_context(identifier: &str, is_final: bool) -> Id {
    let Some(&class) = CONTEXT_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    // Intentionally not passed to `counted::track` so immortal global contexts ignore retain/release.
    contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            ContentContextState {
                identifier: CString::new(identifier).unwrap(),
                is_final,
                expiration_milliseconds: 0,
                relative_priority: DEFAULT_RELATIVE_PRIORITY,
                antecedent: 0,
                metadata: Vec::new(),
            },
        );
    object_id
}

fn allocate_tracked_context(state: ContentContextState) -> Id {
    let Some(&class) = CONTEXT_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, state);
    counted::track(object_id, clean_up_context);
    object_id
}

fn allocate_idempotent_block() -> usize {
    extern "C" fn noop_send_completion(_block: usize, _error: Id) {}
    static DESCRIPTOR: [usize; 4] = [0, std::mem::size_of::<BlockHeader>(), 0, 0];
    leak(BlockHeader {
        isa: MALLOC_BLOCK_CLASS.load(std::sync::atomic::Ordering::Relaxed),
        flags: BLOCK_IS_GLOBAL,
        reserved: 0,
        invoke: noop_send_completion as usize,
        descriptor: &DESCRIPTOR,
    })
}

fn is_immutable_singleton(context: Id) -> bool {
    DEFAULT_MESSAGE_CONTEXT.get().copied() == Some(context)
        || DEFAULT_STREAM_CONTEXT.get().copied() == Some(context)
        || FINAL_SEND_CONTEXT.get().copied() == Some(context)
}

fn clean_up_context(object_id: Id) {
    let removed = contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if state.antecedent != 0 {
            counted::release(state.antecedent);
        }
        for (_, metadata) in state.metadata {
            if metadata != 0 {
                counted::release(metadata);
            }
        }
    }
    runtime::object_finished(object_id);
}

extern "C" fn content_context_create(identifier: *const libc::c_char) -> Id {
    let name = read_cstring(identifier).unwrap_or_default();
    let Ok(identifier_text) = CString::new(name) else {
        return 0;
    };
    allocate_tracked_context(ContentContextState {
        identifier: identifier_text,
        is_final: false,
        expiration_milliseconds: 0,
        relative_priority: DEFAULT_RELATIVE_PRIORITY,
        antecedent: 0,
        metadata: Vec::new(),
    })
}

extern "C" fn content_context_get_identifier(context: Id) -> *const libc::c_char {
    contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&context)
        .map_or(std::ptr::null(), |state| state.identifier.as_ptr())
}

extern "C" fn content_context_get_is_final(context: Id) -> bool {
    context_is_final(context)
}

extern "C" fn content_context_set_is_final(context: Id, is_final: bool) {
    if is_immutable_singleton(context) {
        return;
    }
    let mut table = contexts().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = table.get_mut(&context) {
        state.is_final = is_final;
    }
}

extern "C" fn content_context_set_expiration_milliseconds(context: Id, expiration_milliseconds: u64) {
    if is_immutable_singleton(context) {
        return;
    }
    let mut table = contexts().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = table.get_mut(&context) {
        state.expiration_milliseconds = expiration_milliseconds;
    }
}

extern "C" fn content_context_set_relative_priority(context: Id, relative_priority: f64) {
    if is_immutable_singleton(context) {
        return;
    }
    let mut table = contexts().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = table.get_mut(&context) {
        state.relative_priority = relative_priority;
    }
}

extern "C" fn content_context_set_antecedent(context: Id, antecedent_context: Id) {
    if context == 0 || context == antecedent_context || is_immutable_singleton(context) {
        return;
    }
    if antecedent_context != 0 {
        counted::retain(antecedent_context);
    }
    let previous = {
        let mut table = contexts().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match table.get_mut(&context) {
            Some(state) => std::mem::replace(&mut state.antecedent, antecedent_context),
            None => antecedent_context,
        }
    };
    if previous != 0 {
        counted::release(previous);
    }
}

extern "C" fn content_context_set_metadata_for_protocol(context: Id, protocol_metadata: Id) {
    if context == 0 || protocol_metadata == 0 || is_immutable_singleton(context) {
        return;
    }
    let Some(kind) = protocols::metadata_kind(protocol_metadata) else {
        return;
    };
    counted::retain(protocol_metadata);
    let previous = {
        let mut table = contexts().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get_mut(&context) else {
            drop(table);
            counted::release(protocol_metadata);
            return;
        };
        if let Some((_, existing)) = state.metadata.iter_mut().find(|(stored_kind, _)| *stored_kind == kind) {
            std::mem::replace(existing, protocol_metadata)
        } else {
            state.metadata.push((kind, protocol_metadata));
            0
        }
    };
    if previous != 0 {
        counted::release(previous);
    }
}

extern "C" fn content_context_copy_protocol_metadata(context: Id, protocol: Id) -> Id {
    let Some(wanted_kind) = protocols::definition_kind(protocol) else {
        return 0;
    };
    copy_context_metadata(context, wanted_kind)
}

extern "C" fn content_context_foreach_protocol_metadata(context: Id, foreach_block: usize) {
    if context == 0 || foreach_block == 0 {
        return;
    }
    let snapshot: Vec<(ProtocolKind, Id)> = {
        let table = contexts().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get(&context) else {
            return;
        };
        for &(_, metadata) in &state.metadata {
            counted::retain(metadata);
        }
        state.metadata.clone()
    };
    let invoke: extern "C" fn(usize, Id, Id) =
        unsafe { std::mem::transmute((*(foreach_block as *const BlockHeader)).invoke) };
    for (kind, metadata) in snapshot {
        let definition = protocols::create_definition(kind);
        invoke(foreach_block, definition, metadata);
        counted::release(definition);
        counted::release(metadata);
    }
}
