//! `OSLogStore`, `OSLogPosition`, `OSLogEnumerator`, `OSLogEntry*`, and `OSLogMessageComponent`.
//!
//! Used by `crate::apple::register` and Swift's `OSLog` overlay. Uses
//! `crate::apple_system::logging::{launch_epoch, snapshot_entries, RecordedArgument,
//! RecordedComponent, StoredLogEntry}`, `crate::apple::core_data::{collections, data, string}`,
//! and `crate::apple::shared::{counted, object, properties, type_ids}`.
//!
//! Main parts, in order: `register`, `OSLogStore` and `OSLogPosition`, `OSLogEnumerator`,
//! `OSLogEntry` subclasses, and `OSLogMessageComponent`.

use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::logging::{
    launch_epoch, snapshot_entries, RecordedArgument, RecordedComponent, StoredLogEntry,
};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const SCOPE_CURRENT_PROCESS: isize = 1;
const ENUMERATOR_REVERSE: usize = 1 << 0;

const CATEGORY_UNDEFINED: isize = 0;
const CATEGORY_DATA: isize = 1;
const CATEGORY_DOUBLE: isize = 2;
const CATEGORY_SIGNED: isize = 3;
const CATEGORY_STRING: isize = 4;
const CATEGORY_UNSIGNED: isize = 5;

struct EnumeratorState {
    items: Vec<Id>,
    index: usize,
}

fn enumerators() -> &'static Mutex<HashMap<Id, EnumeratorState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, EnumeratorState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn entry_store() -> &'static Mutex<HashMap<Id, StoredLogEntry>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, StoredLogEntry>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn component_store() -> &'static Mutex<HashMap<Id, RecordedComponent>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, RecordedComponent>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn archive_store() -> &'static Mutex<HashMap<Id, Vec<StoredLogEntry>>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, Vec<StoredLogEntry>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers every `OSLog` Objective-C class for in-process log inspection.
pub fn register() {
    register_store_and_position();
    register_enumerator();
    register_entries();
    register_message_component();
}

fn text(words: &str) -> Id {
    counted::autorelease(string::make(words))
}

fn current_epoch_seconds() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |duration| duration.as_secs_f64())
}

fn set_error(error_out: *mut Id, code: isize, message: &str) {
    if error_out.is_null() {
        return;
    }
    let info = counted::autorelease(collections::dictionary_from(&[(
        text("NSLocalizedDescription"),
        text(message),
    )]));
    let error = runtime::send(
        runtime::class_named("NSError"),
        "errorWithDomain:code:userInfo:",
        &[text("OSLogErrorDomain"), code as usize, info],
    );
    unsafe { *error_out = error };
}

fn date_from_epoch(seconds: f64) -> Id {
    let class = runtime::class_named("NSDate");
    let selector = runtime::sel("dateWithTimeIntervalSince1970:");
    let Some(implementation) = runtime::imp_for(class, selector) else {
        return 0;
    };
    let function: extern "C" fn(Class, Sel, f64) -> Id = unsafe { std::mem::transmute(implementation) };
    function(class, selector, seconds)
}

fn epoch_from_date(date: Id) -> f64 {
    if date == 0 {
        return 0.0;
    }
    let class = runtime::lock().class_of(date);
    let selector = runtime::sel("timeIntervalSince1970");
    let Some(implementation) = runtime::imp_for(class, selector) else {
        return 0.0;
    };
    let function: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
    function(date, selector)
}

// ----- OSLogStore and OSLogPosition -----

fn register_store_and_position() {
    let position = define_class("OSLogPosition", "NSObject", 8);
    type_ids::bind_counted_class(position);

    let store = define_class("OSLogStore", "NSObject", 8);
    class_methods(
        store,
        &[
            ("storeWithScope:error:", store_with_scope as usize),
            ("localStoreAndReturnError:", local_store as usize),
            ("storeWithURL:error:", store_with_url as usize),
        ],
    );
    methods(
        store,
        &[
            ("positionWithDate:", position_with_date as usize),
            ("positionWithTimeIntervalSinceEnd:", position_since_end as usize),
            ("positionWithTimeIntervalSinceLatestBoot:", position_since_boot as usize),
            (
                "entriesEnumeratorWithOptions:position:predicate:error:",
                entries_enumerator as usize,
            ),
            ("entriesEnumeratorAndReturnError:", entries_enumerator_default as usize),
        ],
    );
    type_ids::bind_counted_class(store);
}

fn make_position(epoch: f64) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("OSLogPosition"));
    property_set(object, "osLogPositionEpoch", epoch.to_bits());
    counted::autorelease(object)
}

extern "C" fn store_with_scope(class: Class, _: Sel, scope: isize, error_out: *mut Id) -> Id {
    if scope != SCOPE_CURRENT_PROCESS {
        set_error(error_out, 1, "Only current-process log scope is available.");
        return 0;
    }
    counted::autorelease(runtime::alloc_instance(class))
}

extern "C" fn local_store(class: Class, _: Sel, _error_out: *mut Id) -> Id {
    counted::autorelease(runtime::alloc_instance(class))
}

fn load_archive_entries(path: &std::path::Path) -> Result<Vec<StoredLogEntry>, String> {
    if !path.exists() {
        return Err(format!("Log archive does not exist: {}", path.display()));
    }
    let mut entries = Vec::new();
    let files = if path.is_file() {
        vec![path.to_path_buf()]
    } else if path.is_dir() {
        let mut found = Vec::new();
        if let Ok(read) = std::fs::read_dir(path) {
            for item in read.flatten() {
                let candidate = item.path();
                if candidate.is_file() {
                    let extension = candidate.extension().and_then(|ext| ext.to_str()).unwrap_or("");
                    if matches!(extension, "log" | "txt" | "jsonl") {
                        found.push(candidate);
                    }
                }
            }
        }
        found.sort();
        found
    } else {
        return Err(format!("Unsupported log archive path: {}", path.display()));
    };
    let process_id = unsafe { libc::getpid() };
    let fallback_time = std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
        .map_or_else(current_epoch_seconds, |duration| duration.as_secs_f64());
    for file_path in files {
        let Ok(bytes) = std::fs::read(&file_path) else {
            continue;
        };
        let Ok(contents) = std::str::from_utf8(&bytes) else {
            continue;
        };
        for line in contents.lines().map(str::trim).filter(|line| !line.is_empty()) {
            entries.push(StoredLogEntry {
                timestamp: fallback_time,
                level: 3,
                process_id,
                thread_id: 0,
                subsystem: String::new(),
                category: String::new(),
                format_string: line.to_string(),
                composed_message: line.to_string(),
                components: Vec::new(),
            });
        }
    }
    Ok(entries)
}

extern "C" fn store_with_url(class: Class, _: Sel, url: Id, error_out: *mut Id) -> Id {
    if url == 0 {
        set_error(error_out, 2, "Log archive URL must not be nil.");
        return 0;
    }
    let is_file = runtime::responds(url, "isFileURL") && runtime::send(url, "isFileURL", &[]) & 0xFF != 0;
    if !is_file {
        set_error(error_out, 2, "Log archive URL must be a file URL.");
        return 0;
    }
    let path_string = string::get(runtime::send(url, "path", &[]));
    if path_string.is_empty() {
        set_error(error_out, 2, "Log archive path is empty.");
        return 0;
    }
    let entries = match load_archive_entries(std::path::Path::new(&path_string)) {
        Ok(loaded) => loaded,
        Err(message) => {
            set_error(error_out, 2, &message);
            return 0;
        }
    };
    let instance = runtime::alloc_instance(class);
    counted::track(instance, |gone| {
        archive_store().lock().unwrap().remove(&gone);
    });
    archive_store().lock().unwrap().insert(instance, entries);
    counted::autorelease(instance)
}

extern "C" fn position_with_date(_: Id, _: Sel, date: Id) -> Id {
    make_position(epoch_from_date(date))
}

extern "C" fn position_since_end(_: Id, _: Sel, interval: f64) -> Id {
    make_position(current_epoch_seconds() + interval)
}

extern "C" fn position_since_boot(_: Id, _: Sel, interval: f64) -> Id {
    make_position(launch_epoch() + interval)
}

extern "C" fn entries_enumerator(
    this: Id,
    _: Sel,
    options: usize,
    position: Id,
    predicate: Id,
    _error_out: *mut Id,
) -> Id {
    let reverse = options & ENUMERATOR_REVERSE != 0;
    let threshold = if position == 0 {
        None
    } else {
        property_get(position, "osLogPositionEpoch").map(f64::from_bits)
    };
    let mut records = archive_store()
        .lock()
        .unwrap()
        .get(&this)
        .cloned()
        .unwrap_or_else(snapshot_entries);
    if let Some(cutoff) = threshold {
        records.retain(|entry| {
            if reverse {
                entry.timestamp <= cutoff
            } else {
                entry.timestamp >= cutoff
            }
        });
    }
    if reverse {
        records.reverse();
    }
    let entry_class = runtime::class_named("OSLogEntryLog");
    let mut objects = Vec::with_capacity(records.len());
    for record in records {
        let entry = runtime::alloc_instance(entry_class);
        counted::track(entry, |gone| {
            entry_store().lock().unwrap().remove(&gone);
        });
        entry_store().lock().unwrap().insert(entry, record);
        if predicate != 0 {
            let matches = runtime::send(predicate, "evaluateWithObject:", &[entry]) != 0;
            if !matches {
                counted::release(entry);
                continue;
            }
        }
        objects.push(entry);
    }
    let enumerator = runtime::alloc_instance(runtime::class_named("OSLogEnumerator"));
    counted::track(enumerator, |gone| {
        if let Some(state) = enumerators().lock().unwrap().remove(&gone) {
            for item in state.items {
                counted::release(item);
            }
        }
    });
    enumerators().lock().unwrap().insert(
        enumerator,
        EnumeratorState {
            items: objects,
            index: 0,
        },
    );
    counted::autorelease(enumerator)
}

extern "C" fn entries_enumerator_default(this: Id, selector: Sel, error_out: *mut Id) -> Id {
    entries_enumerator(this, selector, 0, 0, 0, error_out)
}

// ----- OSLogEnumerator -----

fn register_enumerator() {
    let superclass = if runtime::class_named("NSEnumerator") != 0 {
        "NSEnumerator"
    } else {
        "NSObject"
    };
    let class = define_class("OSLogEnumerator", superclass, 8);
    methods(
        class,
        &[
            ("nextObject", enumerator_next as usize),
            ("allObjects", enumerator_all as usize),
        ],
    );
    type_ids::bind_counted_class(class);
}

extern "C" fn enumerator_next(this: Id, _: Sel) -> Id {
    let item = {
        let mut table = enumerators().lock().unwrap();
        let Some(state) = table.get_mut(&this) else {
            return 0;
        };
        if state.index >= state.items.len() {
            return 0;
        }
        let next = state.items[state.index];
        state.index += 1;
        next
    };
    counted::retain(item);
    counted::autorelease(item)
}

extern "C" fn enumerator_all(this: Id, _: Sel) -> Id {
    let remaining = {
        let mut table = enumerators().lock().unwrap();
        let Some(state) = table.get_mut(&this) else {
            return counted::autorelease(collections::array_from(&[]));
        };
        let slice = state.items[state.index..].to_vec();
        state.index = state.items.len();
        slice
    };
    counted::autorelease(collections::array_from(&remaining))
}

// ----- OSLogEntry subclasses -----

fn register_entries() {
    let base = define_class("OSLogEntry", "NSObject", 8);
    methods(
        base,
        &[
            ("composedMessage", entry_composed_message as usize),
            ("date", entry_date as usize),
            ("storeCategory", entry_store_category as usize),
        ],
    );
    type_ids::bind_counted_class(base);

    let log = define_class("OSLogEntryLog", "OSLogEntry", 8);
    methods(
        log,
        &[
            ("activityIdentifier", entry_zero_unsigned as usize),
            ("process", entry_process as usize),
            ("processIdentifier", entry_process_id as usize),
            ("sender", entry_sender as usize),
            ("threadIdentifier", entry_thread_id as usize),
            ("category", entry_category as usize),
            ("components", entry_components as usize),
            ("formatString", entry_format_string as usize),
            ("subsystem", entry_subsystem as usize),
            ("level", entry_level as usize),
        ],
    );
    type_ids::bind_counted_class(log);

    for name in ["OSLogEntryBoundary", "OSLogEntryActivity", "OSLogEntrySignpost"] {
        let subclass = define_class(name, "OSLogEntry", 8);
        type_ids::bind_counted_class(subclass);
    }
}

extern "C" fn entry_composed_message(this: Id, _: Sel) -> Id {
    entry_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or_else(|| text(""), |entry| text(&entry.composed_message))
}

extern "C" fn entry_date(this: Id, _: Sel) -> Id {
    let timestamp = entry_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0.0, |entry| entry.timestamp);
    date_from_epoch(timestamp)
}

extern "C" fn entry_store_category(_: Id, _: Sel) -> isize {
    2
}

extern "C" fn entry_zero_unsigned(_: Id, _: Sel) -> u64 {
    0
}

extern "C" fn entry_process(_: Id, _: Sel) -> Id {
    text("game")
}

extern "C" fn entry_process_id(this: Id, _: Sel) -> i32 {
    entry_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |entry| entry.process_id)
}

extern "C" fn entry_sender(_: Id, _: Sel) -> Id {
    text("game")
}

extern "C" fn entry_thread_id(this: Id, _: Sel) -> u64 {
    entry_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |entry| entry.thread_id)
}

extern "C" fn entry_category(this: Id, _: Sel) -> Id {
    entry_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or_else(|| text(""), |entry| text(&entry.category))
}

extern "C" fn entry_format_string(this: Id, _: Sel) -> Id {
    entry_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or_else(|| text(""), |entry| text(&entry.format_string))
}

extern "C" fn entry_subsystem(this: Id, _: Sel) -> Id {
    entry_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or_else(|| text(""), |entry| text(&entry.subsystem))
}

extern "C" fn entry_level(this: Id, _: Sel) -> isize {
    entry_store().lock().unwrap().get(&this).map_or(0, |entry| entry.level)
}

extern "C" fn entry_components(this: Id, _: Sel) -> Id {
    let parts = entry_store()
        .lock()
        .unwrap()
        .get(&this)
        .map(|entry| entry.components.clone())
        .unwrap_or_default();
    let class = runtime::class_named("OSLogMessageComponent");
    let mut objects = Vec::with_capacity(parts.len());
    for part in parts {
        let component = runtime::alloc_instance(class);
        counted::track(component, |gone| {
            component_store().lock().unwrap().remove(&gone);
        });
        component_store().lock().unwrap().insert(component, part);
        objects.push(counted::autorelease(component));
    }
    counted::autorelease(collections::array_from(&objects))
}

// ----- OSLogMessageComponent -----

fn register_message_component() {
    let class = define_class("OSLogMessageComponent", "NSObject", 8);
    methods(
        class,
        &[
            ("formatSubstring", component_format_substring as usize),
            ("placeholder", component_placeholder as usize),
            ("composedMessage", component_composed_message as usize),
            ("argumentCategory", component_argument_category as usize),
            ("argumentDataValue", component_data_value as usize),
            ("argumentDoubleValue", component_double_value as usize),
            ("argumentInt64Value", component_signed_value as usize),
            ("argumentStringValue", component_string_value as usize),
            ("argumentUInt64Value", component_unsigned_value as usize),
        ],
    );
    type_ids::bind_counted_class(class);
}

extern "C" fn component_format_substring(this: Id, _: Sel) -> Id {
    component_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or_else(|| text(""), |component| text(&component.format_substring))
}

extern "C" fn component_placeholder(this: Id, _: Sel) -> Id {
    component_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or_else(|| text(""), |component| text(&component.placeholder))
}

extern "C" fn component_composed_message(this: Id, _: Sel) -> Id {
    component_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or_else(|| text(""), |component| text(&component.composed_message))
}

extern "C" fn component_argument_category(this: Id, _: Sel) -> isize {
    component_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(CATEGORY_UNDEFINED, |component| match component.argument {
            RecordedArgument::Undefined => CATEGORY_UNDEFINED,
            RecordedArgument::Data(_) => CATEGORY_DATA,
            RecordedArgument::Double(_) => CATEGORY_DOUBLE,
            RecordedArgument::Signed(_) => CATEGORY_SIGNED,
            RecordedArgument::Text(_) => CATEGORY_STRING,
            RecordedArgument::Unsigned(_) => CATEGORY_UNSIGNED,
        })
}

extern "C" fn component_data_value(this: Id, _: Sel) -> Id {
    let bytes = component_store()
        .lock()
        .unwrap()
        .get(&this)
        .and_then(|component| match &component.argument {
            RecordedArgument::Data(bytes) => Some(bytes.clone()),
            _ => None,
        });
    bytes.map_or(0, |value| counted::autorelease(data::make(&value)))
}

extern "C" fn component_double_value(this: Id, _: Sel) -> f64 {
    component_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0.0, |component| match component.argument {
            RecordedArgument::Double(value) => value,
            _ => 0.0,
        })
}

extern "C" fn component_signed_value(this: Id, _: Sel) -> i64 {
    component_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |component| match component.argument {
            RecordedArgument::Signed(value) => value,
            _ => 0,
        })
}

extern "C" fn component_string_value(this: Id, _: Sel) -> Id {
    let value = component_store()
        .lock()
        .unwrap()
        .get(&this)
        .and_then(|component| match &component.argument {
            RecordedArgument::Text(words) => Some(words.clone()),
            _ => None,
        });
    value.map_or(0, |words| text(&words))
}

extern "C" fn component_unsigned_value(this: Id, _: Sel) -> u64 {
    component_store()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |component| match component.argument {
            RecordedArgument::Unsigned(value) => value,
            _ => 0,
        })
}
