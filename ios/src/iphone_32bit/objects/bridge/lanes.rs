//! Message routing counters and `objc_msgSend` fast-path lane management.
//!
//! Used by `bridge::guest_send`, `wire::install_program`, and `crate::iphone_32bit::register_bridge_hooks`
//! to log message stats when enabled and populate or clear translated `SendCache` lanes when
//! methods or KVO observers change. Uses `arm32_bridge::{engine::runtime, translator::send_cache}`,
//! `crate::apple::shared::object`, `crate::apple_objects::runtime`, and `crate::loader::report`.
//!
//! Main parts, in order: constants and statics, `Route`, public lane controls (`use_lane`,
//! `forget_lanes`), and internal stats and lane-insertion helpers.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use arm32_bridge::engine::runtime as engine_runtime;
use arm32_bridge::translator::send_cache::SendCache;
use rustc_hash::FxHashMap as HashMap;

use crate::apple::shared::object as shared_object;
use crate::apple_objects::runtime;
use crate::loader::report;

use super::super::classes::FORGOTTEN;
use super::{Bridge, GuestSide};

const ROUTE_COUNT: usize = 6;
const STATS_SAMPLE_INTERVAL: u64 = 1024;
const STATS_LOG_INTERVAL_SECONDS: u64 = 10;
const TOP_FORWARDED_LIMIT: usize = 5;
const TOP_LOOKED_UP_LIMIT: usize = 8;

static MESSAGE_COUNTS: [AtomicU64; ROUTE_COUNT] = [const { AtomicU64::new(0) }; ROUTE_COUNT];
/// Forwarded messages (`"-[Class selector]"`) since the last stats line.
static FORWARDED: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);
/// Messages looked up by name (not remembered) since the last stats line.
static LOOKED_UP: Mutex<Option<HashMap<String, u64>>> = Mutex::new(None);
/// Every lane in use (`use_lane`), emptied when KVO starts announcing a
/// setter (`apple::shared::object`), without the bridge's lock.
static LANES: Mutex<Vec<&'static SendCache>> = Mutex::new(Vec::new());

/// How a guest message was sent (stats mode, see `count_message`).
#[derive(Clone, Copy)]
pub(crate) enum Route {
    /// A remembered game method (game -> game, no lookup by name).
    CachedGame,
    /// A game method found by name.
    Game,
    /// A remembered host method by the general plan.
    CachedHost,
    /// A host method found by name.
    Host,
    /// `objc_msgSendSuper2` and its stret twin.
    Super,
    /// No method: Apple's forwarding steps.
    Forwarded,
}

/// Game methods go into `lane` from now on (see `offer_to_lane`).
pub fn use_lane(bridge: &mut Bridge, lane: &'static SendCache) {
    bridge.classes.use_lane(lane);
    let mut lanes = LANES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !lanes.iter().any(|existing| std::ptr::eq(*existing, lane)) {
        lanes.push(lane);
    }
}

/// Empties every lane (a setter is now observed: its messages must reach
/// `send_from_guest`, which announces them).
pub fn forget_lanes() {
    for lane in LANES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).iter() {
        lane.clear();
    }
}

/// Stats mode (`ARM32_STATS=1` / `debug.arm32bridge.stats=1`): counts each guest
/// message by route and logs an `[objc] messages` line every 10 s.
pub(crate) fn count_message(route: Route) {
    if !engine_runtime::stats_enabled() {
        return;
    }
    MESSAGE_COUNTS[route as usize].fetch_add(1, Ordering::Relaxed);
    static SEEN: AtomicU64 = AtomicU64::new(0);
    static LAST_LINE: AtomicU64 = AtomicU64::new(0);
    if !SEEN
        .fetch_add(1, Ordering::Relaxed)
        .is_multiple_of(STATS_SAMPLE_INTERVAL)
    {
        return;
    }
    let now = report::seconds_since_start() as u64;
    let last = LAST_LINE.load(Ordering::Relaxed);
    if now < last + STATS_LOG_INTERVAL_SECONDS
        || LAST_LINE
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
    {
        return;
    }
    let counts: Vec<u64> = MESSAGE_COUNTS
        .iter()
        .map(|counter| counter.swap(0, Ordering::Relaxed))
        .collect();
    let total = counts.iter().sum::<u64>().max(1);
    let game_to_game = (counts[Route::CachedGame as usize] + counts[Route::Game as usize]) * 100 / total;
    crate::log!(
        "[objc] messages since {last} s: cached game {}, game {}, cached host {}, host {}, super {}, forwarded {}; game->game {game_to_game}%; remembered ones forgotten {} times; most forwarded: {}; most looked up: {}",
        counts[0],
        counts[1],
        counts[2],
        counts[3],
        counts[4],
        counts[5],
        FORGOTTEN.swap(0, Ordering::Relaxed),
        most_counted(&FORWARDED, TOP_FORWARDED_LIMIT),
        most_counted(&LOOKED_UP, TOP_LOOKED_UP_LIMIT)
    );
}

/// Stats mode: a forwarded message, named for the stats line.
pub(super) fn count_forwarded(bridge: &Bridge, isa: u32, name: &str) {
    count_named(&FORWARDED, bridge, isa, name, "");
    count_message(Route::Forwarded);
}

/// Stats mode: records a looked-up message name for the stats line.
pub(super) fn count_looked_up(bridge: &Bridge, isa: u32, name: &str, tag: &str) {
    count_named(&LOOKED_UP, bridge, isa, name, tag);
}

/// `objc_msgSend`'s lane (`translator::send_cache`) takes the game method
/// `implementation` that answers `(isa, selector)`, so translated code jumps
/// to it straight; not a setter KVO announces, nor while tracing.
pub(super) fn offer_to_lane(bridge: &mut Bridge, guest: &dyn GuestSide, isa: u32, selector: u32, implementation: u32) {
    let Some(lane) = bridge.classes.lane() else { return };
    if runtime::message_trace_on() {
        return;
    }
    let setters = shared_object::SETTERS_ADDED.load(Ordering::SeqCst);
    if shared_object::kvo_active() && shared_object::is_observed_setter(bridge.host_sel(guest, selector)) {
        return;
    }
    lane.put(isa, selector, implementation);
    // A setter became observed meanwhile: it may be this one.
    if shared_object::SETTERS_ADDED.load(Ordering::SeqCst) != setters {
        lane.clear();
    }
}

/// The `limit` most counted names of `map`, emptying it.
fn most_counted(map: &Mutex<Option<HashMap<String, u64>>>, limit: usize) -> String {
    let mut counted: Vec<(String, u64)> = map
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take()
        .unwrap_or_default()
        .into_iter()
        .collect();
    counted.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    let top: Vec<String> = counted
        .iter()
        .take(limit)
        .map(|(message, count)| format!("{message} {count}"))
        .collect();
    if top.is_empty() {
        "none".to_string()
    } else {
        top.join(", ")
    }
}

/// Stats mode: one more of the message `"-[Class selector]"` (after `tag`) in `map`.
fn count_named(map: &Mutex<Option<HashMap<String, u64>>>, bridge: &Bridge, isa: u32, name: &str, tag: &str) {
    if !engine_runtime::stats_enabled() {
        return;
    }
    let (class, meta) = bridge.class_display(isa);
    let message = format!("{tag}{}[{class} {name}]", if meta { "+" } else { "-" });
    *map.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::default)
        .entry(message)
        .or_insert(0) += 1;
}
