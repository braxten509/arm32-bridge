//! `AVPlayerInterstitialEvent`, `AVPlayerInterstitialEventMonitor`, and `AVPlayerInterstitialEventController`.
//!
//! Used by `super::register` to schedule, inspect, play, skip, and cancel interstitial ad or
//! bumper events alongside a primary `AVPlayer` while posting Apple's monitor notifications.
//!
//! Uses `crate::apple::media::core_video::{CmTime, CmTimeRange}`, `crate::apple::core_data`, and
//! `crate::apple::shared`.
//!
//! Main parts, in order: notification constants and class tables, `register`, event factory and
//! time-property handlers, monitor handlers, and controller scheduling/cancellation handlers.

use std::collections::HashMap;
use std::sync::Mutex;

use super::player_video_output::WeakSlot;
use crate::apple::core_data::run_loop::{post, Work};
use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video::{CmTime, CmTimeRange};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Text, Weak, Whole as Number};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::leak;

const EVENTS_CHANGED: &str = "AVPlayerInterstitialEventMonitorEventsDidChangeNotification";
const CURRENT_EVENT_CHANGED: &str = "AVPlayerInterstitialEventMonitorCurrentEventDidChangeNotification";

struct ControllerRecord {
    primary_player: WeakSlot,
    events: Vec<Id>,
}

impl Drop for ControllerRecord {
    fn drop(&mut self) {
        for event in self.events.drain(..) {
            counted::release(event);
        }
    }
}

static CONTROLLER_EVENTS: Mutex<Option<HashMap<Id, ControllerRecord>>> = Mutex::new(None);

/// Returns retained `AVPlayerInterstitialEvent` objects scheduled for `item`.
pub(super) fn events_for_item(item: Id) -> Vec<Id> {
    if item == 0 {
        return Vec::new();
    }
    let candidates: Vec<(Id, Vec<Id>)> = {
        let mut guard = CONTROLLER_EVENTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(table) = guard.as_mut() else {
            return Vec::new();
        };
        let mut live = Vec::new();
        let mut dead_keys = Vec::new();
        for (&controller, record) in table.iter() {
            let player = record.primary_player.load_retained();
            if player == 0 {
                dead_keys.push(controller);
                continue;
            }
            let copied_events: Vec<Id> = record.events.iter().copied().map(counted::retain).collect();
            live.push((player, copied_events));
        }
        for key in dead_keys {
            table.remove(&key);
        }
        live
    };
    let mut matched = Vec::new();
    for (player, events) in candidates {
        let player_current_item = runtime::send(player, "currentItem", &[]);
        for event in events {
            let primary_item = runtime::send(event, "primaryItem", &[]);
            if primary_item == item || (primary_item == 0 && player_current_item == item) {
                matched.push(event);
            } else {
                counted::release(event);
            }
        }
        counted::release(player);
    }
    matched
}

const CLASSES: &[Described] = &[
    Described {
        name: "AVPlayerInterstitialEvent",
        properties: &[
            ("primaryItem", Weak),
            ("identifier", Copied),
            ("date", Copied),
            ("templateItems", Copied),
            ("restrictions", Number(0)),
            ("userDefinedAttributes", Copied),
            ("alignsStartWithPrimarySegmentBoundary", Flag(false)),
            ("alignsResumptionWithPrimarySegmentBoundary", Flag(false)),
            ("cue", Text("EventNoCue")),
            ("willPlayOnce", Flag(false)),
            ("assetListResponse", Copied),
            ("timelineOccupancy", Number(0)),
            ("supplementsPrimaryContent", Flag(false)),
            ("contentMayVary", Flag(true)),
            ("skipControlLabel", Copied),
        ],
        ..BARE
    },
    Described {
        name: "AVPlayerInterstitialEventMonitor",
        properties: &[
            ("primaryPlayer", Weak),
            ("interstitialPlayer", Strong),
            ("events", Copied),
            ("currentEvent", Strong),
            ("currentEventSkippableState", Number(0)),
            ("currentEventSkipControlLabel", Copied),
        ],
        ..BARE
    },
    Described {
        name: "AVPlayerInterstitialEventController",
        parent: "AVPlayerInterstitialEventMonitor",
        properties: &[("localizedSkipButtonLabel", Copied)],
        ..BARE
    },
];

/// Registers `AVPlayerInterstitialEvent`, `AVPlayerInterstitialEventMonitor`, and
/// `AVPlayerInterstitialEventController`.
pub(super) fn register() {
    describe(CLASSES);
    let event = runtime::class_named("AVPlayerInterstitialEvent");
    class_methods(
        event,
        &[
            (
                "interstitialEventWithPrimaryItem:identifier:time:templateItems:restrictions:resumptionOffset:playoutLimit:userDefinedAttributes:",
                event_make_time as usize,
            ),
            (
                "interstitialEventWithPrimaryItem:identifier:date:templateItems:restrictions:resumptionOffset:playoutLimit:userDefinedAttributes:",
                event_make_date as usize,
            ),
            (
                "interstitialEventWithPrimaryItem:templateItems:",
                event_make_simple as usize,
            ),
        ],
    );
    methods(
        event,
        &[
            ("time", event_time as usize),
            ("setTime:", event_set_time as usize),
            ("resumptionOffset", event_resumption_offset as usize),
            ("setResumptionOffset:", event_set_resumption_offset as usize),
            ("playoutLimit", event_playout_limit as usize),
            ("setPlayoutLimit:", event_set_playout_limit as usize),
            ("plannedDuration", event_planned_duration as usize),
            ("setPlannedDuration:", event_set_planned_duration as usize),
            ("skipControlTimeRange", event_skip_range as usize),
            ("setSkipControlTimeRange:", event_set_skip_range as usize),
            ("copyWithZone:", event_copy as usize),
        ],
    );

    let monitor = runtime::class_named("AVPlayerInterstitialEventMonitor");
    class_methods(
        monitor,
        &[("interstitialEventMonitorWithPrimaryPlayer:", monitor_make as usize)],
    );
    methods(
        monitor,
        &[
            ("initWithPrimaryPlayer:", monitor_init as usize),
            ("makeCopyOf:", monitor_make_copy as usize),
        ],
    );

    let controller = runtime::class_named("AVPlayerInterstitialEventController");
    class_methods(
        controller,
        &[(
            "interstitialEventControllerWithPrimaryPlayer:",
            controller_make as usize,
        )],
    );
    methods(
        controller,
        &[
            ("initWithPrimaryPlayer:", controller_init as usize),
            ("setEvents:", controller_set_events as usize),
            (
                "cancelCurrentEventWithResumptionOffset:",
                controller_cancel_current as usize,
            ),
            ("skipCurrentEvent", controller_skip_current as usize),
        ],
    );
}

fn read_time(object: Id, key: &'static str) -> CmTime {
    property_get(object, key)
        .map(|pointer| unsafe { *(pointer as *const CmTime) })
        .unwrap_or(CmTime::INVALID)
}

fn write_time(object: Id, key: &'static str, value: CmTime) {
    property_set(object, key, leak(value) as u64);
}

fn post_monitor_notice(monitor: Id, name: &'static str) {
    counted::retain(monitor);
    post(Work::Native(Box::new(move || {
        let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
        let key = string::make(name);
        runtime::send(center, "postNotificationName:object:", &[key, monitor]);
        counted::release(key);
        counted::release(monitor);
    })));
}

#[allow(clippy::too_many_arguments)]
extern "C" fn event_make_time(
    class: Class,
    _: Sel,
    primary_item: Id,
    identifier: Id,
    time: CmTime,
    template_items: Id,
    restrictions: usize,
    resumption_offset: CmTime,
    playout_limit: CmTime,
    user_attributes: Id,
) -> Id {
    let instance = runtime::send(runtime::alloc_instance(class), "init", &[]);
    runtime::send(instance, "setPrimaryItem:", &[primary_item]);
    runtime::send(instance, "setIdentifier:", &[identifier]);
    write_time(instance, "interstitialTime", time);
    runtime::send(instance, "setTemplateItems:", &[template_items]);
    runtime::send(instance, "setRestrictions:", &[restrictions]);
    write_time(instance, "resumptionOffset", resumption_offset);
    write_time(instance, "playoutLimit", playout_limit);
    runtime::send(instance, "setUserDefinedAttributes:", &[user_attributes]);
    counted::autorelease(instance)
}

#[allow(clippy::too_many_arguments)]
extern "C" fn event_make_date(
    class: Class,
    _: Sel,
    primary_item: Id,
    identifier: Id,
    date: Id,
    template_items: Id,
    restrictions: usize,
    resumption_offset: CmTime,
    playout_limit: CmTime,
    user_attributes: Id,
) -> Id {
    let instance = runtime::send(runtime::alloc_instance(class), "init", &[]);
    runtime::send(instance, "setPrimaryItem:", &[primary_item]);
    runtime::send(instance, "setIdentifier:", &[identifier]);
    runtime::send(instance, "setDate:", &[date]);
    runtime::send(instance, "setTemplateItems:", &[template_items]);
    runtime::send(instance, "setRestrictions:", &[restrictions]);
    write_time(instance, "resumptionOffset", resumption_offset);
    write_time(instance, "playoutLimit", playout_limit);
    runtime::send(instance, "setUserDefinedAttributes:", &[user_attributes]);
    counted::autorelease(instance)
}

extern "C" fn event_make_simple(class: Class, _: Sel, primary_item: Id, template_items: Id) -> Id {
    let instance = runtime::send(runtime::alloc_instance(class), "init", &[]);
    runtime::send(instance, "setPrimaryItem:", &[primary_item]);
    runtime::send(instance, "setTemplateItems:", &[template_items]);
    counted::autorelease(instance)
}

extern "C" fn event_time(this: Id, _: Sel) -> CmTime {
    read_time(this, "interstitialTime")
}

extern "C" fn event_set_time(this: Id, _: Sel, value: CmTime) {
    write_time(this, "interstitialTime", value);
}

extern "C" fn event_resumption_offset(this: Id, _: Sel) -> CmTime {
    read_time(this, "resumptionOffset")
}

extern "C" fn event_set_resumption_offset(this: Id, _: Sel, value: CmTime) {
    write_time(this, "resumptionOffset", value);
}

extern "C" fn event_playout_limit(this: Id, _: Sel) -> CmTime {
    read_time(this, "playoutLimit")
}

extern "C" fn event_set_playout_limit(this: Id, _: Sel, value: CmTime) {
    write_time(this, "playoutLimit", value);
}

extern "C" fn event_planned_duration(this: Id, _: Sel) -> CmTime {
    read_time(this, "plannedDuration")
}

extern "C" fn event_set_planned_duration(this: Id, _: Sel, value: CmTime) {
    write_time(this, "plannedDuration", value);
}

extern "C" fn event_skip_range(this: Id, _: Sel) -> CmTimeRange {
    property_get(this, "skipControlTimeRange")
        .map(|pointer| unsafe { *(pointer as *const CmTimeRange) })
        .unwrap_or_default()
}

extern "C" fn event_set_skip_range(this: Id, _: Sel, range: CmTimeRange) {
    property_set(this, "skipControlTimeRange", leak(range) as u64);
}

extern "C" fn event_copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn monitor_make(class: Class, _: Sel, primary_player: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(monitor_init(instance, 0, primary_player))
}

extern "C" fn monitor_init(this: Id, _: Sel, primary_player: Id) -> Id {
    runtime::send(this, "setPrimaryPlayer:", &[primary_player]);
    let queue_player = runtime::send(
        runtime::alloc_instance(runtime::class_named("AVQueuePlayer")),
        "init",
        &[],
    );
    runtime::send(this, "setInterstitialPlayer:", &[queue_player]);
    counted::release(queue_player);
    let empty = collections::array_from(&[]);
    property_set_object(this, "events", empty);
    counted::release(empty);
    this
}

extern "C" fn monitor_make_copy(_this: Id, _: Sel, item: Id) -> Id {
    if item == 0 {
        return 0;
    }
    let asset = runtime::send(item, "asset", &[]);
    if asset != 0 {
        runtime::send(runtime::class_named("AVPlayerItem"), "playerItemWithAsset:", &[asset])
    } else {
        0
    }
}

extern "C" fn controller_make(class: Class, _: Sel, primary_player: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(controller_init(instance, 0, primary_player))
}

extern "C" fn controller_init(this: Id, _: Sel, primary_player: Id) -> Id {
    monitor_init(this, 0, primary_player)
}

extern "C" fn controller_set_events(this: Id, _: Sel, events: Id) {
    let list = collections::array_items(events);
    let copied = collections::array_from(&list);
    property_set_object(this, "events", copied);
    counted::release(copied);
    let primary_player = runtime::send(this, "primaryPlayer", &[]);
    if primary_player != 0 {
        let retained_events: Vec<Id> = list.iter().copied().map(counted::retain).collect();
        CONTROLLER_EVENTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(
                this,
                ControllerRecord {
                    primary_player: WeakSlot::new(primary_player),
                    events: retained_events,
                },
            );
    }
    let interstitial_player = runtime::send(this, "interstitialPlayer", &[]);
    if interstitial_player != 0 && runtime::responds(interstitial_player, "removeAllItems") {
        runtime::send(interstitial_player, "removeAllItems", &[]);
        for &event in &list {
            let templates = collections::array_items(runtime::send(event, "templateItems", &[]));
            for item in templates {
                runtime::send(interstitial_player, "insertItem:afterItem:", &[item, 0]);
            }
        }
    }
    post_monitor_notice(this, EVENTS_CHANGED);
}

extern "C" fn controller_cancel_current(this: Id, _: Sel, resumption_offset: CmTime) {
    let current = runtime::send(this, "currentEvent", &[]);
    let interstitial_player = runtime::send(this, "interstitialPlayer", &[]);
    if interstitial_player != 0 {
        runtime::send(interstitial_player, "pause", &[]);
        if runtime::responds(interstitial_player, "removeAllItems") {
            runtime::send(interstitial_player, "removeAllItems", &[]);
        }
    }
    if current != 0 {
        runtime::send(this, "setCurrentEvent:", &[0]);
        post_monitor_notice(this, CURRENT_EVENT_CHANGED);
    }
    let primary = runtime::send(this, "primaryPlayer", &[]);
    if primary != 0 && resumption_offset.is_numeric() && resumption_offset.seconds() > 0.0 {
        let now_selector = runtime::sel("currentTime");
        let seek_selector = runtime::sel("seekToTime:");
        if let (Some(now_imp), Some(seek_imp)) = (
            runtime::imp_for(primary, now_selector),
            runtime::imp_for(primary, seek_selector),
        ) {
            let get_now: extern "C" fn(Id, Sel) -> CmTime = unsafe { std::mem::transmute(now_imp) };
            let seek: extern "C" fn(Id, Sel, CmTime) = unsafe { std::mem::transmute(seek_imp) };
            let current_time = get_now(primary, now_selector);
            let target = CmTime::new(
                ((current_time.seconds().max(0.0) + resumption_offset.seconds()) * 1000.0).round() as i64,
                1000,
            );
            seek(primary, seek_selector, target);
        }
    }
}

extern "C" fn controller_skip_current(this: Id, _: Sel) {
    controller_cancel_current(this, 0, CmTime::new(0, 1));
}
