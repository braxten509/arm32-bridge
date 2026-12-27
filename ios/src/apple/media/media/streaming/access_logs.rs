//! `AVPlayerItemAccessLog`, `AVPlayerItemErrorLog`, their events, and streaming preferences.
//!
//! Used by `super::{hls_player, mod}` to record real HLS and progressive HTTP transfer metrics,
//! bitrate switches, stalls, and HTTP/network errors on `AVPlayerItem` and expose them through
//! Apple's public access/error log classes and notifications.
//!
//! Uses `crate::apple::core_data::{collections, foundation, run_loop, string}`,
//! `crate::apple::graphics::geometry::Size`, `crate::apple::shared`, `runtime`, and `symbols`.
//!
//! Main parts, in order: Rust event records, per-item log tables, `register`, recording helpers,
//! `AVPlayerItem` streaming preference handlers, and access/error log Objective-C handlers.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple::core_data::{collections, data, foundation, run_loop, string};
use crate::apple::graphics::geometry::Size;
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

const NS_UTF8_STRING_ENCODING: usize = 4;

pub(super) const NOTIFY_NEW_ACCESS_LOG: &str = "AVPlayerItemNewAccessLogEntryNotification";
pub(super) const NOTIFY_NEW_ERROR_LOG: &str = "AVPlayerItemNewErrorLogEntryNotification";
pub(super) const NOTIFY_PLAYBACK_STALLED: &str = "AVPlayerItemPlaybackStalledNotification";

/// Metrics snapshot captured for one `AVPlayerItemAccessLogEvent`.
#[derive(Clone, Debug)]
pub(super) struct AccessEventRecord {
    pub(super) media_requests: isize,
    pub(super) segments_downloaded: isize,
    pub(super) start_timestamp: f64,
    pub(super) uri: String,
    pub(super) server_address: String,
    pub(super) server_address_changes: isize,
    pub(super) session_id: String,
    pub(super) start_offset: f64,
    pub(super) segments_downloaded_duration: f64,
    pub(super) duration_watched: f64,
    pub(super) stalls: isize,
    pub(super) bytes_transferred: i64,
    pub(super) transfer_duration: f64,
    pub(super) observed_bitrate: f64,
    pub(super) observed_max_bitrate: f64,
    pub(super) observed_min_bitrate: f64,
    pub(super) observed_bitrate_stddev: f64,
    pub(super) indicated_bitrate: f64,
    pub(super) indicated_average_bitrate: f64,
    pub(super) average_video_bitrate: f64,
    pub(super) average_audio_bitrate: f64,
    pub(super) dropped_video_frames: isize,
    pub(super) startup_time: f64,
    pub(super) download_overdue: isize,
    pub(super) switch_bitrate: f64,
    pub(super) playback_type: String,
}

/// Failure snapshot captured for one `AVPlayerItemErrorLogEvent`.
#[derive(Clone, Debug)]
pub(super) struct ErrorEventRecord {
    pub(super) timestamp: f64,
    pub(super) uri: String,
    pub(super) server_address: String,
    pub(super) session_id: String,
    pub(super) status_code: isize,
    pub(super) domain: String,
    pub(super) comment: String,
    pub(super) headers: Vec<(String, String)>,
}

/// Streaming preferences configured on an `AVPlayerItem`.
#[derive(Clone, Copy, Debug)]
pub(super) struct ItemStreamPreferences {
    pub(super) peak_bitrate: f64,
    pub(super) max_resolution: Size,
    pub(super) forward_buffer_duration: f64,
    pub(super) live_while_paused: bool,
}

struct AccessLogState {
    events: Vec<AccessEventRecord>,
}

struct ErrorLogState {
    events: Vec<ErrorEventRecord>,
}

static ACCESS_LOGS: Kind<AccessLogState> = Kind::new("AVPlayerItemAccessLog");
static ACCESS_EVENTS: Kind<AccessEventRecord> = Kind::new("AVPlayerItemAccessLogEvent");
static ERROR_LOGS: Kind<ErrorLogState> = Kind::new("AVPlayerItemErrorLog");
static ERROR_EVENTS: Kind<ErrorEventRecord> = Kind::new("AVPlayerItemErrorLogEvent");

/// The most entries one item's log keeps.
const MOST_LOG_ENTRIES: usize = 256;

static ITEM_ACCESS_EVENTS: Mutex<Option<HashMap<Id, Vec<AccessEventRecord>>>> = Mutex::new(None);
static ITEM_ERROR_EVENTS: Mutex<Option<HashMap<Id, Vec<ErrorEventRecord>>>> = Mutex::new(None);

/// Registers the log classes and `AVPlayerItem` streaming preference methods.
pub(super) fn register() {
    ACCESS_LOGS.define();
    methods(
        ACCESS_LOGS.class(),
        &[
            ("events", access_log_events as usize),
            ("extendedLogData", access_log_extended_data as usize),
            ("extendedLogDataStringEncoding", log_utf8_encoding as usize),
            ("copyWithZone:", copy_retain as usize),
        ],
    );

    ACCESS_EVENTS.define();
    methods(
        ACCESS_EVENTS.class(),
        &[
            ("numberOfMediaRequests", access_media_requests as usize),
            ("numberOfSegmentsDownloaded", access_segments_downloaded as usize),
            ("playbackStartDate", access_start_date as usize),
            ("URI", access_uri as usize),
            ("serverAddress", access_server_address as usize),
            ("numberOfServerAddressChanges", access_server_changes as usize),
            ("playbackSessionID", access_session_id as usize),
            ("playbackStartOffset", access_start_offset as usize),
            ("segmentsDownloadedDuration", access_segments_duration as usize),
            ("durationWatched", access_duration_watched as usize),
            ("numberOfStalls", access_stalls as usize),
            ("numberOfBytesTransferred", access_bytes_transferred as usize),
            ("transferDuration", access_transfer_duration as usize),
            ("observedBitrate", access_observed_bitrate as usize),
            ("indicatedBitrate", access_indicated_bitrate as usize),
            ("indicatedAverageBitrate", access_indicated_average_bitrate as usize),
            ("averageVideoBitrate", access_average_video_bitrate as usize),
            ("averageAudioBitrate", access_average_audio_bitrate as usize),
            ("numberOfDroppedVideoFrames", access_dropped_frames as usize),
            ("startupTime", access_startup_time as usize),
            ("downloadOverdue", access_download_overdue as usize),
            ("observedMaxBitrate", access_observed_max_bitrate as usize),
            ("observedMinBitrate", access_observed_min_bitrate as usize),
            ("observedBitrateStandardDeviation", access_observed_stddev as usize),
            ("playbackType", access_playback_type as usize),
            ("mediaRequestsWWAN", access_wwan_requests as usize),
            ("switchBitrate", access_switch_bitrate as usize),
            ("copyWithZone:", copy_retain as usize),
        ],
    );

    ERROR_LOGS.define();
    methods(
        ERROR_LOGS.class(),
        &[
            ("events", error_log_events as usize),
            ("extendedLogData", error_log_extended_data as usize),
            ("extendedLogDataStringEncoding", log_utf8_encoding as usize),
            ("copyWithZone:", copy_retain as usize),
        ],
    );

    ERROR_EVENTS.define();
    methods(
        ERROR_EVENTS.class(),
        &[
            ("date", error_date as usize),
            ("URI", error_uri as usize),
            ("serverAddress", error_server_address as usize),
            ("playbackSessionID", error_session_id as usize),
            ("errorStatusCode", error_status_code as usize),
            ("errorDomain", error_domain as usize),
            ("errorComment", error_comment as usize),
            ("allHTTPResponseHeaderFields", error_headers as usize),
            ("copyWithZone:", copy_retain as usize),
        ],
    );

    let item = runtime::class_named("AVPlayerItem");
    methods(
        item,
        &[
            ("accessLog", item_access_log as usize),
            ("errorLog", item_error_log as usize),
            ("preferredPeakBitRate", item_peak_bitrate as usize),
            ("setPreferredPeakBitRate:", item_set_peak_bitrate as usize),
            (
                "preferredPeakBitRateForExpensiveNetworks",
                item_peak_bitrate_expensive as usize,
            ),
            (
                "setPreferredPeakBitRateForExpensiveNetworks:",
                item_set_peak_bitrate_expensive as usize,
            ),
            ("preferredMaximumResolution", item_max_resolution as usize),
            ("setPreferredMaximumResolution:", item_set_max_resolution as usize),
            (
                "preferredMaximumResolutionForExpensiveNetworks",
                item_max_resolution_expensive as usize,
            ),
            (
                "setPreferredMaximumResolutionForExpensiveNetworks:",
                item_set_max_resolution_expensive as usize,
            ),
            ("preferredForwardBufferDuration", item_forward_buffer as usize),
            ("setPreferredForwardBufferDuration:", item_set_forward_buffer as usize),
            (
                "canUseNetworkResourcesForLiveStreamingWhilePaused",
                item_live_while_paused as usize,
            ),
            (
                "setCanUseNetworkResourcesForLiveStreamingWhilePaused:",
                item_set_live_while_paused as usize,
            ),
        ],
    );
}

/// Reads the current streaming preferences configured on `item`.
pub(super) fn preferences_of(item: Id) -> ItemStreamPreferences {
    let peak_bitrate = property_get(item, "preferredPeakBitRate")
        .map(f64::from_bits)
        .unwrap_or(0.0);
    let max_width = property_get(item, "preferredMaxWidth")
        .map(f64::from_bits)
        .unwrap_or(0.0);
    let max_height = property_get(item, "preferredMaxHeight")
        .map(f64::from_bits)
        .unwrap_or(0.0);
    let forward_buffer_duration = property_get(item, "preferredForwardBufferDuration")
        .map(f64::from_bits)
        .unwrap_or(0.0);
    let live_while_paused = property_get(item, "liveWhilePaused").unwrap_or(0) != 0;
    ItemStreamPreferences {
        peak_bitrate,
        max_resolution: Size {
            width: max_width,
            height: max_height,
        },
        forward_buffer_duration,
        live_while_paused,
    }
}

/// Drops the logs of an item that is gone.
pub(super) fn forget(item: Id) {
    for_item(&ITEM_ACCESS_EVENTS, item);
    for_item(&ITEM_ERROR_EVENTS, item);
}

fn for_item<Record>(table: &Mutex<Option<HashMap<Id, Vec<Record>>>>, item: Id) {
    let gone = table
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&item));
    drop(gone);
}

/// Records an access-log entry on `item` and posts `AVPlayerItemNewAccessLogEntryNotification`.
pub(super) fn record_access_event(item: Id, event: AccessEventRecord) {
    if item == 0 {
        return;
    }
    keep(&ITEM_ACCESS_EVENTS, item, event);
    post_notification_on_main(NOTIFY_NEW_ACCESS_LOG, item);
}

/// Adds an entry to an item's log, the oldest making room.
fn keep<Record>(table: &Mutex<Option<HashMap<Id, Vec<Record>>>>, item: Id, record: Record) {
    let mut table = table.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let list = table.get_or_insert_with(HashMap::new).entry(item).or_default();
    if list.len() >= MOST_LOG_ENTRIES {
        list.remove(0);
    }
    list.push(record);
}

/// Records an error-log entry on `item` and posts `AVPlayerItemNewErrorLogEntryNotification`.
pub(super) fn record_error_event(item: Id, event: ErrorEventRecord) {
    if item == 0 {
        return;
    }
    keep(&ITEM_ERROR_EVENTS, item, event);
    post_notification_on_main(NOTIFY_NEW_ERROR_LOG, item);
}

/// Posts `AVPlayerItemPlaybackStalledNotification` for `item` on the main run loop.
pub(super) fn post_stalled(item: Id) {
    if item != 0 {
        post_notification_on_main(NOTIFY_PLAYBACK_STALLED, item);
    }
}

fn post_notification_on_main(name: &'static str, item: Id) {
    counted::retain(item);
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        foundation::post(name, item, 0);
        counted::release(item);
    })));
}

fn make_nsdate(unix_seconds: f64) -> Id {
    let class = runtime::class_named("NSDate");
    let selector = runtime::sel("dateWithTimeIntervalSince1970:");
    let Some(implementation) = runtime::imp_for(class, selector) else {
        return 0;
    };
    let make: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(implementation) };
    make(class, selector, unix_seconds)
}

extern "C" fn copy_retain(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn log_utf8_encoding(_this: Id, _: Sel) -> usize {
    NS_UTF8_STRING_ENCODING
}

extern "C" fn item_access_log(this: Id, _: Sel) -> Id {
    let events = ITEM_ACCESS_EVENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).cloned())
        .unwrap_or_default();
    if events.is_empty() {
        return 0;
    }
    counted::autorelease(ACCESS_LOGS.make(AccessLogState { events }))
}

extern "C" fn item_error_log(this: Id, _: Sel) -> Id {
    let events = ITEM_ERROR_EVENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this).cloned())
        .unwrap_or_default();
    if events.is_empty() {
        return 0;
    }
    counted::autorelease(ERROR_LOGS.make(ErrorLogState { events }))
}

extern "C" fn access_log_events(this: Id, _: Sel) -> Id {
    let Some(state) = ACCESS_LOGS.value(this) else {
        return collections::array_autoreleased(&[]);
    };
    let items: Vec<Id> = state
        .events
        .iter()
        .cloned()
        .map(|record| ACCESS_EVENTS.make(record))
        .collect();
    let array = collections::array_autoreleased(&items);
    for object in items {
        counted::release(object);
    }
    array
}

extern "C" fn access_log_extended_data(this: Id, _: Sel) -> Id {
    let Some(state) = ACCESS_LOGS.value(this) else {
        return 0;
    };
    let mut text = String::from(
        "#Version: 1.0\n#Fields: cs-uri s-ip x-session-id c-bytes c-observed-bitrate c-indicated-bitrate x-playback-type\n",
    );
    for event in &state.events {
        text.push_str(&format!(
            "{} {} {} {} {:.1} {:.1} {}\n",
            event.uri,
            if event.server_address.is_empty() {
                "-"
            } else {
                &event.server_address
            },
            event.session_id,
            event.bytes_transferred,
            event.observed_bitrate,
            event.indicated_bitrate,
            event.playback_type
        ));
    }
    counted::autorelease(data::make(text.as_bytes()))
}

extern "C" fn error_log_events(this: Id, _: Sel) -> Id {
    let Some(state) = ERROR_LOGS.value(this) else {
        return collections::array_autoreleased(&[]);
    };
    let items: Vec<Id> = state
        .events
        .iter()
        .cloned()
        .map(|record| ERROR_EVENTS.make(record))
        .collect();
    let array = collections::array_autoreleased(&items);
    for object in items {
        counted::release(object);
    }
    array
}

extern "C" fn error_log_extended_data(this: Id, _: Sel) -> Id {
    let Some(state) = ERROR_LOGS.value(this) else {
        return 0;
    };
    let mut text = String::from("#Version: 1.0\n#Fields: cs-uri s-ip x-session-id status domain comment\n");
    for event in &state.events {
        text.push_str(&format!(
            "{} {} {} {} {} \"{}\"\n",
            event.uri,
            if event.server_address.is_empty() {
                "-"
            } else {
                &event.server_address
            },
            event.session_id,
            event.status_code,
            event.domain,
            event.comment.replace('"', "'")
        ));
    }
    counted::autorelease(data::make(text.as_bytes()))
}

extern "C" fn item_peak_bitrate(this: Id, _: Sel) -> f64 {
    property_get(this, "preferredPeakBitRate")
        .map(f64::from_bits)
        .unwrap_or(0.0)
}

extern "C" fn item_set_peak_bitrate(this: Id, _: Sel, bitrate: f64) {
    property_set(this, "preferredPeakBitRate", bitrate.max(0.0).to_bits());
}

extern "C" fn item_peak_bitrate_expensive(this: Id, _: Sel) -> f64 {
    property_get(this, "preferredPeakBitRateExpensive")
        .map(f64::from_bits)
        .unwrap_or(0.0)
}

extern "C" fn item_set_peak_bitrate_expensive(this: Id, _: Sel, bitrate: f64) {
    property_set(this, "preferredPeakBitRateExpensive", bitrate.max(0.0).to_bits());
}

extern "C" fn item_max_resolution(this: Id, _: Sel) -> Size {
    Size {
        width: property_get(this, "preferredMaxWidth")
            .map(f64::from_bits)
            .unwrap_or(0.0),
        height: property_get(this, "preferredMaxHeight")
            .map(f64::from_bits)
            .unwrap_or(0.0),
    }
}

extern "C" fn item_set_max_resolution(this: Id, _: Sel, size: Size) {
    property_set(this, "preferredMaxWidth", size.width.max(0.0).to_bits());
    property_set(this, "preferredMaxHeight", size.height.max(0.0).to_bits());
}

extern "C" fn item_max_resolution_expensive(this: Id, _: Sel) -> Size {
    Size {
        width: property_get(this, "preferredMaxWidthExpensive")
            .map(f64::from_bits)
            .unwrap_or(0.0),
        height: property_get(this, "preferredMaxHeightExpensive")
            .map(f64::from_bits)
            .unwrap_or(0.0),
    }
}

extern "C" fn item_set_max_resolution_expensive(this: Id, _: Sel, size: Size) {
    property_set(this, "preferredMaxWidthExpensive", size.width.max(0.0).to_bits());
    property_set(this, "preferredMaxHeightExpensive", size.height.max(0.0).to_bits());
}

extern "C" fn item_forward_buffer(this: Id, _: Sel) -> f64 {
    property_get(this, "preferredForwardBufferDuration")
        .map(f64::from_bits)
        .unwrap_or(0.0)
}

extern "C" fn item_set_forward_buffer(this: Id, _: Sel, seconds: f64) {
    property_set(this, "preferredForwardBufferDuration", seconds.max(0.0).to_bits());
}

extern "C" fn item_live_while_paused(this: Id, _: Sel) -> bool {
    property_get(this, "liveWhilePaused").unwrap_or(0) != 0
}

extern "C" fn item_set_live_while_paused(this: Id, _: Sel, enabled: bool) {
    property_set(this, "liveWhilePaused", u64::from(enabled));
}

// ----- AVPlayerItemAccessLogEvent getters -----

extern "C" fn access_media_requests(this: Id, _: Sel) -> isize {
    ACCESS_EVENTS.value(this).map_or(0, |event| event.media_requests)
}

extern "C" fn access_segments_downloaded(this: Id, _: Sel) -> isize {
    ACCESS_EVENTS.value(this).map_or(0, |event| event.segments_downloaded)
}

extern "C" fn access_start_date(this: Id, _: Sel) -> Id {
    ACCESS_EVENTS
        .value(this)
        .map_or(0, |event| make_nsdate(event.start_timestamp))
}

extern "C" fn access_uri(this: Id, _: Sel) -> Id {
    ACCESS_EVENTS
        .value(this)
        .map_or(0, |event| counted::autorelease(string::make(&event.uri)))
}

extern "C" fn access_server_address(this: Id, _: Sel) -> Id {
    ACCESS_EVENTS.value(this).map_or(0, |event| {
        if event.server_address.is_empty() {
            0
        } else {
            counted::autorelease(string::make(&event.server_address))
        }
    })
}

extern "C" fn access_server_changes(this: Id, _: Sel) -> isize {
    ACCESS_EVENTS
        .value(this)
        .map_or(0, |event| event.server_address_changes)
}

extern "C" fn access_session_id(this: Id, _: Sel) -> Id {
    ACCESS_EVENTS
        .value(this)
        .map_or(0, |event| counted::autorelease(string::make(&event.session_id)))
}

extern "C" fn access_start_offset(this: Id, _: Sel) -> f64 {
    ACCESS_EVENTS.value(this).map_or(0.0, |event| event.start_offset)
}

extern "C" fn access_segments_duration(this: Id, _: Sel) -> f64 {
    ACCESS_EVENTS
        .value(this)
        .map_or(0.0, |event| event.segments_downloaded_duration)
}

extern "C" fn access_duration_watched(this: Id, _: Sel) -> f64 {
    ACCESS_EVENTS.value(this).map_or(0.0, |event| event.duration_watched)
}

extern "C" fn access_stalls(this: Id, _: Sel) -> isize {
    ACCESS_EVENTS.value(this).map_or(0, |event| event.stalls)
}

extern "C" fn access_bytes_transferred(this: Id, _: Sel) -> i64 {
    ACCESS_EVENTS.value(this).map_or(0, |event| event.bytes_transferred)
}

extern "C" fn access_transfer_duration(this: Id, _: Sel) -> f64 {
    ACCESS_EVENTS.value(this).map_or(0.0, |event| event.transfer_duration)
}

extern "C" fn access_observed_bitrate(this: Id, _: Sel) -> f64 {
    ACCESS_EVENTS.value(this).map_or(0.0, |event| event.observed_bitrate)
}

extern "C" fn access_indicated_bitrate(this: Id, _: Sel) -> f64 {
    ACCESS_EVENTS.value(this).map_or(0.0, |event| event.indicated_bitrate)
}

extern "C" fn access_indicated_average_bitrate(this: Id, _: Sel) -> f64 {
    ACCESS_EVENTS
        .value(this)
        .map_or(0.0, |event| event.indicated_average_bitrate)
}

extern "C" fn access_average_video_bitrate(this: Id, _: Sel) -> f64 {
    ACCESS_EVENTS
        .value(this)
        .map_or(0.0, |event| event.average_video_bitrate)
}

extern "C" fn access_average_audio_bitrate(this: Id, _: Sel) -> f64 {
    ACCESS_EVENTS
        .value(this)
        .map_or(0.0, |event| event.average_audio_bitrate)
}

extern "C" fn access_dropped_frames(this: Id, _: Sel) -> isize {
    ACCESS_EVENTS.value(this).map_or(0, |event| event.dropped_video_frames)
}

extern "C" fn access_startup_time(this: Id, _: Sel) -> f64 {
    ACCESS_EVENTS.value(this).map_or(0.0, |event| event.startup_time)
}

extern "C" fn access_download_overdue(this: Id, _: Sel) -> isize {
    ACCESS_EVENTS.value(this).map_or(0, |event| event.download_overdue)
}

extern "C" fn access_observed_max_bitrate(this: Id, _: Sel) -> f64 {
    ACCESS_EVENTS
        .value(this)
        .map_or(0.0, |event| event.observed_max_bitrate)
}

extern "C" fn access_observed_min_bitrate(this: Id, _: Sel) -> f64 {
    ACCESS_EVENTS
        .value(this)
        .map_or(0.0, |event| event.observed_min_bitrate)
}

extern "C" fn access_observed_stddev(this: Id, _: Sel) -> f64 {
    ACCESS_EVENTS
        .value(this)
        .map_or(0.0, |event| event.observed_bitrate_stddev)
}

extern "C" fn access_playback_type(this: Id, _: Sel) -> Id {
    ACCESS_EVENTS
        .value(this)
        .map_or(0, |event| counted::autorelease(string::make(&event.playback_type)))
}

extern "C" fn access_wwan_requests(_this: Id, _: Sel) -> isize {
    0
}

extern "C" fn access_switch_bitrate(this: Id, _: Sel) -> f64 {
    ACCESS_EVENTS.value(this).map_or(0.0, |event| event.switch_bitrate)
}

// ----- AVPlayerItemErrorLogEvent getters -----

extern "C" fn error_date(this: Id, _: Sel) -> Id {
    ERROR_EVENTS.value(this).map_or(0, |event| make_nsdate(event.timestamp))
}

extern "C" fn error_uri(this: Id, _: Sel) -> Id {
    ERROR_EVENTS
        .value(this)
        .map_or(0, |event| counted::autorelease(string::make(&event.uri)))
}

extern "C" fn error_server_address(this: Id, _: Sel) -> Id {
    ERROR_EVENTS.value(this).map_or(0, |event| {
        if event.server_address.is_empty() {
            0
        } else {
            counted::autorelease(string::make(&event.server_address))
        }
    })
}

extern "C" fn error_session_id(this: Id, _: Sel) -> Id {
    ERROR_EVENTS
        .value(this)
        .map_or(0, |event| counted::autorelease(string::make(&event.session_id)))
}

extern "C" fn error_status_code(this: Id, _: Sel) -> isize {
    ERROR_EVENTS.value(this).map_or(0, |event| event.status_code)
}

extern "C" fn error_domain(this: Id, _: Sel) -> Id {
    ERROR_EVENTS
        .value(this)
        .map_or(0, |event| counted::autorelease(string::make(&event.domain)))
}

extern "C" fn error_comment(this: Id, _: Sel) -> Id {
    ERROR_EVENTS
        .value(this)
        .map_or(0, |event| counted::autorelease(string::make(&event.comment)))
}

extern "C" fn error_headers(this: Id, _: Sel) -> Id {
    let Some(event) = ERROR_EVENTS.value(this) else {
        return 0;
    };
    if event.headers.is_empty() {
        return 0;
    }
    let pairs: Vec<(Id, Id)> = event
        .headers
        .iter()
        .map(|(key, value)| (string::make(key), string::make(value)))
        .collect();
    let dict = collections::dictionary_from(&pairs);
    for (key, value) in pairs {
        counted::release(key);
        counted::release(value);
    }
    counted::autorelease(dict)
}
