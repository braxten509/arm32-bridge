//! `AVQueuePlayer`, which plays one video after another, and `AVPlayerLooper`, which plays one over and over.
//!
//! Used by `super::register` and `super::video_player` (`announce_end`). Uses `super::video_player`,
//! `crate::apple::core_data::{collections, foundation}`, `crate::apple::shared` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `announce_end`, and the methods of the queue and of the looper.
//!
//! The video playing is the player's current item; a queue keeps only those after it.

use super::video_player::{close_video_of, playback_generation, reset_for_loop, set_loop_end_seconds};
use crate::apple::core_data::{collections, foundation, run_loop};
use crate::apple::media::core_video::{
    CmTime, CmTimeRange, TIME_INDEFINITE, TIME_NEGATIVE_INFINITY, TIME_POSITIVE_INFINITY, TIME_VALID,
};
use crate::apple::media::video_assets;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_held, property_set_object};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
/// What still has to play after the current item.
const WAITING: &str = "queuedItems";
const LOOPER: &str = "playerLooper";
const LOOPED_ITEMS: &str = "loopedItems";
const LOOPED_PLAYER: &str = "loopedPlayer";
const LOOP_COUNT: &str = "loopCount";
const LOOP_START_SECONDS: &str = "loopStartSeconds";
const LOOP_END_SECONDS: &str = "loopEndSeconds";
const IS_LOOPING: &str = "isLooping";
const LOOPER_STATUS: &str = "looperStatus";
const ADVANCE_AT_END: isize = 0;
/// `AVPlayerLooperItemOrderingLoopingItemsFollowExistingItems`.
const COPIES_COME_LAST: isize = 1;
const STATUS_UNKNOWN: isize = 0;
const STATUS_READY: isize = 1;
const STATUS_FAILED: isize = 2;
const STATUS_CANCELLED: isize = 3;
/// Copies of the video a looper keeps in the queue, so that the next is always ready.
const LOOPED_COPIES: usize = 3;

pub(super) fn register() {
    let queue = define_class("AVQueuePlayer", "AVPlayer", INSTANCE_SIZE);
    class_methods(queue, &[("queuePlayerWithItems:", queue_with_items as usize)]);
    methods(
        queue,
        &[
            ("initWithItems:", queue_init_with_items as usize),
            ("items", queue_items as usize),
            ("advanceToNextItem", queue_advance as usize),
            ("canInsertItem:afterItem:", queue_can_insert as usize),
            ("insertItem:afterItem:", queue_insert as usize),
            ("removeItem:", queue_remove as usize),
            ("removeAllItems", queue_remove_all as usize),
        ],
    );
    let looper = define_class("AVPlayerLooper", "NSObject", INSTANCE_SIZE);
    class_methods(
        looper,
        &[
            ("playerLooperWithPlayer:templateItem:", looper_with_item as usize),
            (
                "playerLooperWithPlayer:templateItem:timeRange:",
                looper_with_range as usize,
            ),
        ],
    );
    methods(
        looper,
        &[
            ("initWithPlayer:templateItem:timeRange:", looper_init as usize),
            (
                "initWithPlayer:templateItem:timeRange:existingItemsOrdering:",
                looper_init_in_order as usize,
            ),
            ("disableLooping", looper_stop as usize),
            ("loopCount", looper_count as usize),
            ("loopingPlayerItems", looper_items as usize),
            ("status", looper_status as usize),
        ],
    );
    stored_settings(looper, &[("error", Setting::Object)]);
}

/// Tells the game that `item` has ended, then goes on as its player should.
pub(super) fn announce_end(player: Id, item: Id) {
    foundation::post("AVPlayerItemDidPlayToEndTimeNotification", item, 0);
    let is_queue = runtime::is_kind_of(player, runtime::class_named("AVQueuePlayer"));
    let action = runtime::send(player, "actionAtItemEnd", &[]) as isize;
    // The game may have put on something else when it heard.
    if is_queue && action == ADVANCE_AT_END && current(player) == item {
        go_on(player, true, true);
    }
}

/// Advances an `AVQueuePlayer` past a failed item without posting an end-of-playback notification.
///
/// Every failed item comes through here, and the step waits for the next turn of the run loop: going on at once
/// would put on the next item, which may fail too and come back one call deeper for each missing file.
pub(super) fn skip_failed(player: Id, item: Id, playback_number: u64) {
    if !runtime::is_kind_of(player, runtime::class_named("AVQueuePlayer")) {
        return;
    }
    counted::retain(player);
    counted::retain(item);
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let action = runtime::send(player, "actionAtItemEnd", &[]) as isize;
        if action == ADVANCE_AT_END && current(player) == item && playback_generation(player) == playback_number {
            // A looper does not take a failed copy back, or it would try the same file for ever.
            go_on(player, true, false);
        }
        counted::release(item);
        counted::release(player);
    })));
}

// ----- The queue -----

fn current(player: Id) -> Id {
    property_get(player, "item").unwrap_or(0) as Id
}

fn waiting(player: Id) -> Vec<Id> {
    property_get(player, WAITING).map_or_else(Vec::new, |list| collections::array_items(list as Id))
}

fn set_waiting(player: Id, items: &[Id]) {
    let list = collections::array_from(items);
    property_set_object(player, WAITING, list);
    counted::release(list);
}

/// Puts on the next video, playing it if asked to. With `loops_back`, a looped one goes to the end of the queue.
fn go_on(player: Id, plays: bool, loops_back: bool) {
    let ended = current(player);
    let mut items = waiting(player);
    let looper = property_get(player, LOOPER).unwrap_or(0) as Id;
    let is_looped = || property_get(looper, IS_LOOPING) == Some(1) && looped_items(looper).contains(&ended);
    if loops_back && ended != 0 && looper != 0 && is_looped() {
        let start_seconds = f64::from_bits(property_get(looper, LOOP_START_SECONDS).unwrap_or(0));
        reset_for_loop(ended, start_seconds);
        property_set(looper, LOOP_COUNT, property_get(looper, LOOP_COUNT).unwrap_or(0) + 1);
        items.push(ended);
    }
    counted::retain(ended);
    let next = if items.is_empty() { 0 } else { items.remove(0) };
    counted::retain(next);
    set_waiting(player, &items);
    runtime::send(player, "replaceCurrentItemWithPlayerItem:", &[next]);
    if next != 0 && plays {
        runtime::send(player, "play", &[]);
    }
    counted::release(next);
    counted::release(ended);
}

extern "C" fn queue_with_items(class: Class, selector: Sel, items: Id) -> Id {
    counted::autorelease(queue_init_with_items(runtime::alloc_instance(class), selector, items))
}

extern "C" fn queue_init_with_items(this: Id, _: Sel, items: Id) -> Id {
    let items = if items == 0 {
        Vec::new()
    } else {
        collections::array_items(items)
    };
    if let Some((&first, rest)) = items.split_first() {
        runtime::send(this, "replaceCurrentItemWithPlayerItem:", &[first]);
        set_waiting(this, rest);
    }
    this
}

extern "C" fn queue_items(this: Id, _: Sel) -> Id {
    let mut items = waiting(this);
    if current(this) != 0 {
        items.insert(0, current(this));
    }
    collections::array_autoreleased(&items)
}

extern "C" fn queue_advance(this: Id, _: Sel) {
    let was_playing = f32::from_bits(property_get(this, "rate").unwrap_or(0) as u32) != 0.0;
    if was_playing {
        close_video_of(this);
    }
    go_on(this, was_playing, true);
}

extern "C" fn queue_can_insert(this: Id, _: Sel, item: Id, after: Id) -> bool {
    let has = |wanted: Id| current(this) == wanted || waiting(this).contains(&wanted);
    item != 0 && !has(item) && (after == 0 || has(after))
}

extern "C" fn queue_insert(this: Id, selector: Sel, item: Id, after: Id) {
    if !queue_can_insert(this, selector, item, after) {
        return;
    }
    if current(this) == 0 {
        runtime::send(this, "replaceCurrentItemWithPlayerItem:", &[item]);
        return;
    }
    let mut items = waiting(this);
    let place = match items.iter().position(|&known| known == after) {
        Some(found) => found + 1,
        None if after == 0 => items.len(),
        None => 0,
    };
    items.insert(place, item);
    set_waiting(this, &items);
}

extern "C" fn queue_remove(this: Id, selector: Sel, item: Id) {
    if item != 0 && current(this) == item {
        return queue_advance(this, selector);
    }
    let mut items = waiting(this);
    items.retain(|&known| known != item);
    set_waiting(this, &items);
}

extern "C" fn queue_remove_all(this: Id, _: Sel) {
    set_waiting(this, &[]);
    runtime::send(this, "replaceCurrentItemWithPlayerItem:", &[0]);
}

// ----- The looper -----

fn looped_items(looper: Id) -> Vec<Id> {
    property_get(looper, LOOPED_ITEMS).map_or_else(Vec::new, |list| collections::array_items(list as Id))
}

fn finite_time_seconds(time: CmTime) -> Option<f64> {
    let non_finite = TIME_INDEFINITE | TIME_POSITIVE_INFINITY | TIME_NEGATIVE_INFINITY;
    if time.flags & TIME_VALID == 0 || time.flags & non_finite != 0 || time.timescale <= 0 {
        return None;
    }
    let seconds = time.value as f64 / time.timescale as f64;
    seconds.is_finite().then_some(seconds)
}

fn range_bounds(range: CmTimeRange) -> (f64, Option<f64>) {
    let start = finite_time_seconds(range.start)
        .filter(|&seconds| seconds > 0.0)
        .unwrap_or(0.0);
    let end = finite_time_seconds(range.duration)
        .filter(|&duration| duration > 0.0)
        .map(|duration| start + duration);
    (start, end)
}

extern "C" fn looper_with_item(class: Class, _: Sel, player: Id, item: Id) -> Id {
    counted::autorelease(start_looping(
        runtime::alloc_instance(class),
        player,
        item,
        false,
        0.0,
        None,
    ))
}

extern "C" fn looper_with_range(class: Class, _: Sel, player: Id, item: Id, range: CmTimeRange) -> Id {
    let (start_seconds, end_seconds) = range_bounds(range);
    counted::autorelease(start_looping(
        runtime::alloc_instance(class),
        player,
        item,
        false,
        start_seconds,
        end_seconds,
    ))
}

extern "C" fn looper_init(this: Id, _: Sel, player: Id, item: Id, range: CmTimeRange) -> Id {
    let (start_seconds, end_seconds) = range_bounds(range);
    start_looping(this, player, item, false, start_seconds, end_seconds)
}

extern "C" fn looper_init_in_order(this: Id, _: Sel, player: Id, item: Id, range: CmTimeRange, ordering: isize) -> Id {
    let (start_seconds, end_seconds) = range_bounds(range);
    start_looping(
        this,
        player,
        item,
        ordering == COPIES_COME_LAST,
        start_seconds,
        end_seconds,
    )
}

/// Probes the template item asynchronously, then either populates the queue or fails the looper.
fn start_looping(
    looper: Id,
    player: Id,
    template: Id,
    copies_last: bool,
    start_seconds: f64,
    end_seconds: Option<f64>,
) -> Id {
    property_set(looper, LOOPER_STATUS, STATUS_UNKNOWN as u64);
    property_set(looper, IS_LOOPING, 0);
    property_set(looper, LOOP_START_SECONDS, start_seconds.to_bits());
    property_set(looper, LOOP_END_SECONDS, end_seconds.map_or(0, f64::to_bits));
    if player == 0 || template == 0 {
        property_set(looper, LOOPER_STATUS, STATUS_FAILED as u64);
        return looper;
    }
    property_set(looper, LOOPED_PLAYER, player as u64);
    let asset = runtime::send(template, "asset", &[]);
    counted::retain(looper);
    counted::retain(player);
    counted::retain(template);
    counted::retain(asset);
    let work = move || {
        let outcome = match video_assets::asset_path(asset) {
            Some(path) => match video_assets::file_tracks(&path) {
                Ok(tracks) if !tracks.is_empty() => Ok(()),
                Ok(_) => Err("Template asset has no playable tracks".to_string()),
                Err(message) => Err(message),
            },
            None => Err("Template asset has no readable path".to_string()),
        };
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            finish_loop_setup(looper, player, template, asset, copies_last, outcome);
            counted::release(asset);
            counted::release(template);
            counted::release(player);
            counted::release(looper);
        })));
    };
    if !video_assets::is_ready(asset) {
        video_assets::gather_then(asset, work);
    } else if std::thread::Builder::new()
        .name("ios-looper-probe".into())
        .spawn(work)
        .is_err()
    {
        counted::release(asset);
        counted::release(template);
        counted::release(player);
        counted::release(looper);
    }
    looper
}

fn finish_loop_setup(looper: Id, player: Id, template: Id, asset: Id, copies_last: bool, outcome: Result<(), String>) {
    if looper_status(looper, 0) != STATUS_UNKNOWN {
        return;
    }
    if let Err(message) = outcome {
        let error = extras::error("AVFoundationErrorDomain", -11800, &message);
        property_set_held(looper, "error", error);
        property_set(looper, LOOPER_STATUS, STATUS_FAILED as u64);
        property_set(looper, IS_LOOPING, 0);
        return;
    }
    let start_seconds = f64::from_bits(property_get(looper, LOOP_START_SECONDS).unwrap_or(0));
    let end_seconds = property_get(looper, LOOP_END_SECONDS)
        .filter(|&bits| bits != 0)
        .map(f64::from_bits);
    let copies: Vec<Id> = (0..LOOPED_COPIES)
        .map(|_| {
            let copy = runtime::alloc_instance(runtime::class_named("AVPlayerItem"));
            let initialized = runtime::send(copy, "initWithAsset:", &[asset]);
            set_loop_end_seconds(initialized, end_seconds);
            reset_for_loop(initialized, start_seconds);
            initialized
        })
        .collect();
    let list = collections::array_from(&copies);
    property_set_object(looper, LOOPED_ITEMS, list);
    counted::release(list);
    let was_playing = f32::from_bits(property_get(player, "rate").unwrap_or(0) as u32) != 0.0;
    let old = current(player);
    let known = std::iter::once(old).chain(waiting(player));
    let known: Vec<Id> = known.filter(|&item| item != 0 && item != template).collect();
    let mut queue = if copies_last {
        [&known[..], &copies[..]].concat()
    } else {
        [&copies[..], &known[..]].concat()
    };
    let first = queue.remove(0);
    counted::retain(first);
    set_waiting(player, &queue);
    runtime::send(player, "replaceCurrentItemWithPlayerItem:", &[first]);
    counted::release(first);
    copies.into_iter().for_each(counted::release);
    property_set_object(player, LOOPER, looper);
    property_set(looper, IS_LOOPING, 1);
    property_set(looper, LOOPER_STATUS, STATUS_READY as u64);
    if was_playing {
        runtime::send(player, "play", &[]);
    }
}

/// Lets the video playing end, and what waits behind it; preserves a failed status.
extern "C" fn looper_stop(this: Id, _: Sel) {
    property_set(this, IS_LOOPING, 0);
    if looper_status(this, 0) != STATUS_FAILED {
        property_set(this, LOOPER_STATUS, STATUS_CANCELLED as u64);
    }
    let player = property_get(this, LOOPED_PLAYER).unwrap_or(0) as Id;
    if player != 0 && property_get(player, LOOPER) == Some(this as u64) {
        let copies = looped_items(this);
        let mut items = waiting(player);
        items.retain(|item| !copies.contains(item));
        set_waiting(player, &items);
    }
}

extern "C" fn looper_count(this: Id, _: Sel) -> isize {
    property_get(this, LOOP_COUNT).unwrap_or(0) as isize
}

extern "C" fn looper_items(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&looped_items(this))
}

extern "C" fn looper_status(this: Id, _: Sel) -> isize {
    property_get(this, LOOPER_STATUS).unwrap_or(STATUS_UNKNOWN as u64) as isize
}
