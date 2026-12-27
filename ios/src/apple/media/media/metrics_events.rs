//! `AVMetricEvent` hierarchy and `AVMetricEventStream` live delivery from `AVPlayerItem`.
//!
//! Used by `super::{mod, video_playback, video_watching}` so apps subscribing to playback metrics
//! receive real rate-change, seek, likely-to-keep-up, and error events on their dispatch queue.
//!
//! Uses `crate::apple::media::core_video::CmTime`, `crate::apple::core_data::{collections, string}`,
//! and `crate::apple::shared`.
//!
//! Main parts, in order: event class table and subscriber state, `register`, publisher event
//! emission helpers, and `AVMetricEvent` / `AVMetricEventStream` handlers.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video::CmTime;
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Whole as Number};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::leak;

const KEY_MEDIA_TIME: &str = "metricMediaTime";

const METRIC_CLASSES: &[Described] = &[
    Described {
        name: "AVMetricEvent",
        properties: &[("date", Strong), ("sessionID", Copied)],
        ..BARE
    },
    Described {
        name: "AVMetricErrorEvent",
        parent: "AVMetricEvent",
        properties: &[("didRecover", Flag(false)), ("error", Strong)],
        ..BARE
    },
    Described {
        name: "AVMetricMediaResourceRequestEvent",
        parent: "AVMetricEvent",
        properties: &[
            ("url", Copied),
            ("serverAddress", Copied),
            ("requestStartTime", Strong),
            ("requestEndTime", Strong),
            ("responseStartTime", Strong),
            ("responseEndTime", Strong),
            ("wasReadFromCache", Flag(false)),
            ("errorEvent", Strong),
            ("networkTransactionMetrics", Strong),
        ],
        ..BARE
    },
    Described {
        name: "AVMetricHLSPlaylistRequestEvent",
        parent: "AVMetricEvent",
        properties: &[
            ("url", Copied),
            ("isMultivariantPlaylist", Flag(false)),
            ("mediaType", Copied),
            ("mediaResourceRequestEvent", Strong),
        ],
        ..BARE
    },
    Described {
        name: "AVMetricHLSMediaSegmentRequestEvent",
        parent: "AVMetricEvent",
        properties: &[
            ("url", Copied),
            ("isMapSegment", Flag(false)),
            ("mediaType", Copied),
            ("indexFileURL", Copied),
            ("mediaResourceRequestEvent", Strong),
        ],
        ..BARE
    },
    Described {
        name: "AVMetricContentKeyRequestEvent",
        parent: "AVMetricEvent",
        properties: &[
            ("contentKeySpecifier", Strong),
            ("mediaType", Copied),
            ("isClientInitiated", Flag(false)),
            ("mediaResourceRequestEvent", Strong),
        ],
        ..BARE
    },
    Described {
        name: "AVMetricPlayerItemVariantSwitchEvent",
        parent: "AVMetricEvent",
        properties: &[
            ("fromVariant", Strong),
            ("toVariant", Strong),
            ("loadedTimeRanges", Copied),
            ("didSucceed", Flag(true)),
        ],
        ..BARE
    },
    Described {
        name: "AVMetricPlayerItemVariantSwitchStartEvent",
        parent: "AVMetricEvent",
        properties: &[
            ("fromVariant", Strong),
            ("toVariant", Strong),
            ("loadedTimeRanges", Copied),
        ],
        ..BARE
    },
    Described {
        name: "AVMetricPlayerItemLikelyToKeepUpEvent",
        parent: "AVMetricEvent",
        properties: &[
            ("variant", Strong),
            ("timeTaken", Real(0.0)),
            ("loadedTimeRanges", Copied),
        ],
        ..BARE
    },
    Described {
        name: "AVMetricPlayerItemInitialLikelyToKeepUpEvent",
        parent: "AVMetricPlayerItemLikelyToKeepUpEvent",
        properties: &[
            ("playlistRequestEvents", Copied),
            ("mediaSegmentRequestEvents", Copied),
            ("contentKeyRequestEvents", Copied),
        ],
        ..BARE
    },
    Described {
        name: "AVMetricPlayerItemRateChangeEvent",
        parent: "AVMetricEvent",
        properties: &[("rate", Real(0.0)), ("previousRate", Real(0.0)), ("variant", Strong)],
        ..BARE
    },
    Described {
        name: "AVMetricPlayerItemStallEvent",
        parent: "AVMetricPlayerItemRateChangeEvent",
        ..BARE
    },
    Described {
        name: "AVMetricPlayerItemSeekEvent",
        parent: "AVMetricPlayerItemRateChangeEvent",
        ..BARE
    },
    Described {
        name: "AVMetricPlayerItemSeekDidCompleteEvent",
        parent: "AVMetricPlayerItemRateChangeEvent",
        properties: &[("didSeekInBuffer", Flag(true))],
        ..BARE
    },
    Described {
        name: "AVMetricPlayerItemPlaybackSummaryEvent",
        parent: "AVMetricEvent",
        properties: &[
            ("errorEvent", Strong),
            ("recoverableErrorCount", Number(0)),
            ("stallCount", Number(0)),
            ("variantSwitchCount", Number(0)),
            ("playbackDuration", Number(0)),
            ("mediaResourceRequestCount", Number(0)),
            ("timeSpentRecoveringFromStall", Real(0.0)),
            ("timeSpentInInitialStartup", Real(0.0)),
            ("timeWeightedAverageBitrate", Number(0)),
            ("timeWeightedPeakBitrate", Number(0)),
        ],
        ..BARE
    },
];

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ByteRange {
    location: usize,
    length: usize,
}

struct StreamState {
    subscriber: Id,
    queue: usize,
    all_events: bool,
    subscribed_classes: Vec<Class>,
    publishers: Vec<Id>,
}

struct StreamHandle {
    object: Id,
    state: Mutex<StreamState>,
}

impl Drop for StreamHandle {
    fn drop(&mut self) {
        let publishers = self
            .state
            .get_mut()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .publishers
            .clone();
        let mut guard = PUBLISHER_STREAMS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(table) = guard.as_mut() {
            for publisher in publishers {
                if let Some(list) = table.get_mut(&publisher) {
                    list.retain(|&stream| stream != self.object);
                }
            }
        }
    }
}

static STREAMS: Kind<StreamHandle> = Kind::new("AVMetricEventStream");
static PUBLISHER_STREAMS: Mutex<Option<HashMap<Id, Vec<Id>>>> = Mutex::new(None);

/// Registers all `AVMetricEvent` subclasses and `AVMetricEventStream`.
pub(super) fn register() {
    describe(METRIC_CLASSES);
    methods(
        runtime::class_named("AVMetricEvent"),
        &[("mediaTime", event_media_time as usize)],
    );
    for name in [
        "AVMetricMediaResourceRequestEvent",
        "AVMetricHLSMediaSegmentRequestEvent",
    ] {
        methods(runtime::class_named(name), &[("byteRange", event_byte_range as usize)]);
    }

    STREAMS.define();
    let stream = STREAMS.class();
    class_methods(stream, &[("eventStream", stream_make as usize)]);
    methods(
        stream,
        &[
            ("init", stream_init as usize),
            ("addPublisher:", stream_add_publisher as usize),
            ("setSubscriber:queue:", stream_set_subscriber as usize),
            ("subscribeToMetricEvent:", stream_subscribe_one as usize),
            ("subscribeToMetricEvents:", stream_subscribe_many as usize),
            ("subscribeToAllMetricEvents", stream_subscribe_all as usize),
        ],
    );
}

/// Emits a rate-change metric event for `item` to any subscribed `AVMetricEventStream`.
pub(super) fn publish_rate_change(item: Id, previous_rate: f64, rate: f64, media_time: CmTime) {
    if !has_listeners(item) {
        return;
    }
    let event = make_event("AVMetricPlayerItemRateChangeEvent", media_time);
    set_double_property(event, "setPreviousRate:", previous_rate);
    set_double_property(event, "setRate:", rate);
    deliver_event(item, event);
    counted::release(event);
}

/// Emits a seek-start or seek-complete metric event for `item`.
pub(super) fn publish_seek(item: Id, completed: bool, media_time: CmTime) {
    if !has_listeners(item) {
        return;
    }
    let class_name = if completed {
        "AVMetricPlayerItemSeekDidCompleteEvent"
    } else {
        "AVMetricPlayerItemSeekEvent"
    };
    let event = make_event(class_name, media_time);
    deliver_event(item, event);
    counted::release(event);
}

/// Emits a likely-to-keep-up metric event when `item` becomes ready.
pub(super) fn publish_ready(item: Id) {
    if !has_listeners(item) {
        return;
    }
    let event = make_event("AVMetricPlayerItemLikelyToKeepUpEvent", CmTime::new(0, 1));
    deliver_event(item, event);
    counted::release(event);
}

/// Emits an error metric event when `item` fails.
pub(super) fn publish_error(item: Id, error: Id) {
    if !has_listeners(item) {
        return;
    }
    let event = make_event("AVMetricErrorEvent", CmTime::INVALID);
    runtime::send(event, "setError:", &[error]);
    deliver_event(item, event);
    counted::release(event);
}

fn has_listeners(publisher: Id) -> bool {
    if publisher == 0 {
        return false;
    }
    PUBLISHER_STREAMS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&publisher))
        .is_some_and(|list| !list.is_empty())
}

fn make_event(class_name: &str, media_time: CmTime) -> Id {
    let event = runtime::send(runtime::alloc_instance(runtime::class_named(class_name)), "init", &[]);
    let now = runtime::send(runtime::class_named("NSDate"), "date", &[]);
    runtime::send(event, "setDate:", &[now]);
    let session = counted::autorelease(string::make("default"));
    runtime::send(event, "setSessionID:", &[session]);
    property_set(event, KEY_MEDIA_TIME, leak(media_time) as u64);
    event
}

fn set_double_property(object: Id, selector_name: &str, value: f64) {
    let selector = runtime::sel(selector_name);
    if let Some(implementation) = runtime::imp_for(object, selector) {
        let setter: extern "C" fn(Id, Sel, f64) = unsafe { std::mem::transmute(implementation) };
        setter(object, selector, value);
    }
}

fn deliver_event(publisher: Id, event: Id) {
    let stream_ids = {
        PUBLISHER_STREAMS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .and_then(|table| table.get(&publisher))
            .cloned()
            .unwrap_or_default()
    };
    for stream_id in stream_ids {
        let Some(handle) = STREAMS.value(stream_id) else {
            continue;
        };
        let (subscriber, queue, wants_event) = {
            let state = handle.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let wants = state.all_events
                || state
                    .subscribed_classes
                    .iter()
                    .any(|&wanted| runtime::is_kind_of(event, wanted));
            (state.subscriber, state.queue, wants)
        };
        if subscriber == 0 || !wants_event {
            continue;
        }
        if !runtime::responds(subscriber, "publisher:didReceiveEvent:") {
            continue;
        }
        counted::retain(subscriber);
        counted::retain(publisher);
        counted::retain(event);
        done_blocks::run(queue, move || {
            runtime::send(subscriber, "publisher:didReceiveEvent:", &[publisher, event]);
            counted::release(event);
            counted::release(publisher);
            counted::release(subscriber);
        });
    }
}

extern "C" fn event_media_time(this: Id, _: Sel) -> CmTime {
    property_get(this, KEY_MEDIA_TIME)
        .map(|pointer| unsafe { *(pointer as *const CmTime) })
        .unwrap_or(CmTime::INVALID)
}

extern "C" fn event_byte_range(_this: Id, _: Sel) -> ByteRange {
    ByteRange::default()
}

extern "C" fn stream_make(class: Class, _: Sel) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(stream_init(instance, 0))
}

extern "C" fn stream_init(this: Id, _: Sel) -> Id {
    STREAMS.adopt(
        this,
        StreamHandle {
            object: this,
            state: Mutex::new(StreamState {
                subscriber: 0,
                queue: 0,
                all_events: false,
                subscribed_classes: Vec::new(),
                publishers: Vec::new(),
            }),
        },
    )
}

extern "C" fn stream_add_publisher(this: Id, _: Sel, publisher: Id) -> bool {
    if publisher == 0 {
        return false;
    }
    let Some(handle) = STREAMS.value(this) else {
        return false;
    };
    {
        let mut state = handle.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !state.publishers.contains(&publisher) {
            state.publishers.push(publisher);
        }
    }
    let mut table = PUBLISHER_STREAMS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let list = table.get_or_insert_with(HashMap::new).entry(publisher).or_default();
    if !list.contains(&this) {
        list.push(this);
    }
    true
}

extern "C" fn stream_set_subscriber(this: Id, _: Sel, subscriber: Id, queue: usize) -> bool {
    let Some(handle) = STREAMS.value(this) else {
        return false;
    };
    let mut state = handle.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    state.subscriber = subscriber;
    state.queue = queue;
    true
}

extern "C" fn stream_subscribe_one(this: Id, _: Sel, event_class: Class) {
    if event_class == 0 {
        return;
    }
    if let Some(handle) = STREAMS.value(this) {
        let mut state = handle.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !state.subscribed_classes.contains(&event_class) {
            state.subscribed_classes.push(event_class);
        }
    }
}

extern "C" fn stream_subscribe_many(this: Id, _: Sel, classes: Id) {
    for event_class in collections::array_items(classes) {
        stream_subscribe_one(this, 0, event_class);
    }
}

extern "C" fn stream_subscribe_all(this: Id, _: Sel) {
    if let Some(handle) = STREAMS.value(this) {
        handle
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .all_events = true;
    }
}
