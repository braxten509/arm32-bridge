//! MetricKit (`MXMetricManager`, `MXDiagnosticPayload`, `MXDiagnostic` hierarchy, `MXMetricPayload`).
//!
//! Used by `super::register`. Provides the shared `MXMetricManager` singleton, subscriber tracking,
//! and `os_log_t` handles for `+makeLogHandleWithCategory:`.
//!
//! Also provides the MetricKit model classes (`MXMetaData`, `MXCallStackTree`, `MXDiagnostic`,
//! `MXDiagnosticPayload`, `MXCrashDiagnostic`, `MXHangDiagnostic`, `MXCPUExceptionDiagnostic`,
//! `MXDiskWriteExceptionDiagnostic`, `MXAppLaunchDiagnostic`, and `MXMetricPayload`).
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted, object,
//! properties, stubs}`, `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: constants and subscriber list, `register`, `MXMetricManager` methods,
//! and MetricKit payload/diagnostic class registration and serialization helpers.

use std::ffi::CString;
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::game_objects::note_named;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols;

const METRIC_LOG_SUBSYSTEM: &str = "com.apple.metrickit";
const OBJECT_SIZE: usize = 8;

static SUBSCRIBERS: Mutex<Vec<Id>> = Mutex::new(Vec::new());

/// Registers `MXMetricManager` and all MetricKit diagnostic/metric payload classes.
pub(super) fn register() {
    let manager = define_class("MXMetricManager", "NSObject", OBJECT_SIZE);
    class_methods(
        manager,
        &[
            ("sharedManager", shared_manager as usize),
            ("makeLogHandleWithCategory:", make_log_handle as usize),
        ],
    );
    methods(
        manager,
        &[
            ("pastPayloads", empty_payloads as usize),
            ("pastDiagnosticPayloads", empty_payloads as usize),
            ("addSubscriber:", add_subscriber as usize),
            ("removeSubscriber:", remove_subscriber as usize),
        ],
    );
    register_model_classes();
}

fn register_model_classes() {
    let metadata = define_class("MXMetaData", "NSObject", OBJECT_SIZE);
    add_secure_coding(metadata);
    methods(
        metadata,
        &[
            ("regionFormat", metadata_region_format as usize),
            ("osVersion", metadata_os_version as usize),
            ("deviceType", metadata_device_type as usize),
            ("applicationBuildVersion", metadata_build_version as usize),
            ("platformArchitecture", metadata_architecture as usize),
            ("bundleIdentifier", metadata_bundle_identifier as usize),
            ("lowPowerModeEnabled", stubs::return_false as usize),
            ("isTestFlightApp", stubs::return_false as usize),
            ("pid", metadata_pid as usize),
            ("dictionaryRepresentation", metadata_dictionary as usize),
            ("DictionaryRepresentation", metadata_dictionary as usize),
            ("JSONRepresentation", json_from_dictionary as usize),
        ],
    );

    let call_stack_tree = define_class("MXCallStackTree", "NSObject", OBJECT_SIZE);
    add_secure_coding(call_stack_tree);
    methods(call_stack_tree, &[("JSONRepresentation", empty_json_object as usize)]);

    let diagnostic = define_class("MXDiagnostic", "NSObject", OBJECT_SIZE);
    add_secure_coding(diagnostic);
    methods(
        diagnostic,
        &[
            ("metaData", diagnostic_metadata as usize),
            ("applicationVersion", diagnostic_app_version as usize),
            ("signpostData", stubs::return_nil as usize),
            ("dictionaryRepresentation", diagnostic_dictionary as usize),
            ("JSONRepresentation", json_from_dictionary as usize),
        ],
    );

    let crash = define_class("MXCrashDiagnostic", "MXDiagnostic", OBJECT_SIZE);
    methods(
        crash,
        &[
            ("callStackTree", diagnostic_call_stack as usize),
            ("terminationReason", crash_termination_reason as usize),
            ("virtualMemoryRegionInfo", crash_vm_region_info as usize),
            ("exceptionType", crash_exception_type as usize),
            ("exceptionCode", crash_exception_code as usize),
            ("signal", crash_signal as usize),
            ("exceptionReason", crash_exception_reason as usize),
        ],
    );

    let hang = define_class("MXHangDiagnostic", "MXDiagnostic", OBJECT_SIZE);
    methods(
        hang,
        &[
            ("callStackTree", diagnostic_call_stack as usize),
            ("hangDuration", hang_duration as usize),
        ],
    );

    let cpu_exception = define_class("MXCPUExceptionDiagnostic", "MXDiagnostic", OBJECT_SIZE);
    methods(
        cpu_exception,
        &[
            ("callStackTree", diagnostic_call_stack as usize),
            ("totalCPUTime", cpu_total_time as usize),
            ("totalSampledTime", cpu_sampled_time as usize),
        ],
    );

    let disk_write = define_class("MXDiskWriteExceptionDiagnostic", "MXDiagnostic", OBJECT_SIZE);
    methods(
        disk_write,
        &[
            ("callStackTree", diagnostic_call_stack as usize),
            ("totalWritesCaused", disk_total_writes as usize),
        ],
    );

    let app_launch = define_class("MXAppLaunchDiagnostic", "MXDiagnostic", OBJECT_SIZE);
    methods(
        app_launch,
        &[
            ("callStackTree", diagnostic_call_stack as usize),
            ("launchDuration", launch_duration as usize),
        ],
    );

    let diagnostic_payload = define_class("MXDiagnosticPayload", "NSObject", OBJECT_SIZE);
    add_secure_coding(diagnostic_payload);
    methods(
        diagnostic_payload,
        &[
            ("timeStampBegin", payload_begin as usize),
            ("timeStampEnd", payload_end as usize),
            ("crashDiagnostics", payload_crash_diagnostics as usize),
            ("hangDiagnostics", payload_hang_diagnostics as usize),
            ("cpuExceptionDiagnostics", payload_cpu_diagnostics as usize),
            ("diskWriteExceptionDiagnostics", payload_disk_diagnostics as usize),
            ("appLaunchDiagnostics", payload_launch_diagnostics as usize),
            ("dictionaryRepresentation", diagnostic_payload_dictionary as usize),
            ("JSONRepresentation", json_from_dictionary as usize),
        ],
    );

    let metric_payload = define_class("MXMetricPayload", "NSObject", OBJECT_SIZE);
    add_secure_coding(metric_payload);
    methods(
        metric_payload,
        &[
            ("latestApplicationVersion", diagnostic_app_version as usize),
            ("animationMetrics", stubs::return_nil as usize),
            ("applicationExitMetrics", stubs::return_nil as usize),
            ("applicationLaunchMetrics", stubs::return_nil as usize),
            ("applicationResponsivenessMetrics", stubs::return_nil as usize),
            ("applicationTimeMetrics", stubs::return_nil as usize),
            ("cellularConditionMetrics", stubs::return_nil as usize),
            ("cpuMetrics", stubs::return_nil as usize),
            ("diskIOMetrics", stubs::return_nil as usize),
            ("diskSpaceUsageMetrics", stubs::return_nil as usize),
            ("displayMetrics", stubs::return_nil as usize),
            ("gpuMetrics", stubs::return_nil as usize),
            ("locationActivityMetrics", stubs::return_nil as usize),
            ("memoryMetrics", stubs::return_nil as usize),
            ("networkTransferMetrics", stubs::return_nil as usize),
            ("signpostMetrics", stubs::return_nil as usize),
            ("DictionaryRepresentation", metric_payload_dictionary as usize),
            (
                "includesMultipleApplicationVersions",
                payload_multiple_versions as usize,
            ),
            ("timeStampBegin", payload_begin as usize),
            ("timeStampEnd", payload_end as usize),
            ("metaData", diagnostic_metadata as usize),
            ("dictionaryRepresentation", metric_payload_dictionary as usize),
            ("JSONRepresentation", json_from_dictionary as usize),
        ],
    );
}

fn add_secure_coding(class: Class) {
    class_methods(class, &[("supportsSecureCoding", stubs::return_true as usize)]);
    methods(
        class,
        &[
            ("encodeWithCoder:", encode_empty_coder as usize),
            ("initWithCoder:", init_with_coder as usize),
        ],
    );
}

extern "C" fn shared_manager(_: Class, _: Sel) -> Id {
    static INSTANCE: OnceLock<Id> = OnceLock::new();
    *INSTANCE.get_or_init(|| runtime::alloc_instance(runtime::class_named("MXMetricManager")))
}

extern "C" fn make_log_handle(_: Class, _: Sel, category: Id) -> Id {
    let category_text = if category == 0 {
        String::new()
    } else {
        string::get(category)
    };
    let Some((address, _)) = symbols::lookup("os_log_create") else {
        return 0;
    };
    let Ok(subsystem_name) = CString::new(METRIC_LOG_SUBSYSTEM) else {
        return 0;
    };
    let Ok(category_name) = CString::new(category_text) else {
        return 0;
    };
    let create: extern "C" fn(*const libc::c_char, *const libc::c_char) -> Id = unsafe { std::mem::transmute(address) };
    create(subsystem_name.as_ptr(), category_name.as_ptr())
}

extern "C" fn empty_payloads(_this: Id, _: Sel) -> Id {
    collections::array_from(&[])
}

extern "C" fn add_subscriber(_this: Id, _: Sel, subscriber: Id) {
    if subscriber == 0 {
        return;
    }
    note_named(subscriber);
    let mut list = SUBSCRIBERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !list.contains(&subscriber) {
        list.push(subscriber);
    }
}

extern "C" fn remove_subscriber(_this: Id, _: Sel, subscriber: Id) {
    note_named(subscriber);
    let mut list = SUBSCRIBERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    list.retain(|&existing| existing != subscriber);
}

// ----- MetricKit model methods -----

fn stored_or_default_string(this: Id, key: &'static str, fallback: &str) -> Id {
    let existing = property_get(this, key).unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let created = string::make(fallback);
    property_set_object(this, key, created);
    counted::release(created);
    created
}

fn stored_object(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

fn stored_or_date(this: Id, key: &'static str) -> Id {
    let existing = stored_object(this, key);
    if existing != 0 {
        return existing;
    }
    let now = runtime::send(runtime::class_named("NSDate"), "date", &[]);
    property_set_object(this, key, now);
    now
}

extern "C" fn metadata_region_format(this: Id, _: Sel) -> Id {
    stored_or_default_string(this, "regionFormat", "US")
}

extern "C" fn metadata_os_version(this: Id, _: Sel) -> Id {
    stored_or_default_string(this, "osVersion", "iPhone OS 18.0")
}

extern "C" fn metadata_device_type(this: Id, _: Sel) -> Id {
    stored_or_default_string(this, "deviceType", "iPhone16,1")
}

extern "C" fn metadata_build_version(this: Id, _: Sel) -> Id {
    stored_or_default_string(this, "applicationBuildVersion", "1")
}

extern "C" fn metadata_architecture(this: Id, _: Sel) -> Id {
    stored_or_default_string(this, "platformArchitecture", "arm64")
}

extern "C" fn metadata_bundle_identifier(this: Id, _: Sel) -> Id {
    let main = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    let fallback = if main != 0 {
        let identifier = runtime::send(main, "bundleIdentifier", &[]);
        if identifier != 0 {
            string::get(identifier)
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    stored_or_default_string(this, "bundleIdentifier", &fallback)
}

extern "C" fn metadata_pid(_this: Id, _: Sel) -> i32 {
    unsafe { libc::getpid() }
}

extern "C" fn metadata_dictionary(this: Id, _: Sel) -> Id {
    collections::dictionary_from(&[
        (string::hand_out("regionFormat"), metadata_region_format(this, 0)),
        (string::hand_out("osVersion"), metadata_os_version(this, 0)),
        (string::hand_out("deviceType"), metadata_device_type(this, 0)),
        (string::hand_out("appBuildVersion"), metadata_build_version(this, 0)),
        (string::hand_out("platformArchitecture"), metadata_architecture(this, 0)),
    ])
}

extern "C" fn diagnostic_metadata(this: Id, _: Sel) -> Id {
    let existing = stored_object(this, "metaData");
    if existing != 0 {
        return existing;
    }
    let created = runtime::alloc_instance(runtime::class_named("MXMetaData"));
    property_set_object(this, "metaData", created);
    counted::release(created);
    created
}

extern "C" fn diagnostic_app_version(this: Id, _: Sel) -> Id {
    stored_or_default_string(this, "applicationVersion", "1.0")
}

extern "C" fn diagnostic_call_stack(this: Id, _: Sel) -> Id {
    let existing = stored_object(this, "callStackTree");
    if existing != 0 {
        return existing;
    }
    let created = runtime::alloc_instance(runtime::class_named("MXCallStackTree"));
    property_set_object(this, "callStackTree", created);
    counted::release(created);
    created
}

extern "C" fn diagnostic_dictionary(this: Id, _: Sel) -> Id {
    let metadata = diagnostic_metadata(this, 0);
    let metadata_dict = runtime::send(metadata, "dictionaryRepresentation", &[]);
    collections::dictionary_from(&[
        (string::hand_out("version"), string::hand_out("1.0.0")),
        (string::hand_out("diagnosticMetaData"), metadata_dict),
    ])
}

extern "C" fn crash_termination_reason(this: Id, _: Sel) -> Id {
    stored_object(this, "terminationReason")
}

extern "C" fn crash_vm_region_info(this: Id, _: Sel) -> Id {
    stored_object(this, "virtualMemoryRegionInfo")
}

extern "C" fn crash_exception_type(this: Id, _: Sel) -> Id {
    stored_object(this, "exceptionType")
}

extern "C" fn crash_exception_code(this: Id, _: Sel) -> Id {
    stored_object(this, "exceptionCode")
}

extern "C" fn crash_signal(this: Id, _: Sel) -> Id {
    stored_object(this, "signal")
}

extern "C" fn crash_exception_reason(this: Id, _: Sel) -> Id {
    stored_object(this, "exceptionReason")
}

extern "C" fn hang_duration(this: Id, _: Sel) -> Id {
    stored_object(this, "hangDuration")
}

extern "C" fn cpu_total_time(this: Id, _: Sel) -> Id {
    stored_object(this, "totalCPUTime")
}

extern "C" fn cpu_sampled_time(this: Id, _: Sel) -> Id {
    stored_object(this, "totalSampledTime")
}

extern "C" fn disk_total_writes(this: Id, _: Sel) -> Id {
    stored_object(this, "totalWritesCaused")
}

extern "C" fn launch_duration(this: Id, _: Sel) -> Id {
    stored_object(this, "launchDuration")
}

extern "C" fn payload_begin(this: Id, _: Sel) -> Id {
    stored_or_date(this, "timeStampBegin")
}

extern "C" fn payload_end(this: Id, _: Sel) -> Id {
    stored_or_date(this, "timeStampEnd")
}

extern "C" fn payload_crash_diagnostics(this: Id, _: Sel) -> Id {
    stored_object(this, "crashDiagnostics")
}

extern "C" fn payload_hang_diagnostics(this: Id, _: Sel) -> Id {
    stored_object(this, "hangDiagnostics")
}

extern "C" fn payload_cpu_diagnostics(this: Id, _: Sel) -> Id {
    stored_object(this, "cpuExceptionDiagnostics")
}

extern "C" fn payload_disk_diagnostics(this: Id, _: Sel) -> Id {
    stored_object(this, "diskWriteExceptionDiagnostics")
}

extern "C" fn payload_launch_diagnostics(this: Id, _: Sel) -> Id {
    stored_object(this, "appLaunchDiagnostics")
}

extern "C" fn payload_multiple_versions(this: Id, _: Sel) -> bool {
    property_get(this, "includesMultipleApplicationVersions").unwrap_or(0) != 0
}

extern "C" fn diagnostic_payload_dictionary(this: Id, _: Sel) -> Id {
    let mut pairs = Vec::new();
    for (key, value) in [
        ("crashDiagnostics", payload_crash_diagnostics(this, 0)),
        ("hangDiagnostics", payload_hang_diagnostics(this, 0)),
        ("cpuExceptionDiagnostics", payload_cpu_diagnostics(this, 0)),
        ("diskWriteExceptionDiagnostics", payload_disk_diagnostics(this, 0)),
        ("appLaunchDiagnostics", payload_launch_diagnostics(this, 0)),
    ] {
        if value != 0 {
            pairs.push((string::hand_out(key), value));
        }
    }
    collections::dictionary_from(&pairs)
}

extern "C" fn metric_payload_dictionary(this: Id, _: Sel) -> Id {
    let metadata = diagnostic_metadata(this, 0);
    let metadata_dict = runtime::send(metadata, "dictionaryRepresentation", &[]);
    collections::dictionary_from(&[
        (string::hand_out("appVersion"), diagnostic_app_version(this, 0)),
        (string::hand_out("metaData"), metadata_dict),
    ])
}

extern "C" fn json_from_dictionary(this: Id, _: Sel) -> Id {
    let dictionary = runtime::send(this, "dictionaryRepresentation", &[]);
    if dictionary == 0 {
        return empty_json_object(this, 0);
    }
    let json_class = runtime::class_named("NSJSONSerialization");
    let data = runtime::send(json_class, "dataWithJSONObject:options:error:", &[dictionary, 0, 0]);
    if data == 0 {
        empty_json_object(this, 0)
    } else {
        data
    }
}

extern "C" fn empty_json_object(_this: Id, _: Sel) -> Id {
    counted::autorelease(crate::apple::core_data::data::make(b"{}"))
}

extern "C" fn encode_empty_coder(this: Id, _: Sel, coder: Id) {
    if coder == 0 {
        return;
    }
    let version = diagnostic_app_version(this, 0);
    if version != 0 {
        runtime::send(
            coder,
            "encodeObject:forKey:",
            &[version, string::hand_out("applicationVersion")],
        );
    }
    let multiple = payload_multiple_versions(this, 0);
    property_set(this, "encoded", u64::from(multiple));
}

extern "C" fn init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    if coder != 0 {
        let version = runtime::send(
            coder,
            "decodeObjectOfClass:forKey:",
            &[runtime::class_named("NSString"), string::hand_out("applicationVersion")],
        );
        if version != 0 {
            property_set_object(this, "applicationVersion", version);
        }
    }
    this
}
