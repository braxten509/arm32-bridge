//! Network framework connection establishment, resolution, and data-transfer reports.
//!
//! Used by `super::register` to expose `nw_connection_access_establishment_report`,
//! `nw_connection_create_new_data_transfer_report`, `nw_establishment_report_*`,
//! `nw_resolution_report_*`, and `nw_data_transfer_report_*`.
//!
//! Uses `super::support`, `crate::apple::shared::counted`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach::BlockHeader`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `DataTransferReportState` and tables, `register`, cleanup helper, and
//! report C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use super::support::{copy_block, define_network_class, dispatch_closure, release_block};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

struct DataTransferReportState {
    started_at: Instant,
    duration_milliseconds: u64,
}

static ESTABLISHMENT_REPORT_CLASS: OnceLock<Class> = OnceLock::new();
static RESOLUTION_REPORT_CLASS: OnceLock<Class> = OnceLock::new();
static DATA_TRANSFER_REPORT_CLASS: OnceLock<Class> = OnceLock::new();

fn transfer_reports() -> &'static Mutex<HashMap<Id, DataTransferReportState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, DataTransferReportState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers connection establishment, resolution, and data-transfer report C functions.
pub(super) fn register(registry: &mut Registry) {
    ESTABLISHMENT_REPORT_CLASS
        .set(define_network_class("OS_nw_establishment_report"))
        .ok();
    RESOLUTION_REPORT_CLASS
        .set(define_network_class("OS_nw_resolution_report"))
        .ok();
    DATA_TRANSFER_REPORT_CLASS
        .set(define_network_class("OS_nw_data_transfer_report"))
        .ok();

    for (name, function) in [
        (
            "nw_connection_access_establishment_report",
            connection_access_establishment_report as usize,
        ),
        (
            "nw_connection_create_new_data_transfer_report",
            connection_create_data_transfer_report as usize,
        ),
        (
            "nw_establishment_report_get_duration_milliseconds",
            report_zero_u64 as usize,
        ),
        (
            "nw_establishment_report_get_attempt_started_after_milliseconds",
            report_zero_u64 as usize,
        ),
        (
            "nw_establishment_report_get_previous_attempt_count",
            report_zero_u32 as usize,
        ),
        ("nw_establishment_report_get_used_proxy", report_false as usize),
        ("nw_establishment_report_get_proxy_configured", report_false as usize),
        ("nw_establishment_report_copy_proxy_endpoint", report_zero_id as usize),
        (
            "nw_establishment_report_enumerate_resolution_reports",
            report_enumerate_noop as usize,
        ),
        (
            "nw_establishment_report_enumerate_protocols",
            report_enumerate_noop as usize,
        ),
        ("nw_resolution_report_get_source", resolution_source as usize),
        ("nw_resolution_report_get_milliseconds", report_zero_u64 as usize),
        ("nw_resolution_report_get_endpoint_count", report_zero_u32 as usize),
        ("nw_resolution_report_copy_successful_endpoint", report_zero_id as usize),
        ("nw_resolution_report_copy_preferred_endpoint", report_zero_id as usize),
        ("nw_resolution_report_get_protocol", resolution_protocol as usize),
        ("nw_data_transfer_report_collect", transfer_report_collect as usize),
        (
            "nw_data_transfer_report_get_duration_milliseconds",
            transfer_report_duration as usize,
        ),
        ("nw_data_transfer_report_get_path_count", report_zero_u32 as usize),
        (
            "nw_data_transfer_report_copy_path_interface",
            transfer_report_copy_interface as usize,
        ),
        (
            "nw_data_transfer_report_get_path_radio_type",
            transfer_report_radio_type as usize,
        ),
        (
            "nw_data_transfer_report_get_received_ip_packet_count",
            transfer_report_zero_u64 as usize,
        ),
        (
            "nw_data_transfer_report_get_sent_ip_packet_count",
            transfer_report_zero_u64 as usize,
        ),
        (
            "nw_data_transfer_report_get_received_transport_byte_count",
            transfer_report_zero_u64 as usize,
        ),
        (
            "nw_data_transfer_report_get_received_transport_duplicate_byte_count",
            transfer_report_zero_u64 as usize,
        ),
        (
            "nw_data_transfer_report_get_received_transport_out_of_order_byte_count",
            transfer_report_zero_u64 as usize,
        ),
        (
            "nw_data_transfer_report_get_sent_transport_byte_count",
            transfer_report_zero_u64 as usize,
        ),
        (
            "nw_data_transfer_report_get_sent_transport_retransmitted_byte_count",
            transfer_report_zero_u64 as usize,
        ),
        (
            "nw_data_transfer_report_get_transport_smoothed_rtt_milliseconds",
            transfer_report_zero_u64 as usize,
        ),
        (
            "nw_data_transfer_report_get_transport_minimum_rtt_milliseconds",
            transfer_report_zero_u64 as usize,
        ),
        (
            "nw_data_transfer_report_get_transport_rtt_variance",
            transfer_report_zero_u64 as usize,
        ),
        (
            "nw_data_transfer_report_get_received_application_byte_count",
            transfer_report_zero_u64 as usize,
        ),
        (
            "nw_data_transfer_report_get_sent_application_byte_count",
            transfer_report_zero_u64 as usize,
        ),
    ] {
        registry.function(name, function);
    }
}

fn clean_up_transfer_report(object_id: Id) {
    transfer_reports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    runtime::object_finished(object_id);
}

extern "C" fn connection_access_establishment_report(_connection: Id, queue: usize, completion: usize) {
    if completion == 0 {
        return;
    }
    let Some(&class) = ESTABLISHMENT_REPORT_CLASS.get() else {
        return;
    };
    let report = runtime::alloc_instance(class);
    counted::track(report, runtime::object_finished);
    let copied = copy_block(completion);
    dispatch_closure(queue, move || {
        let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*(copied as *const BlockHeader)).invoke) };
        invoke(copied, report);
        counted::release(report);
        release_block(copied);
    });
}

extern "C" fn connection_create_data_transfer_report(_connection: Id) -> Id {
    let Some(&class) = DATA_TRANSFER_REPORT_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    transfer_reports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            DataTransferReportState {
                started_at: Instant::now(),
                duration_milliseconds: 0,
            },
        );
    counted::track(object_id, clean_up_transfer_report);
    object_id
}

extern "C" fn report_zero_u64(_report: Id) -> u64 {
    0
}

extern "C" fn report_zero_u32(_report: Id) -> u32 {
    0
}

extern "C" fn report_false(_report: Id) -> bool {
    false
}

extern "C" fn report_zero_id(_report: Id) -> Id {
    0
}

extern "C" fn report_enumerate_noop(_report: Id, _block: usize) {}

extern "C" fn resolution_source(_report: Id) -> i32 {
    1
}

extern "C" fn resolution_protocol(_report: Id) -> i32 {
    0
}

extern "C" fn transfer_report_collect(report: Id, queue: usize, completion: usize) {
    if report != 0 {
        if let Some(state) = transfer_reports()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_mut(&report)
        {
            state.duration_milliseconds = state.started_at.elapsed().as_millis() as u64;
        }
    }
    if completion == 0 {
        return;
    }
    let copied = copy_block(completion);
    if report != 0 {
        counted::retain(report);
    }
    dispatch_closure(queue, move || {
        let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*(copied as *const BlockHeader)).invoke) };
        invoke(copied, report);
        if report != 0 {
            counted::release(report);
        }
        release_block(copied);
    });
}

extern "C" fn transfer_report_duration(report: Id) -> u64 {
    transfer_reports()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&report)
        .map_or(0, |state| state.duration_milliseconds)
}

extern "C" fn transfer_report_copy_interface(_report: Id, _path_index: u32) -> Id {
    0
}

extern "C" fn transfer_report_radio_type(_report: Id, _path_index: u32) -> i32 {
    0
}

extern "C" fn transfer_report_zero_u64(_report: Id, _path_index: u32) -> u64 {
    0
}
