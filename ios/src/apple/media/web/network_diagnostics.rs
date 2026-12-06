//! `CFNetDiagnostics` passive connection status and interactive diagnostics stand-ins.
//!
//! Used by `super::register` to expose all 5 functions from `CFNetDiagnostics.h`.
//!
//! Uses `super::{network_constants, transport}`, `crate::apple::core_data::string`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`,
//! `crate::loader::symbols`, and `gamebridge_offline`.
//!
//! Main parts, in order: `DiagnosticState` and object lifecycle, `register`, and all 5
//! `CFNetDiagnostic*` C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use gamebridge_offline::http::split_url;
use gamebridge_offline::{global_mode, OfflineMode};

use super::network_constants::{
    DIAGNOSTIC_CONNECTION_DOWN, DIAGNOSTIC_CONNECTION_UP, DIAGNOSTIC_ERROR, DIAGNOSTIC_NO_ERROR,
};
use super::transport::extract_url_string;
use crate::apple::core_data::string;
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 8;

struct DiagnosticState {
    target_name: String,
    target_url: String,
}

static DIAGNOSTIC_CLASS: OnceLock<Class> = OnceLock::new();

fn diagnostics() -> &'static Mutex<HashMap<Id, DiagnosticState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, DiagnosticState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers the `CFNetDiagnostic` class and all 5 `CFNetDiagnostics.h` C functions.
pub(super) fn register(registry: &mut Registry) {
    let diagnostic_class = object::define_class("CFNetDiagnostic", "NSObject", INSTANCE_SIZE);
    type_ids::bind_counted_class(diagnostic_class);
    DIAGNOSTIC_CLASS.set(diagnostic_class).ok();

    registry.function(
        "CFNetDiagnosticCreateWithStreams",
        cf_net_diagnostic_create_with_streams as usize,
    );
    registry.function(
        "CFNetDiagnosticCreateWithURL",
        cf_net_diagnostic_create_with_url as usize,
    );
    registry.function("CFNetDiagnosticSetName", cf_net_diagnostic_set_name as usize);
    registry.function(
        "CFNetDiagnosticCopyNetworkStatusPassively",
        cf_net_diagnostic_copy_status_passively as usize,
    );
    registry.function(
        "CFNetDiagnosticDiagnoseProblemInteractively",
        cf_net_diagnostic_diagnose_interactively as usize,
    );
}

fn allocate_diagnostic(state: DiagnosticState) -> Id {
    let Some(&class) = DIAGNOSTIC_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    diagnostics()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(object_id, state);
    counted::track(object_id, clean_up_diagnostic);
    object_id
}

fn clean_up_diagnostic(object_id: Id) {
    diagnostics()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .remove(&object_id);
    runtime::object_finished(object_id);
}

extern "C" fn cf_net_diagnostic_create_with_streams(_allocator: usize, _read_stream: Id, _write_stream: Id) -> Id {
    allocate_diagnostic(DiagnosticState {
        target_name: String::new(),
        target_url: String::new(),
    })
}

extern "C" fn cf_net_diagnostic_create_with_url(_allocator: usize, url: Id) -> Id {
    allocate_diagnostic(DiagnosticState {
        target_name: String::new(),
        target_url: extract_url_string(url).unwrap_or_default(),
    })
}

extern "C" fn cf_net_diagnostic_set_name(details: Id, name: Id) {
    let name_text = if name == 0 { String::new() } else { string::get(name) };
    let mut table = diagnostics().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(state) = table.get_mut(&details) {
        state.target_name = name_text;
    }
}

extern "C" fn cf_net_diagnostic_copy_status_passively(details: Id, description: *mut Id) -> isize {
    let url_text = {
        let table = diagnostics().lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(state) = table.get(&details) else {
            if !description.is_null() {
                unsafe { *description = 0 };
            }
            return DIAGNOSTIC_ERROR;
        };
        state.target_url.clone()
    };
    let is_local = split_url(&url_text)
        .map(|(_, host, _, _)| host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1")
        .unwrap_or(false);
    let (status, text) = if is_local || global_mode() != OfflineMode::Off {
        (DIAGNOSTIC_CONNECTION_UP, "Connection appears to be working.")
    } else {
        (
            DIAGNOSTIC_CONNECTION_DOWN,
            "The Internet connection appears to be offline.",
        )
    };
    if !description.is_null() {
        unsafe { *description = string::make(text) };
    }
    status
}

extern "C" fn cf_net_diagnostic_diagnose_interactively(details: Id) -> isize {
    let exists = diagnostics()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .contains_key(&details);
    if exists {
        DIAGNOSTIC_NO_ERROR
    } else {
        DIAGNOSTIC_ERROR
    }
}
