//! `NSURLSessionTaskMetrics` and `NSURLSessionTaskTransactionMetrics`: how a task's load went.
//!
//! Used by `super::register`, and by `super::session` and `super::stream_task` when a task starts
//! and ends. Only the times and counts that are really known are filled in; the connection
//! details (name lookup, connect, TLS, addresses) stay nil, as Apple allows.
//!
//! Uses `crate::apple::core_data::{collections, data, string}`, `crate::apple::services::extras`,
//! `crate::apple::shared::{object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: getter macros, `register`, noting the start, and building and
//! delivering the metrics.

use crate::apple::core_data::{collections, data, string};
use crate::apple::services::extras;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_new, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const START_KEY: &str = "metricsStartTime";
const COLLECTED_MESSAGE: &str = "URLSession:task:didFinishCollectingMetrics:";
/// `NSURLSessionTaskMetricsResourceFetchTypeNetworkLoad`.
const FETCH_TYPE_NETWORK_LOAD: u64 = 1;
const PROTOCOL_NAME: &str = "http/1.1";

/// A getter for a stored object (nil when never set).
macro_rules! held_object {
    ($function:ident, $key:literal) => {
        extern "C" fn $function(this: Id, _: Sel) -> Id {
            property_get(this, $key).unwrap_or(0) as Id
        }
    };
}

/// A getter for a stored number or `BOOL` (0 when never set).
macro_rules! held_number {
    ($function:ident, $key:literal) => {
        extern "C" fn $function(this: Id, _: Sel) -> u64 {
            property_get(this, $key).unwrap_or(0)
        }
    };
}

held_object!(transactions, "metricsTransactions");
held_object!(task_interval, "metricsInterval");
held_number!(redirect_count, "metricsRedirects");

held_object!(request, "metricsRequest");
held_object!(response, "metricsResponse");
held_object!(fetch_start, "metricsFetchStart");
held_object!(request_start, "metricsRequestStart");
held_object!(request_end, "metricsRequestEnd");
held_object!(response_start, "metricsResponseStart");
held_object!(response_end, "metricsResponseEnd");
held_object!(protocol_name, "metricsProtocol");
held_number!(fetch_type, "metricsFetchType");
held_number!(body_sent, "metricsBodySent");
held_number!(body_received, "metricsBodyReceived");

/// Connection details that are not measured here.
extern "C" fn not_measured(_: Id, _: Sel) -> u64 {
    0
}

/// Registers both metrics classes.
pub(super) fn register() {
    let task = define_class("NSURLSessionTaskMetrics", "NSObject", INSTANCE_SIZE);
    methods(
        task,
        &[
            ("transactionMetrics", transactions as usize),
            ("taskInterval", task_interval as usize),
            ("redirectCount", redirect_count as usize),
        ],
    );
    let transaction = define_class("NSURLSessionTaskTransactionMetrics", "NSObject", INSTANCE_SIZE);
    methods(
        transaction,
        &[
            ("request", request as usize),
            ("response", response as usize),
            ("fetchStartDate", fetch_start as usize),
            ("requestStartDate", request_start as usize),
            ("requestEndDate", request_end as usize),
            ("responseStartDate", response_start as usize),
            ("responseEndDate", response_end as usize),
            ("networkProtocolName", protocol_name as usize),
            ("resourceFetchType", fetch_type as usize),
            ("countOfRequestBodyBytesSent", body_sent as usize),
            ("countOfRequestBodyBytesBeforeEncoding", body_sent as usize),
            ("countOfResponseBodyBytesReceived", body_received as usize),
            ("countOfResponseBodyBytesAfterDecoding", body_received as usize),
        ],
    );
    let unmeasured = [
        "domainLookupStartDate",
        "domainLookupEndDate",
        "connectStartDate",
        "connectEndDate",
        "secureConnectionStartDate",
        "secureConnectionEndDate",
        "localAddress",
        "localPort",
        "remoteAddress",
        "remotePort",
        "negotiatedTLSProtocolVersion",
        "negotiatedTLSCipherSuite",
        "isProxyConnection",
        "isReusedConnection",
        "isCellular",
        "isExpensive",
        "isConstrained",
        "isMultipath",
        "domainResolutionProtocol",
        "countOfRequestHeaderBytesSent",
        "countOfResponseHeaderBytesReceived",
    ]
    .map(|name| (name, not_measured as usize));
    methods(transaction, &unmeasured);
}

/// Records when the task was started.
pub(super) fn note_start(task: Id) {
    property_set(task, START_KEY, extras::now_since_2001().to_bits());
}

/// Hands the session's delegate the metrics of a finished task, if it wants them.
pub(super) fn report(session: Id, task: Id) {
    let delegate = property_get(session, "delegate").unwrap_or(0) as Id;
    if delegate == 0 || !runtime::responds(delegate, COLLECTED_MESSAGE) {
        return;
    }
    let metrics = collect(task);
    runtime::send(delegate, COLLECTED_MESSAGE, &[session, task, metrics]);
}

fn collect(task: Id) -> Id {
    let now = extras::now_since_2001();
    let start = property_get(task, START_KEY).map_or(now, f64::from_bits);
    let end = now.max(start);
    let (start_date, end_date) = (extras::date(start), extras::date(end));
    let request = runtime::send(task, "originalRequest", &[]);
    let response = runtime::send(task, "response", &[]);
    let body = match request {
        0 => 0,
        request => runtime::send(request, "HTTPBody", &[]),
    };
    let sent = if body == 0 { 0 } else { data::bytes(body).len() as u64 };
    let received = runtime::send(task, "countOfBytesReceived", &[]) as u64;

    let transaction = runtime::alloc_instance(runtime::class_named("NSURLSessionTaskTransactionMetrics"));
    property_set_object(transaction, "metricsRequest", request);
    property_set_object(transaction, "metricsFetchStart", start_date);
    property_set_object(transaction, "metricsRequestStart", start_date);
    property_set(transaction, "metricsFetchType", FETCH_TYPE_NETWORK_LOAD);
    if response != 0 {
        property_set_object(transaction, "metricsResponse", response);
        property_set_object(transaction, "metricsRequestEnd", start_date);
        property_set_object(transaction, "metricsResponseStart", end_date);
        property_set_object(transaction, "metricsResponseEnd", end_date);
        property_set_object(transaction, "metricsProtocol", string::hand_out(PROTOCOL_NAME));
        property_set(transaction, "metricsBodySent", sent);
        property_set(transaction, "metricsBodyReceived", received);
    }

    let interval = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSDateInterval")),
        "initWithStartDate:endDate:",
        &[start_date, end_date],
    );
    let metrics = runtime::alloc_instance(runtime::class_named("NSURLSessionTaskMetrics"));
    property_set_new(metrics, "metricsTransactions", collections::array_from(&[transaction]));
    property_set_new(metrics, "metricsInterval", interval);
    metrics
}
