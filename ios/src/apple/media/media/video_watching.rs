//! What a game hears about its videos: that one is ready, plays or stopped, and that a moment has come.
//!
//! Many games show a video, or go on after it, only once they heard one of these; the order is Apple's.
//!
//! Used by `super` (videos given to a player, played and ended), `super::playback` (ready or failed) and
//! `super::super::queue_player`. Uses `shared::{counted, done_blocks, object, properties}`, `core_data` and
//! `media::core_video`.
//!
//! Main parts, in order: `register`, who shows which video, an item's news, the player's rate and state,
//! layers, and the time observers.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::playback::{self, item_status, READY};
use super::{close_video_of, player_item, player_rate, CmTime, TIME_INDEFINITE, TIME_VALID};
use crate::apple::core_data::run_loop::{post, post_after, Work};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::media::media::streaming;
use crate::apple::shared::object::{class_methods, define_class, kvo_notify, methods, tells_itself};
use crate::apple::shared::properties::{
    define_property, property_get, property_set, property_set_held, property_set_object,
};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{self, block_copy, block_release, BlockHeader};

/// The players of an item and the layers of a player, neither kept alive by it.
const PLAYERS: &str = "videoPlayers";
const LAYERS: &str = "videoLayers";
/// `AVPlayerTimeControlStatus`.
const PAUSED: isize = 0;
const WAITING: isize = 1;
const PLAYING: isize = 2;
/// How long to wait at least and at most before looking at a video's time again, in seconds.
const SOONEST_LOOK: f64 = 0.01;
const LATEST_LOOK: f64 = 0.25;
/// Values of a player that change by themselves, so their setters don't tell of them.
const TOLD_HERE: [&str; 4] = ["status", "rate", "timeControlStatus", "currentItem"];

static OBSERVERS: Mutex<Option<HashMap<Id, TimeObserver>>> = Mutex::new(None);

/// A block told when its video reaches a time.
struct TimeObserver {
    player: Id,
    queue: usize,
    block: usize,
    moments: Moments,
    /// The video's time at the last look.
    seen: Option<f64>,
}

#[derive(Clone)]
enum Moments {
    Every(f64),
    At(Vec<f64>),
}

pub(super) fn register() {
    methods(
        runtime::class_named("AVPlayerItem"),
        &[
            ("isPlaybackLikelyToKeepUp", keeps_up as usize),
            ("isPlaybackBufferEmpty", is_empty as usize),
            ("isPlaybackBufferFull", is_full as usize),
            ("loadedTimeRanges", loaded as usize),
            ("seekableTimeRanges", seekable as usize),
            ("forwardPlaybackEndTime", forward_end_time as usize),
            ("reversePlaybackEndTime", no_time as usize),
        ],
    );
    let player = runtime::class_named("AVPlayer");
    tells_itself(player, &TOLD_HERE);
    methods(
        player,
        &[
            ("status", player_status as usize),
            ("timeControlStatus", state as usize),
            ("reasonForWaitingToPlay", why_waiting as usize),
            ("automaticallyWaitsToMinimizeStalling", waits as usize),
            ("setAutomaticallyWaitsToMinimizeStalling:", set_waits as usize),
            (
                "addPeriodicTimeObserverForInterval:queue:usingBlock:",
                add_periodic as usize,
            ),
            (
                "addBoundaryTimeObserverForTimes:queue:usingBlock:",
                add_boundary as usize,
            ),
            ("removeTimeObserver:", remove_observer as usize),
        ],
    );
    let layer = define_class("AVPlayerLayer", "CALayer", 8);
    class_methods(layer, &[("playerLayerWithPlayer:", layer_with_player as usize)]);
    methods(
        layer,
        &[
            ("setPlayer:", layer_set_player as usize),
            ("player", layer_player as usize),
            ("isReadyForDisplay", layer_ready as usize),
            ("videoGravity", gravity as usize),
            ("setVideoGravity:", set_gravity as usize),
            ("videoRect", video_place as usize),
        ],
    );
    counted::count_class(define_class("_GBAVPlayerTimeObserver", "NSObject", 8));
}

define_property!(waits, set_waits, "waitsToMinimizeStalling", bool, true);
define_property!(
    gravity,
    set_gravity,
    "videoGravity",
    copy,
    counted::autorelease(string::make("AVLayerVideoGravityResizeAspect"))
);

// ----- Who shows which video -----

fn note(owner: Id, key: &'static str, object: Id) {
    if owner == 0 || object == 0 {
        return;
    }
    let mut table = property_get(owner, key).unwrap_or(0) as Id;
    if table == 0 {
        table = runtime::send(runtime::class_named("NSHashTable"), "weakObjectsHashTable", &[]);
        property_set_object(owner, key, table);
    }
    runtime::send(table, "addObject:", &[object]);
}

fn forget(owner: Id, key: &'static str, object: Id) {
    let table = property_get(owner, key).unwrap_or(0) as Id;
    if table != 0 {
        runtime::send(table, "removeObject:", &[object]);
    }
}

fn noted(owner: Id, key: &'static str) -> Vec<Id> {
    match property_get(owner, key) {
        Some(table) if table != 0 => collections::array_items(runtime::send(table as Id, "allObjects", &[])),
        _ => Vec::new(),
    }
}

/// Makes `item` the player's current one (0: none), and lets it load as it now has somebody to play it.
pub(super) fn give(player: Id, item: Id) {
    let old = player_item(player, 0);
    if old == item {
        return;
    }
    counted::retain(old);
    forget(old, PLAYERS, player);
    property_set_held(player, "item", item);
    note(item, PLAYERS, player);
    kvo_notify(player, "currentItem", old, item);
    counted::release(old);
    if item == 0 {
        set_rate(player, 0.0);
    } else if item_status(item, 0) == 0 {
        playback::probe_item(item, property_get(item, "asset").unwrap_or(0) as Id);
    } else {
        be_ready(player);
    }
    settle(player);
}

// ----- An item's news -----

fn number(value: isize) -> Id {
    counted::autorelease(collections::number_int(value as i64))
}

fn value(object: Id, key: &str) -> Id {
    runtime::send(object, "valueForKey:", &[counted::autorelease(string::make(key))])
}

fn boxed_indefinite_time() -> Id {
    let class = runtime::class_named("NSValue");
    let selector = runtime::sel("valueWithCMTime:");
    let Some(implementation) = runtime::imp_for(class, selector) else {
        return 0;
    };
    let make: extern "C" fn(Class, Sel, CmTime) -> Id = unsafe { std::mem::transmute(implementation) };
    let indefinite = CmTime {
        flags: TIME_VALID | TIME_INDEFINITE,
        ..CmTime::valid(0, 0)
    };
    make(class, selector, indefinite)
}

fn boxed_zero_size() -> Id {
    let class = runtime::class_named("NSValue");
    let selector = runtime::sel("valueWithCGSize:");
    let Some(implementation) = runtime::imp_for(class, selector) else {
        return 0;
    };
    let make: extern "C" fn(Class, Sel, Size) -> Id = unsafe { std::mem::transmute(implementation) };
    make(
        class,
        selector,
        Size {
            width: 0.0,
            height: 0.0,
        },
    )
}

/// Tells everybody that `item` can be played, or can't; its status already says so.
pub(in crate::apple::media::media) fn tell_status(item: Id, old: isize) {
    let status = item_status(item, 0);
    let players = noted(item, PLAYERS);
    for &player in &players {
        be_ready(player);
    }
    // The old film player stands for its own item and has none of these details.
    if status == READY && runtime::responds(item, "presentationSize") {
        let nothing = collections::array_autoreleased(&[]);
        kvo_notify(item, "tracks", nothing, value(item, "tracks"));
        kvo_notify(item, "duration", boxed_indefinite_time(), value(item, "duration"));
        kvo_notify(
            item,
            "presentationSize",
            boxed_zero_size(),
            value(item, "presentationSize"),
        );
        kvo_notify(item, "playbackBufferEmpty", number(1), number(0));
        kvo_notify(item, "loadedTimeRanges", nothing, value(item, "loadedTimeRanges"));
        kvo_notify(item, "playbackLikelyToKeepUp", number(0), number(1));
    }
    kvo_notify(item, "status", number(old), number(status));
    for player in players {
        if status == READY && player_rate(player, 0) != 0.0 {
            super::resume_when_ready(player, item);
        } else {
            settle(player);
            if status != READY && player_rate(player, 0) != 0.0 {
                super::super::queue_player::skip_failed(player, item, super::playback_generation(player));
            }
        }
    }
}

extern "C" fn keeps_up(item: Id, _: Sel) -> bool {
    match streaming::buffering(item) {
        Some(buffer) => buffer.likely_to_keep_up,
        None => item_status(item, 0) == READY,
    }
}

extern "C" fn is_empty(item: Id, selector: Sel) -> bool {
    match streaming::buffering(item) {
        Some(buffer) => buffer.empty,
        None => !keeps_up(item, selector),
    }
}

extern "C" fn is_full(item: Id, _: Sel) -> bool {
    streaming::buffering(item).is_some_and(|buffer| buffer.full)
}

/// What is buffered of a remote video; all of a local one once it is ready, as it lies on the phone.
extern "C" fn loaded(item: Id, _: Sel) -> Id {
    match streaming::ranges(item, false) {
        Some(ranges) => time_ranges(&ranges),
        None => whole_video(item),
    }
}

extern "C" fn seekable(item: Id, _: Sel) -> Id {
    match streaming::ranges(item, true) {
        Some(ranges) => time_ranges(&ranges),
        None => whole_video(item),
    }
}

fn whole_video(item: Id) -> Id {
    if item_status(item, 0) != READY {
        return collections::array_autoreleased(&[]);
    }
    let selector = runtime::sel("duration");
    let Some(implementation) = runtime::imp_for(item, selector) else {
        return collections::array_autoreleased(&[]);
    };
    let duration: extern "C" fn(Id, Sel) -> CmTime = unsafe { std::mem::transmute(implementation) };
    range_values(&[[CmTime::valid(0, 1), duration(item, selector)]])
}

/// `(start, length)` pairs in seconds as `NSValue`s holding `CMTimeRange`s.
fn time_ranges(ranges: &[(f64, f64)]) -> Id {
    let time = |seconds: f64| CmTime::valid((seconds * 1e6).round() as i64, 1_000_000);
    let ranges: Vec<[CmTime; 2]> = ranges
        .iter()
        .map(|&(start, length)| [time(start), time(length)])
        .collect();
    range_values(&ranges)
}

fn range_values(ranges: &[[CmTime; 2]]) -> Id {
    let values: Vec<Id> = ranges
        .iter()
        .map(|range| {
            runtime::send(
                runtime::class_named("NSValue"),
                "valueWithCMTimeRange:",
                &[range.as_ptr() as usize],
            )
        })
        .collect();
    collections::array_autoreleased(&values)
}

/// A remote video buffered more or ran out: tells of the buffer and brings the player's state up to date.
pub(in crate::apple::media::media) fn buffering_changed(item: Id, player: Id) {
    let Some(buffer) = streaming::buffering(item) else {
        return;
    };
    if item_status(item, 0) != READY {
        return;
    }
    for (key, stored, now) in [
        ("playbackBufferEmpty", "toldBufferEmpty", buffer.empty),
        ("playbackLikelyToKeepUp", "toldKeepsUp", buffer.likely_to_keep_up),
        ("playbackBufferFull", "toldBufferFull", buffer.full),
    ] {
        let told = property_get(item, stored).unwrap_or(0) != 0;
        if told != now {
            property_set(item, stored, u64::from(now));
            kvo_notify(item, key, number(isize::from(told)), number(isize::from(now)));
        }
    }
    let nothing = collections::array_autoreleased(&[]);
    kvo_notify(item, "loadedTimeRanges", nothing, value(item, "loadedTimeRanges"));
    kvo_notify(item, "seekableTimeRanges", nothing, value(item, "seekableTimeRanges"));
    if player != 0 {
        settle(player);
    }
}

extern "C" fn forward_end_time(item: Id, _: Sel) -> CmTime {
    match super::loop_end_seconds(item) {
        Some(seconds) => CmTime::valid((seconds * 1e6).round() as i64, 1_000_000),
        None => no_time(item, 0),
    }
}

extern "C" fn no_time(_: Id, _: Sel) -> CmTime {
    CmTime {
        flags: 0,
        ..CmTime::valid(0, 0)
    }
}

// ----- The player's rate and state -----

/// A player is ready once it got a first item to look at, even one that can't be played.
fn be_ready(player: Id) {
    if property_get(player, "playerReady") != Some(1) {
        property_set(player, "playerReady", 1);
        kvo_notify(player, "status", number(0), number(READY));
    }
}

extern "C" fn player_status(player: Id, _: Sel) -> isize {
    property_get(player, "playerReady").unwrap_or(0) as isize
}

/// Sets how fast the player goes and tells of it; `settle` has to follow.
pub(super) fn set_rate(player: Id, rate: f32) {
    let old = player_rate(player, 0);
    if old != rate {
        property_set(player, "rate", u64::from(rate.to_bits()));
        let boxed = |rate: f32| counted::autorelease(collections::number_float(f64::from(rate)));
        kvo_notify(player, "rate", boxed(old), boxed(rate));
        let item = player_item(player, 0);
        if item != 0 {
            let now = playback::item_time_at_host(item, mach::now_nanos());
            super::super::metrics_events::publish_rate_change(item, f64::from(old), f64::from(rate), now);
        }
    }
}

pub(super) fn waits_to_minimize_stalling(player: Id) -> bool {
    waits(player, 0)
}

/// Marks `player` as evaluating its buffering rate and brings `timeControlStatus` to `WAITING`.
pub(super) fn begin_waiting(player: Id) {
    property_set(player, "waitingEvaluating", 1);
    settle(player);
}

/// Whether `player` waits for its item to be ready.
pub(in crate::apple::media::media) fn is_waiting(player: Id) -> bool {
    property_get(player, "waitingEvaluating").unwrap_or(0) != 0
}

/// Clears the transient buffering-evaluation state on `player`.
pub(super) fn clear_waiting(player: Id) {
    property_set(player, "waitingEvaluating", 0);
}

/// Brings the player's state and its layers up to date, telling of what changed.
pub(in crate::apple::media::media) fn settle(player: Id) {
    let item = player_item(player, 0);
    let ready = item != 0 && item_status(item, 0) == READY && !streaming::is_waiting(item);
    let evaluating = property_get(player, "waitingEvaluating").unwrap_or(0) != 0;
    let new = match (player_rate(player, 0) != 0.0, ready && !evaluating) {
        (false, _) => PAUSED,
        (true, false) => WAITING,
        (true, true) => PLAYING,
    };
    let old = state(player, 0);
    if old != new {
        property_set(player, "timeControl", new as u64);
        kvo_notify(player, "timeControlStatus", number(old), number(new));
    }
    noted(player, LAYERS).into_iter().for_each(settle_layer);
}

extern "C" fn state(player: Id, _: Sel) -> isize {
    property_get(player, "timeControl").unwrap_or(0) as isize
}

extern "C" fn why_waiting(player: Id, selector: Sel) -> Id {
    if state(player, selector) != WAITING {
        return 0;
    }
    let item = player_item(player, 0);
    let evaluating = property_get(player, "waitingEvaluating").unwrap_or(0) != 0;
    if item != 0 && item_status(item, 0) == READY && !evaluating {
        return counted::autorelease(string::make("AVPlayerWaitingToMinimizeStallsReason"));
    }
    let reason = if item == 0 || item_status(item, 0) == 2 {
        "AVPlayerWaitingWithNoItemToPlayReason"
    } else if evaluating || item_status(item, 0) == 0 {
        "AVPlayerWaitingWhileEvaluatingBufferingRateReason"
    } else {
        "AVPlayerWaitingWithNoItemToPlayReason"
    };
    counted::autorelease(string::make(reason))
}

// ----- Layers -----

extern "C" fn layer_set_player(this: Id, _selector: Sel, player: Id) {
    let old = property_get(this, "player").unwrap_or(0) as Id;
    if old != 0 && old != player {
        close_video_of(old);
    }
    put_on(this, player);
}

extern "C" fn layer_player(this: Id, _selector: Sel) -> Id {
    property_get(this, "player").unwrap_or(0) as Id
}

extern "C" fn layer_with_player(class: Class, _selector: Sel, player: Id) -> Id {
    let object = runtime::alloc_instance(class);
    put_on(object, player);
    object
}

/// Returns all `AVPlayer` instances currently holding `item`.
pub(super) fn players_of(item: Id) -> Vec<Id> {
    noted(item, PLAYERS)
}

/// Returns all `AVPlayerLayer` instances currently attached to `player`.
pub(in crate::apple::media::media) fn layers_of(player: Id) -> Vec<Id> {
    noted(player, LAYERS)
}

/// Notes that `layer` shows what `player` plays; the layer hears a little later whether there is a picture.
fn put_on(layer: Id, player: Id) {
    let old = property_get(layer, "player").unwrap_or(0) as Id;
    if old != 0 {
        forget(old, LAYERS, layer);
    }
    property_set(layer, "player", player as u64);
    note(player, LAYERS, layer);
    counted::retain(layer);
    post(Work::Native(Box::new(move || {
        settle_layer(layer);
        if player != 0 {
            super::super::composition_layer::layer_attached(player, layer);
            streaming::layer_attached(player);
        }
        counted::release(layer);
    })));
}

fn settle_layer(layer: Id) {
    let ready = layer_ready(layer, 0);
    let told = property_get(layer, "readyTold").unwrap_or(0) != 0;
    if ready != told {
        property_set(layer, "readyTold", u64::from(ready));
        kvo_notify(
            layer,
            "readyForDisplay",
            collections::number_bool(told),
            collections::number_bool(ready),
        );
    }
}

extern "C" fn layer_ready(layer: Id, _: Sel) -> bool {
    let player = property_get(layer, "player").unwrap_or(0) as Id;
    let item = if player == 0 { 0 } else { player_item(player, 0) };
    item != 0 && item_status(item, 0) == READY
}

extern "C" fn video_place(layer: Id, _: Sel) -> Rect {
    let selector = runtime::sel("bounds");
    match runtime::imp_for(layer, selector) {
        Some(implementation) => {
            let bounds: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(implementation) };
            bounds(layer, selector)
        }
        None => Rect::default(),
    }
}

// ----- Time observers -----

fn observers() -> MutexGuard<'static, Option<HashMap<Id, TimeObserver>>> {
    OBSERVERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn drop_observer(token: Id) {
    let gone = observers().as_mut().and_then(|table| table.remove(&token));
    if let Some(gone) = gone {
        block_release(gone.block as *mut BlockHeader);
    }
}

fn observe(player: Id, queue: usize, block: usize, moments: Moments) -> Id {
    let token = runtime::alloc_instance(runtime::class_named("_GBAVPlayerTimeObserver"));
    counted::track(token, drop_observer);
    if block != 0 {
        let observer = TimeObserver {
            player,
            queue,
            block: block_copy(block as *mut BlockHeader) as usize,
            moments,
            seen: None,
        };
        observers().get_or_insert_with(HashMap::new).insert(token, observer);
        post_after(0.0, Box::new(move || look(token)));
    }
    counted::autorelease(token)
}

extern "C" fn add_periodic(player: Id, _: Sel, interval: CmTime, queue: usize, block: usize) -> Id {
    let seconds = super::cm_time_get_seconds(interval);
    let seconds = if seconds.is_finite() {
        seconds.max(SOONEST_LOOK)
    } else {
        f64::INFINITY
    };
    observe(player, queue, block, Moments::Every(seconds))
}

extern "C" fn add_boundary(player: Id, _: Sel, times: Id, queue: usize, block: usize) -> Id {
    let selector = runtime::sel("CMTimeValue");
    let times = collections::array_items(times).into_iter().filter_map(|time| {
        let implementation = runtime::imp_for(time, selector)?;
        let read: extern "C" fn(Id, Sel) -> CmTime = unsafe { std::mem::transmute(implementation) };
        Some(super::cm_time_get_seconds(read(time, selector)))
    });
    observe(player, queue, block, Moments::At(times.collect()))
}

extern "C" fn remove_observer(_: Id, _: Sel, token: Id) {
    drop_observer(token);
}

/// Looks where the video is, tells the block if its moment has come, and plans the next look.
fn look(token: Id) {
    let Some(player) = observers()
        .as_ref()
        .and_then(|table| table.get(&token))
        .map(|observer| observer.player)
    else {
        return;
    };
    let item = player_item(player, 0);
    let plays = item != 0 && state(player, 0) == PLAYING;
    let time = playback::time_at(item, mach::now_nanos());
    let mut next = LATEST_LOOK;
    if plays {
        next = reach(token, super::cm_time_get_seconds(time), time);
    }
    post_after(next.clamp(SOONEST_LOOK, LATEST_LOOK), Box::new(move || look(token)));
}

/// Tells the block of `token` if `now` passed one of its moments; answers how far the next one is.
fn reach(token: Id, now: f64, time: CmTime) -> f64 {
    let (queue, block, moments, seen) = {
        let mut table = observers();
        let Some(observer) = table.as_mut().and_then(|table| table.get_mut(&token)) else {
            return LATEST_LOOK;
        };
        // A copy of its own, as the game may take the observer away meanwhile.
        let block = block_copy(observer.block as *mut BlockHeader) as usize;
        (
            observer.queue,
            block,
            observer.moments.clone(),
            observer.seen.replace(now),
        )
    };
    let (told, next) = match &moments {
        Moments::Every(interval) => {
            let step = (now / interval).floor();
            let is_new = seen.is_none_or(|seen| (seen / interval).floor() != step);
            (usize::from(is_new), (step + 1.0) * interval - now)
        }
        Moments::At(times) => {
            // Backwards means that the game went to another place in the video.
            let from = seen.filter(|&seen| seen <= now).unwrap_or(-1.0);
            let told = times.iter().filter(|&&at| from < at && at <= now).count();
            let next = times.iter().map(|at| at - now).filter(|&left| left > 0.0);
            (told, next.fold(LATEST_LOOK, f64::min))
        }
    };
    let with_time = matches!(moments, Moments::Every(_));
    let call = move || {
        for _ in 0..told {
            let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
            if with_time {
                let invoke: extern "C" fn(usize, CmTime) = unsafe { std::mem::transmute(invoke) };
                invoke(block, time);
            } else {
                let invoke: extern "C" fn(usize) = unsafe { std::mem::transmute(invoke) };
                invoke(block);
            }
        }
        block_release(block as *mut BlockHeader);
    };
    if queue == 0 || told == 0 {
        call();
    } else {
        done_blocks::run(queue, call);
    }
    next
}

/// The player's video ended: every moment up to its effective end has come.
pub(super) fn reach_end(player: Id, item: Id) {
    let tokens: Vec<Id> = observers().as_ref().map_or_else(Vec::new, |table| {
        table
            .iter()
            .filter(|(_, observer)| observer.player == player)
            .map(|(&token, _)| token)
            .collect()
    });
    if tokens.is_empty() {
        return;
    }
    let end_seconds = super::effective_end_seconds(item);
    if end_seconds.is_finite() {
        let end = CmTime::valid((end_seconds * 1e6).round() as i64, 1_000_000);
        for token in tokens {
            reach(token, end_seconds, end);
        }
    }
}
