//! Apple SoundAnalysis framework (`SNAudioFileAnalyzer`, `SNAudioStreamAnalyzer`, requests).
//!
//! Used by `crate::apple::register`. Uses `core_data::{collections, string}`,
//! `services::extras`, `shared::{counted, described, object, properties}`,
//! `apple_objects::runtime`, `apple_system::mach`, and `loader::symbols`.
//!
//! Main parts, in order: error constants, `CMTime` ABI structs, `SOUND_ANALYSIS_CLASSES`,
//! `register`, and analyzer/request handlers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::sound_classifications::VERSION_ONE_CLASSIFICATIONS;
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::described::{describe, Described, Kind, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::{leak, Registry};

const SOUND_ERROR_DOMAIN: &str = "com.apple.SoundAnalysis";
const SOUND_CLASSIFIER_VERSION_ONE: &str = "com.apple.SoundAnalysis.classifier.v1";
/// `SNErrorCodeOperationFailed` (2).
const SOUND_OPERATION_FAILED_CODE: isize = 2;
/// `SNErrorCodeInvalidModel` (4).
const SOUND_INVALID_MODEL_CODE: isize = 4;
/// `SNErrorCodeInvalidFile` (5).
const SOUND_INVALID_FILE_CODE: isize = 5;
const MAX_ANALYZER_FILE_BYTES: u64 = 128 * 1024 * 1024;
const DEFAULT_WINDOW_SECONDS: i64 = 3;
const VERSION_ONE_TIMESCALE: i32 = 16_000;
const VERSION_ONE_MIN_WINDOW_SAMPLES: i64 = 8_000;
const VERSION_ONE_WINDOW_RANGE_SAMPLES: i64 = 232_001;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MediaTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MediaTimeRange {
    start: MediaTime,
    duration: MediaTime,
}

struct WeakObserver {
    slot: Box<Id>,
}

impl WeakObserver {
    fn new(observer: Id) -> Self {
        let mut slot = Box::new(0usize);
        counted::store_weak(&mut *slot, observer);
        Self { slot }
    }

    fn load_retained(&self) -> Id {
        counted::load_weak_retained(&*self.slot)
    }
}

impl Drop for WeakObserver {
    fn drop(&mut self) {
        counted::store_weak(&mut *self.slot, 0);
    }
}

struct RequestBinding {
    request: Id,
    observer: WeakObserver,
}

fn analyzer_requests() -> &'static Mutex<HashMap<Id, Vec<RequestBinding>>> {
    static STORE: OnceLock<Mutex<HashMap<Id, Vec<RequestBinding>>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

const SOUND_ANALYSIS_CLASSES: &[Described] = &[
    Described {
        name: "SNClassification",
        properties: &[("identifier", Kind::Text("")), ("confidence", Kind::Real(0.0))],
        ..BARE
    },
    Described {
        name: "SNClassificationResult",
        properties: &[("classifications", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "SNTimeDurationConstraint",
        properties: &[("type", Kind::Whole(1)), ("enumeratedDurations", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "SNClassifySoundRequest",
        properties: &[
            ("overlapFactor", Kind::Real(0.5)),
            ("windowDurationConstraint", Kind::Strong),
            ("knownClassifications", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "SNAudioFileAnalyzer",
        properties: &[("fileURL", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "SNAudioStreamAnalyzer",
        properties: &[("format", Kind::Strong)],
        ..BARE
    },
];

/// Registers SoundAnalysis classes, selectors, and string constants.
pub fn register(registry: &mut Registry) {
    registry.data("SNErrorDomain", leak(string::make(SOUND_ERROR_DOMAIN)));
    registry.data(
        "SNClassifierIdentifierVersion1",
        leak(string::make(SOUND_CLASSIFIER_VERSION_ONE)),
    );
    describe(SOUND_ANALYSIS_CLASSES);
    wire_sound_analysis();
}

fn wire_sound_analysis() {
    let result = runtime::class_named("SNClassificationResult");
    methods(
        result,
        &[
            ("timeRange", result_time_range as usize),
            ("classificationForIdentifier:", result_for_identifier as usize),
        ],
    );

    let constraint = runtime::class_named("SNTimeDurationConstraint");
    methods(
        constraint,
        &[
            ("initWithEnumeratedDurations:", constraint_init_enumerated as usize),
            ("initWithDurationRange:", constraint_init_range as usize),
            ("durationRange", constraint_duration_range as usize),
        ],
    );

    let classify = runtime::class_named("SNClassifySoundRequest");
    methods(
        classify,
        &[
            ("initWithMLModel:error:", classify_init_model as usize),
            ("initWithClassifierIdentifier:error:", classify_init_identifier as usize),
            ("windowDuration", classify_window_duration as usize),
            ("setWindowDuration:", classify_set_window_duration as usize),
        ],
    );

    let file_analyzer = runtime::class_named("SNAudioFileAnalyzer");
    methods(
        file_analyzer,
        &[
            ("initWithURL:error:", file_analyzer_init as usize),
            ("addRequest:withObserver:error:", analyzer_add_request as usize),
            ("removeRequest:", analyzer_remove_request as usize),
            ("removeAllRequests", analyzer_remove_all as usize),
            ("analyze", file_analyzer_analyze as usize),
            (
                "analyzeWithCompletionHandler:",
                file_analyzer_analyze_completion as usize,
            ),
            ("cancelAnalysis", file_analyzer_cancel as usize),
            ("dealloc", analyzer_dealloc as usize),
        ],
    );

    let stream_analyzer = runtime::class_named("SNAudioStreamAnalyzer");
    methods(
        stream_analyzer,
        &[
            ("initWithFormat:", stream_analyzer_init as usize),
            ("addRequest:withObserver:error:", analyzer_add_request as usize),
            ("removeRequest:", analyzer_remove_request as usize),
            ("removeAllRequests", analyzer_remove_all as usize),
            (
                "analyzeAudioBuffer:atAudioFramePosition:",
                stream_analyzer_analyze_buffer as usize,
            ),
            ("completeAnalysis", stream_analyzer_complete as usize),
            ("dealloc", analyzer_dealloc as usize),
        ],
    );
}

// ----- SoundAnalysis handlers -----

extern "C" fn result_time_range(this: Id, _: Sel) -> MediaTimeRange {
    MediaTimeRange {
        start: MediaTime {
            value: property_get(this, "startVal").unwrap_or(0) as i64,
            timescale: property_get(this, "startScale").unwrap_or(1) as i32,
            flags: 1,
            epoch: 0,
        },
        duration: MediaTime {
            value: property_get(this, "durVal").unwrap_or(0) as i64,
            timescale: property_get(this, "durScale").unwrap_or(1) as i32,
            flags: 1,
            epoch: 0,
        },
    }
}

extern "C" fn result_for_identifier(this: Id, _: Sel, identifier: Id) -> Id {
    if identifier == 0 {
        return 0;
    }
    let target = string::get(identifier);
    let list = property_get(this, "classifications").unwrap_or(0) as Id;
    for item in collections::array_items(list) {
        let name = property_get(item, "identifier").unwrap_or(0) as Id;
        if name != 0 && string::get(name) == target {
            return item;
        }
    }
    0
}

extern "C" fn constraint_init_enumerated(this: Id, _: Sel, durations: Id) -> Id {
    property_set(this, "type", 1);
    property_set_object(this, "enumeratedDurations", durations);
    this
}

extern "C" fn constraint_init_range(this: Id, _: Sel, range: MediaTimeRange) -> Id {
    property_set(this, "type", 2);
    property_set(this, "rangeStartVal", range.start.value as u64);
    property_set(this, "rangeStartScale", range.start.timescale as u64);
    property_set(this, "rangeDurVal", range.duration.value as u64);
    property_set(this, "rangeDurScale", range.duration.timescale as u64);
    this
}

extern "C" fn constraint_duration_range(this: Id, _: Sel) -> MediaTimeRange {
    MediaTimeRange {
        start: MediaTime {
            value: property_get(this, "rangeStartVal").unwrap_or(0) as i64,
            timescale: property_get(this, "rangeStartScale").unwrap_or(1) as i32,
            flags: 1,
            epoch: 0,
        },
        duration: MediaTime {
            value: property_get(this, "rangeDurVal").unwrap_or(1) as i64,
            timescale: property_get(this, "rangeDurScale").unwrap_or(1) as i32,
            flags: 1,
            epoch: 0,
        },
    }
}

extern "C" fn classify_init_model(this: Id, _: Sel, model: Id, error_out: *mut Id) -> Id {
    if model == 0 {
        if !error_out.is_null() {
            let error = counted::autorelease(extras::error(
                SOUND_ERROR_DOMAIN,
                SOUND_INVALID_MODEL_CODE,
                "MLModel is nil",
            ));
            unsafe { *error_out = error };
        }
        counted::release(this);
        return 0;
    }
    property_set_object(this, "mlModel", model);
    property_set(this, "winVal", 3);
    property_set(this, "winScale", 1);
    property_set_object(
        this,
        "knownClassifications",
        counted::autorelease(collections::array_from(&[])),
    );
    let constraint = counted::autorelease(runtime::alloc_instance(runtime::class_named(
        "SNTimeDurationConstraint",
    )));
    property_set_object(this, "windowDurationConstraint", constraint);
    this
}

extern "C" fn classify_init_identifier(this: Id, _: Sel, identifier: Id, error_out: *mut Id) -> Id {
    let name = if identifier != 0 {
        string::get(identifier)
    } else {
        String::new()
    };
    if name != SOUND_CLASSIFIER_VERSION_ONE {
        if !error_out.is_null() {
            let error = counted::autorelease(extras::error(
                SOUND_ERROR_DOMAIN,
                SOUND_INVALID_MODEL_CODE,
                "Unknown SoundAnalysis classifier identifier",
            ));
            unsafe { *error_out = error };
        }
        counted::release(this);
        return 0;
    }
    property_set(this, "isBuiltInClassifier", 1);
    property_set(this, "winVal", DEFAULT_WINDOW_SECONDS as u64);
    property_set(this, "winScale", 1);
    property_set(this, "overlapFactor", 0.5f64.to_bits());
    let labels: Vec<Id> = VERSION_ONE_CLASSIFICATIONS
        .iter()
        .map(|label| counted::autorelease(string::make(label)))
        .collect();
    property_set_object(
        this,
        "knownClassifications",
        counted::autorelease(collections::array_from(&labels)),
    );
    let constraint = counted::autorelease(runtime::alloc_instance(runtime::class_named(
        "SNTimeDurationConstraint",
    )));
    let range = MediaTimeRange {
        start: MediaTime {
            value: VERSION_ONE_MIN_WINDOW_SAMPLES,
            timescale: VERSION_ONE_TIMESCALE,
            flags: 1,
            epoch: 0,
        },
        duration: MediaTime {
            value: VERSION_ONE_WINDOW_RANGE_SAMPLES,
            timescale: VERSION_ONE_TIMESCALE,
            flags: 1,
            epoch: 0,
        },
    };
    constraint_init_range(constraint, 0, range);
    property_set_object(this, "windowDurationConstraint", constraint);
    this
}

extern "C" fn classify_window_duration(this: Id, _: Sel) -> MediaTime {
    MediaTime {
        value: property_get(this, "winVal").unwrap_or(DEFAULT_WINDOW_SECONDS as u64) as i64,
        timescale: property_get(this, "winScale").unwrap_or(1) as i32,
        flags: 1,
        epoch: 0,
    }
}

extern "C" fn classify_set_window_duration(this: Id, _: Sel, duration: MediaTime) {
    property_set(this, "winVal", duration.value as u64);
    property_set(this, "winScale", duration.timescale as u64);
}

extern "C" fn file_analyzer_init(this: Id, _: Sel, url: Id, error_out: *mut Id) -> Id {
    let path = if url != 0 {
        string::get(runtime::send(url, "path", &[]))
    } else {
        String::new()
    };
    let valid = match std::fs::metadata(&path) {
        Ok(meta) => meta.is_file() && meta.len() <= MAX_ANALYZER_FILE_BYTES,
        Err(_) => false,
    };
    if path.is_empty() || !valid {
        if !error_out.is_null() {
            let error = counted::autorelease(extras::error(
                SOUND_ERROR_DOMAIN,
                SOUND_INVALID_FILE_CODE,
                "Audio file is missing or invalid",
            ));
            unsafe { *error_out = error };
        }
        counted::release(this);
        return 0;
    }
    property_set_object(this, "fileURL", url);
    this
}

extern "C" fn stream_analyzer_init(this: Id, _: Sel, format: Id) -> Id {
    property_set_object(this, "format", format);
    this
}

fn release_bindings(bindings: Vec<RequestBinding>) {
    for binding in bindings {
        let request = binding.request;
        drop(binding);
        if request != 0 {
            counted::release(request);
        }
    }
}

extern "C" fn analyzer_dealloc(this: Id, _: Sel) {
    let removed = analyzer_requests().lock().unwrap().remove(&this);
    if let Some(bindings) = removed {
        release_bindings(bindings);
    }
    let selector = runtime::sel("dealloc");
    let base_class = runtime::class_named("NSObject");
    let implementation = {
        let mut state = runtime::lock();
        state.lookup(base_class, selector)
    };
    if let Some(function) = implementation {
        let dealloc: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(function) };
        dealloc(this, selector);
    }
}

extern "C" fn analyzer_add_request(this: Id, _: Sel, request: Id, observer: Id, error_out: *mut Id) -> bool {
    if request == 0 || observer == 0 {
        if !error_out.is_null() {
            let error = counted::autorelease(extras::error(
                SOUND_ERROR_DOMAIN,
                SOUND_OPERATION_FAILED_CODE,
                "Request and observer must be non-nil",
            ));
            unsafe { *error_out = error };
        }
        return false;
    }
    if property_get(request, "isBuiltInClassifier").unwrap_or(0) != 0 {
        if !error_out.is_null() {
            let error = counted::autorelease(extras::error(
                SOUND_ERROR_DOMAIN,
                SOUND_OPERATION_FAILED_CODE,
                "Built-in SoundAnalysis classifier model is unavailable on this device",
            ));
            unsafe { *error_out = error };
        }
        return false;
    }
    analyzer_requests()
        .lock()
        .unwrap()
        .entry(this)
        .or_default()
        .push(RequestBinding {
            request: counted::retain(request),
            observer: WeakObserver::new(observer),
        });
    true
}

extern "C" fn analyzer_remove_request(this: Id, _: Sel, request: Id) {
    let mut dropped = Vec::new();
    if let Some(list) = analyzer_requests().lock().unwrap().get_mut(&this) {
        let mut index = 0;
        while index < list.len() {
            if list[index].request == request {
                dropped.push(list.swap_remove(index));
            } else {
                index += 1;
            }
        }
    }
    release_bindings(dropped);
}

extern "C" fn analyzer_remove_all(this: Id, _: Sel) {
    if let Some(removed) = analyzer_requests().lock().unwrap().remove(&this) {
        release_bindings(removed);
    }
}

fn snapshot_live_pairs(analyzer: Id) -> Vec<(Id, Id)> {
    let mut store = analyzer_requests().lock().unwrap();
    let Some(list) = store.get_mut(&analyzer) else {
        return Vec::new();
    };
    let mut live = Vec::new();
    let mut expired = Vec::new();
    let mut index = 0;
    while index < list.len() {
        let observer = list[index].observer.load_retained();
        if observer == 0 {
            expired.push(list.swap_remove(index));
        } else {
            live.push((counted::retain(list[index].request), observer));
            index += 1;
        }
    }
    drop(store);
    release_bindings(expired);
    live
}

fn fail_all_observers(analyzer: Id, message: &str) {
    let pairs = snapshot_live_pairs(analyzer);
    for (request, observer) in pairs {
        if runtime::responds(observer, "request:didFailWithError:") {
            let error = counted::autorelease(extras::error(SOUND_ERROR_DOMAIN, SOUND_OPERATION_FAILED_CODE, message));
            runtime::send(observer, "request:didFailWithError:", &[request, error]);
        }
        counted::release(request);
        counted::release(observer);
    }
}

extern "C" fn file_analyzer_analyze(this: Id, _: Sel) {
    fail_all_observers(this, "Sound classification analysis is unavailable on this device");
}

extern "C" fn file_analyzer_analyze_completion(this: Id, _: Sel, completion: usize) {
    let kept_this = counted::retain(this);
    let copied = if completion != 0 {
        block_copy(completion as *mut BlockHeader) as usize
    } else {
        0
    };
    done_blocks::run(0, move || {
        fail_all_observers(kept_this, "Sound classification analysis is unavailable on this device");
        if copied != 0 {
            let invoke = unsafe { (*(copied as *const BlockHeader)).invoke };
            if invoke != 0 {
                let block: extern "C" fn(usize, bool) = unsafe { std::mem::transmute(invoke) };
                block(copied, false);
            }
            block_release(copied as *mut BlockHeader);
        }
        counted::release(kept_this);
    });
}

extern "C" fn file_analyzer_cancel(_: Id, _: Sel) {}

extern "C" fn stream_analyzer_analyze_buffer(_: Id, _: Sel, _buffer: Id, _frame_position: i64) {}

extern "C" fn stream_analyzer_complete(this: Id, _: Sel) {
    fail_all_observers(this, "Sound stream analysis is unavailable on this device");
}
