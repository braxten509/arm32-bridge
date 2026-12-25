//! Native video-screen bridge, Apple callback blocks, and `AVPlayer` playback classes.
//!
//! Used by `super::{mod, movie_player}`, `crate::loader::android`, `crate::fw::{pictures, uikit}`,
//! and framework modules creating Apple callback blocks. Uses `crate::apple::shared::{object,
//! properties, stubs}`, `crate::apple_objects::runtime`, `crate::apple_system::mach`,
//! `crate::fw::{collections, foundation, runloop, string, uikit}`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `CMTime` flag constants and shared video-screen statics, `VideoScreen`
//! and `CmTime` types, public video-screen and callback functions, `register`, module-internal
//! playback helpers, and private `AVPlayer` Objective-C and `CMTimeGetSeconds` handlers.

use super::movie_player::movie_player_ended;
use super::queue_player::announce_end;
use crate::apple::core_data::collections;
use crate::apple::core_data::run_loop;
use crate::apple::core_data::string;
use crate::apple::screens::views;
use crate::apple::shared::object::{self, class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_held};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple::shared::stubs::{ignore_object, return_nothing};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader, MALLOC_BLOCK_CLASS};
use crate::loader::symbols::{leak, Registry};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

const TIME_VALID: u32 = 1;
const TIME_POSITIVE_INFINITY: u32 = 4;
const TIME_NEGATIVE_INFINITY: u32 = 8;
const TIME_INDEFINITE: u32 = 16;
const DEFAULT_TIMESCALE: i32 = 600;
const STATUS_READY_TO_PLAY: isize = 1;
const BLOCK_IS_GLOBAL_FLAG: i32 = 1 << 28;
const BOOL_BYTE_MASK: usize = 0xFF;
/// Delay between repeated end-of-video notices when a looping movie is skipped headlessly.
const REPEATED_VIDEO_SKIP_DELAY_SECONDS: f64 = 0.25;

static VIDEO_SCREEN: OnceLock<VideoScreen> = OnceLock::new();
/// Currently active video on the phone player, held across player calls to preserve ordering.
static SHOWING: Mutex<Option<Showing>> = Mutex::new(None);
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

/// Hooks into the phone app's native video player overlay.
pub struct VideoScreen {
    /// Shows a video from its start; returns `false` if playback cannot start.
    pub show: fn(&str, u64) -> bool,
    pub pause: fn(u64),
    pub resume: fn(u64),
    /// Takes the video off the screen.
    pub stop: fn(u64),
}

/// `CMTime` ABI layout (24 bytes, returned indirectly through `x8` on arm64).
#[derive(Clone, Copy)]
#[repr(C)]
pub struct CmTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

#[cfg(test)]
impl CmTime {
    pub(super) fn valid(value: i64, timescale: i32) -> Self {
        Self {
            value,
            timescale,
            flags: TIME_VALID,
            epoch: 0,
        }
    }

    pub(super) fn seconds(self) -> f64 {
        cm_time_get_seconds(self)
    }
}

#[derive(Clone, Copy)]
struct Showing {
    token: u64,
    player: Id,
    item: Id,
    paused: bool,
}

/// Registers the phone app's video player callbacks once at startup.
pub fn set_video_screen(screen: VideoScreen) {
    let _ = VIDEO_SCREEN.set(screen);
}

/// Reports whether the phone's video player is currently showing a video under iOS views.
pub fn video_showing() -> bool {
    showing().is_some()
}

/// Handles a completion or failure callback from the phone app for the video with `token`.
pub fn video_ended(token: u64) {
    let finished = {
        let mut active = showing();
        match *active {
            Some(current) if current.token == token => {
                *active = None;
                Some((current.player, current.item))
            }
            _ => None,
        }
    };
    if let Some((player, item)) = finished {
        // It really played, so the next one needs no pause before it.
        property_set(item, "skipCount", 0);
        tell_ended(player, item);
    }
}

/// Reports whether `view` displays a video (a movie player's view or an `AVPlayerLayer` host).
pub fn shows_video(view: Id) -> bool {
    if property_get(view, "moviePlayerOf").is_some() {
        return true;
    }
    layer_shows_video(views::view_state(view).layer)
}

/// Reports whether `layer` is an `AVPlayerLayer` attached to a player.
pub fn layer_shows_video(layer: Id) -> bool {
    layer != 0
        && property_get(layer, "player").is_some_and(|player| player != 0)
        && runtime::send(layer, "isKindOfClass:", &[runtime::class_named("AVPlayerLayer") as Id]) & BOOL_BYTE_MASK != 0
}

/// Stops any active video when `UIView -removeFromSuperview` removes its hosting view.
pub fn view_removed(view: Id) {
    if showing().is_none() {
        return;
    }
    if let Some(player) = property_get(view, "moviePlayerOf") {
        return close_video_of(player as Id);
    }
    if !runtime::responds(view, "layer") {
        return;
    }
    let layer = runtime::send(view, "layer", &[]);
    if layer != 0
        && runtime::send(layer, "isKindOfClass:", &[runtime::class_named("AVPlayerLayer") as Id]) & BOOL_BYTE_MASK != 0
    {
        let player = property_get(layer, "player").unwrap_or(0) as Id;
        if player != 0 {
            close_video_of(player);
        }
    }
}

/// Builds a tiny Apple block object that invokes a Rust function `callback(data)`.
pub fn make_callback(data: usize, callback: fn(usize)) -> usize {
    #[repr(C)]
    struct Callback {
        isa: usize,
        flags: i32,
        reserved: i32,
        invoke: usize,
        descriptor: usize,
        callback: fn(usize),
        data: usize,
    }
    extern "C" fn invoke(block: *const Callback) {
        unsafe { ((*block).callback)((*block).data) }
    }
    static DESCRIPTOR: [usize; 2] = [0, std::mem::size_of::<Callback>()];
    leak(Callback {
        isa: MALLOC_BLOCK_CLASS.load(Ordering::Relaxed),
        flags: BLOCK_IS_GLOBAL_FLAG,
        reserved: 0,
        invoke: invoke as usize,
        descriptor: DESCRIPTOR.as_ptr() as usize,
        callback,
        data,
    })
}

/// Registers `CMTimeGetSeconds`, `kCMTimeZero`, `AVPlayer*` classes, and video gravity constants.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CMTimeGetSeconds", cm_time_get_seconds as usize);
    registry.data(
        "kCMTimeZero",
        leak(CmTime {
            value: 0,
            timescale: 1,
            flags: TIME_VALID,
            epoch: 0,
        }),
    );
    for (name, value) in [
        (
            "AVPlayerItemDidPlayToEndTimeNotification",
            "AVPlayerItemDidPlayToEndTimeNotification",
        ),
        ("AVLayerVideoGravityResizeAspect", "AVLayerVideoGravityResizeAspect"),
        (
            "AVLayerVideoGravityResizeAspectFill",
            "AVLayerVideoGravityResizeAspectFill",
        ),
    ] {
        registry.data(name, leak(string::make(value)));
    }

    let _asset = define_class("AVAsset", "NSObject", 8);
    let url_asset = define_class("AVURLAsset", "AVAsset", 8);
    class_methods(url_asset, &[("URLAssetWithURL:options:", asset_with_url as usize)]);
    methods(url_asset, &[("resourceLoader", asset_resource_loader as usize)]);
    // Lets a game feed the video's bytes itself. Only files play here, so it is never asked to.
    let loader = define_class("AVAssetResourceLoader", "NSObject", 8);
    methods(loader, &[("setDelegate:queue:", loader_set_delegate as usize)]);
    stored_settings(
        loader,
        &[
            ("delegate", Setting::Weak),
            ("delegateQueue", Setting::Weak),
            ("preloadsEligibleContentKeys", Setting::Flag(false)),
        ],
    );
    let item = define_class("AVPlayerItem", "NSObject", 8);
    class_methods(
        item,
        &[
            ("playerItemWithAsset:", item_with_asset as usize),
            ("playerItemWithURL:", item_with_url as usize),
        ],
    );
    methods(
        item,
        &[
            ("initWithAsset:", item_init_with_asset as usize),
            ("initWithURL:", item_init_with_url as usize),
            ("asset", item_asset as usize),
            ("status", ready_status as usize),
            ("currentTime", item_current_time as usize),
            ("seekToTime:", item_seek_to_time as usize),
            ("seekToTime:completionHandler:", item_seek_to_time_completion as usize),
            (
                "seekToTime:toleranceBefore:toleranceAfter:",
                item_seek_to_time_tolerance as usize,
            ),
            (
                "seekToTime:toleranceBefore:toleranceAfter:completionHandler:",
                item_seek_to_time_tolerance_completion as usize,
            ),
            ("seekToDate:", item_seek_to_date as usize),
            ("seekToDate:completionHandler:", item_seek_to_date_completion as usize),
            ("cancelPendingSeeks", return_nothing as usize),
            ("addObserver:forKeyPath:options:context:", item_add_observer as usize),
        ],
    );
    let player = define_class("AVPlayer", "NSObject", 8);
    class_methods(player, &[("playerWithPlayerItem:", player_with_item as usize)]);
    methods(
        player,
        &[
            ("initWithPlayerItem:", player_init_with_item as usize),
            ("currentItem", player_item as usize),
            ("replaceCurrentItemWithPlayerItem:", player_replace_item as usize),
            ("play", player_play as usize),
            ("pause", player_pause as usize),
            ("rate", player_rate as usize),
            ("setRate:", player_set_rate as usize),
            ("setVolume:", player_ignore_float as usize),
            ("setActionAtItemEnd:", player_set_action_at_end as usize),
            ("status", ready_status as usize),
            ("currentTime", player_current_time as usize),
            ("seekToTime:", player_seek_to_time as usize),
            ("seekToTime:completionHandler:", player_seek_to_time_completion as usize),
            (
                "seekToTime:toleranceBefore:toleranceAfter:",
                player_seek_to_time_tolerance as usize,
            ),
            (
                "seekToTime:toleranceBefore:toleranceAfter:completionHandler:",
                player_seek_to_time_tolerance_completion as usize,
            ),
        ],
    );
    let player_layer = define_class("AVPlayerLayer", "CALayer", 8);
    class_methods(player_layer, &[("playerLayerWithPlayer:", layer_with_player as usize)]);
    methods(
        player_layer,
        &[
            ("setVideoGravity:", ignore_object as usize),
            ("setPlayer:", layer_set_player as usize),
            ("player", layer_player as usize),
        ],
    );
}

extern "C" fn player_set_action_at_end(this: Id, _: Sel, action: isize) {
    property_set(this, "actionAtItemEnd", action as u64);
}

/// Takes `player`'s video off the phone screen when the game stops or detaches it.
pub(super) fn close_video_of(player: Id) {
    bump_skip_generation(player_item(player, 0));
    let mut active = showing();
    if let Some(current) = *active {
        if current.player == player {
            *active = None;
            if let Some(screen) = VIDEO_SCREEN.get() {
                (screen.stop)(current.token);
            }
            crate::log!("video closed");
        }
    }
}

/// Shows or resumes the video at `path` for `player`, or skips it when no video screen exists.
pub(super) fn show_video(player: Id, item: Id, path: &str) {
    if let Some(screen) = VIDEO_SCREEN.get() {
        let mut active = showing();
        // Already this player's video: carry on where it is.
        if let Some(current) = active.as_mut() {
            if current.player == player && current.item == item {
                if current.paused {
                    current.paused = false;
                    (screen.resume)(current.token);
                }
                property_set(player, "rate", 1f32.to_bits() as u64);
                return;
            }
        }
        let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        if let Some(old) = active.take() {
            (screen.stop)(old.token);
        }
        if (screen.show)(path, token) {
            *active = Some(Showing {
                token,
                player,
                item,
                paused: false,
            });
            property_set(player, "rate", 1f32.to_bits() as u64);
            crate::log!("video {path} playing");
            return;
        }
        drop(active);
        crate::log!("video {path} could not be shown; telling the game it ended");
        tell_ended(player, item);
        return;
    }
    if property_get(item, "skipCount").unwrap_or(0) == 0 {
        crate::log!("video {path} skipped (no screen for videos here); telling the game it ended");
    }
    tell_ended(player, item);
}

pub(super) fn pause_video_of(player: Id) {
    property_set(player, "rate", 0);
    bump_skip_generation(player_item(player, 0));
    let mut active = showing();
    if let Some(current) = active.as_mut() {
        if current.player == player && !current.paused {
            current.paused = true;
            if let Some(screen) = VIDEO_SCREEN.get() {
                (screen.pause)(current.token);
            }
        }
    }
}

fn showing() -> MutexGuard<'static, Option<Showing>> {
    SHOWING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn tell_ended(player: Id, item: Id) {
    if property_get(player, "moviePlayer").is_some() {
        return movie_player_ended(player);
    }
    property_set(player, "rate", 0);
    let prior_skips = property_get(item, "skipCount").unwrap_or(0);
    property_set(item, "skipCount", prior_skips.saturating_add(1));
    let generation = bump_skip_generation(item);
    if prior_skips > 0 {
        run_loop::post_after(
            REPEATED_VIDEO_SKIP_DELAY_SECONDS,
            Box::new(move || {
                if property_get(item, "skipGeneration").unwrap_or(0) == generation {
                    announce_end(player, item);
                }
            }),
        );
        return;
    }
    struct Ended(Id, Id, u64);
    let ended = Box::into_raw(Box::new(Ended(player, item, generation))) as usize;
    let block = make_callback(ended, |data| {
        let Ended(player, item, expected) = *unsafe { Box::from_raw(data as *mut Ended) };
        if property_get(item, "skipGeneration").unwrap_or(0) == expected {
            announce_end(player, item);
        }
    });
    run_loop::post(run_loop::Work::Block(block));
}

fn bump_skip_generation(item: Id) -> u64 {
    if item == 0 {
        return 0;
    }
    let next = property_get(item, "skipGeneration").unwrap_or(0).wrapping_add(1);
    property_set(item, "skipGeneration", next);
    next
}

fn store_item_time(item: Id, time: CmTime) {
    if item == 0 {
        return;
    }
    property_set(item, "seekValue", time.value as u64);
    property_set(item, "seekTimescale", time.timescale as u32 as u64);
    property_set(item, "seekFlags", u64::from(time.flags));
    property_set(item, "seekEpoch", time.epoch as u64);
}

fn finish_seek_later(completion: usize) {
    if completion == 0 {
        return;
    }
    let copied = mach::block_copy(completion as *mut BlockHeader) as usize;
    let callback = make_callback(copied, |block| {
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize, u8) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, 1);
        mach::block_release(block as *mut BlockHeader);
    });
    run_loop::post(run_loop::Work::Block(callback));
}

extern "C" fn asset_with_url(class: Class, _selector: Sel, url: Id, _options: Id) -> Id {
    let object = runtime::alloc_instance(class);
    property_set_held(object, "url", url);
    object
}

extern "C" fn asset_resource_loader(this: Id, _: Sel) -> Id {
    if let Some(kept) = property_get(this, "resourceLoader") {
        return kept as Id;
    }
    let loader = runtime::alloc_instance(runtime::class_named("AVAssetResourceLoader"));
    property_set_held(this, "resourceLoader", loader);
    loader
}

extern "C" fn loader_set_delegate(this: Id, _: Sel, delegate: Id, queue: usize) {
    runtime::send(this, "setDelegate:", &[delegate]);
    runtime::send(this, "setDelegateQueue:", &[queue]);
}

extern "C" fn item_with_asset(class: Class, _selector: Sel, asset: Id) -> Id {
    let object = runtime::alloc_instance(class);
    property_set_held(object, "asset", asset);
    object
}

extern "C" fn item_init_with_asset(this: Id, _selector: Sel, asset: Id) -> Id {
    property_set_held(this, "asset", asset);
    this
}

extern "C" fn item_init_with_url(this: Id, selector: Sel, url: Id) -> Id {
    let asset = asset_with_url(runtime::class_named("AVURLAsset"), selector, url, 0);
    item_init_with_asset(this, selector, asset)
}

extern "C" fn item_with_url(class: Class, selector: Sel, url: Id) -> Id {
    item_init_with_url(runtime::alloc_instance(class), selector, url)
}

extern "C" fn item_asset(this: Id, _selector: Sel) -> Id {
    property_get(this, "asset").unwrap_or(0) as Id
}

/// Returns `AVPlayerItemStatusReadyToPlay` (`1`) for both `AVPlayerItem` and `AVPlayer`.
extern "C" fn ready_status(_this: Id, _selector: Sel) -> isize {
    STATUS_READY_TO_PLAY
}

extern "C" fn player_with_item(class: Class, _selector: Sel, item: Id) -> Id {
    let object = runtime::alloc_instance(class);
    property_set_held(object, "item", item);
    object
}

extern "C" fn player_init_with_item(this: Id, _selector: Sel, item: Id) -> Id {
    property_set_held(this, "item", item);
    this
}

extern "C" fn player_item(this: Id, _selector: Sel) -> Id {
    property_get(this, "item").unwrap_or(0) as Id
}

extern "C" fn player_replace_item(this: Id, _selector: Sel, item: Id) {
    if player_item(this, 0) != item {
        close_video_of(this);
    }
    property_set_held(this, "item", item);
}

extern "C" fn player_play(this: Id, _selector: Sel) {
    let item = player_item(this, 0);
    if item == 0 {
        return;
    }
    let asset = property_get(item, "asset").unwrap_or(0) as Id;
    let url = property_get(asset, "url").unwrap_or(0) as Id;
    show_video(this, item, &string::get(runtime::send(url, "path", &[])));
}

extern "C" fn player_pause(this: Id, _selector: Sel) {
    pause_video_of(this);
}

extern "C" fn player_rate(this: Id, _selector: Sel) -> f32 {
    f32::from_bits(property_get(this, "rate").unwrap_or(0) as u32)
}

extern "C" fn player_set_rate(this: Id, _selector: Sel, rate: f32) {
    if rate != 0.0 {
        player_play(this, 0);
    } else {
        player_pause(this, 0);
    }
}

extern "C" fn player_ignore_float(_this: Id, _selector: Sel, _value: f32) {}

extern "C" fn item_current_time(this: Id, _selector: Sel) -> CmTime {
    if this != 0 {
        if let Some(flags) = property_get(this, "seekFlags") {
            return CmTime {
                value: property_get(this, "seekValue").unwrap_or(0) as i64,
                timescale: property_get(this, "seekTimescale").unwrap_or(DEFAULT_TIMESCALE as u64) as u32 as i32,
                flags: flags as u32,
                epoch: property_get(this, "seekEpoch").unwrap_or(0) as i64,
            };
        }
    }
    CmTime {
        value: 0,
        timescale: DEFAULT_TIMESCALE,
        flags: TIME_VALID,
        epoch: 0,
    }
}

extern "C" fn player_current_time(this: Id, selector: Sel) -> CmTime {
    item_current_time(player_item(this, selector), selector)
}

extern "C" fn item_seek_to_time(this: Id, _selector: Sel, time: CmTime) {
    store_item_time(this, time);
}

extern "C" fn item_seek_to_time_completion(this: Id, _selector: Sel, time: CmTime, completion: usize) {
    store_item_time(this, time);
    finish_seek_later(completion);
}

extern "C" fn item_seek_to_time_tolerance(
    this: Id,
    _selector: Sel,
    time: CmTime,
    _tolerance_before: CmTime,
    _tolerance_after: CmTime,
) {
    store_item_time(this, time);
}

extern "C" fn item_seek_to_time_tolerance_completion(
    this: Id,
    _selector: Sel,
    time: CmTime,
    _tolerance_before: CmTime,
    _tolerance_after: CmTime,
    completion: usize,
) {
    store_item_time(this, time);
    finish_seek_later(completion);
}

extern "C" fn item_seek_to_date(_this: Id, _selector: Sel, _date: Id) -> bool {
    true
}

extern "C" fn item_seek_to_date_completion(_this: Id, _selector: Sel, _date: Id, completion: usize) -> bool {
    finish_seek_later(completion);
    true
}

extern "C" fn player_seek_to_time(this: Id, selector: Sel, time: CmTime) {
    store_item_time(player_item(this, selector), time);
}

extern "C" fn player_seek_to_time_completion(this: Id, selector: Sel, time: CmTime, completion: usize) {
    store_item_time(player_item(this, selector), time);
    finish_seek_later(completion);
}

extern "C" fn player_seek_to_time_tolerance(
    this: Id,
    selector: Sel,
    time: CmTime,
    _tolerance_before: CmTime,
    _tolerance_after: CmTime,
) {
    store_item_time(player_item(this, selector), time);
}

extern "C" fn player_seek_to_time_tolerance_completion(
    this: Id,
    selector: Sel,
    time: CmTime,
    _tolerance_before: CmTime,
    _tolerance_after: CmTime,
    completion: usize,
) {
    store_item_time(player_item(this, selector), time);
    finish_seek_later(completion);
}

/// Converts a `CMTime` to seconds, returning `NaN` for invalid or indefinite values.
extern "C" fn cm_time_get_seconds(time: CmTime) -> f64 {
    if time.flags & TIME_VALID == 0 || time.flags & TIME_INDEFINITE != 0 {
        f64::NAN
    } else if time.flags & TIME_POSITIVE_INFINITY != 0 {
        f64::INFINITY
    } else if time.flags & TIME_NEGATIVE_INFINITY != 0 {
        f64::NEG_INFINITY
    } else if time.timescale == 0 {
        f64::NAN
    } else {
        time.value as f64 / time.timescale as f64
    }
}

extern "C" fn layer_set_player(this: Id, _selector: Sel, player: Id) {
    let old = property_get(this, "player").unwrap_or(0) as Id;
    if old != 0 && old != player {
        close_video_of(old);
    }
    property_set(this, "player", player as u64);
}

extern "C" fn layer_player(this: Id, _selector: Sel) -> Id {
    property_get(this, "player").unwrap_or(0) as Id
}

extern "C" fn layer_with_player(class: Class, _selector: Sel, player: Id) -> Id {
    let object = runtime::alloc_instance(class);
    property_set(object, "player", player as u64);
    object
}

extern "C" fn item_add_observer(this: Id, selector: Sel, observer: Id, key: Id, options: usize, context: usize) {
    let generic: extern "C" fn(Id, Sel, Id, Id, usize, usize) =
        unsafe { std::mem::transmute(object_method("addObserver:forKeyPath:options:context:")) };
    generic(this, selector, observer, key, options, context);
    if string::get(key) == "status" {
        let block = make_callback(this, |item| {
            // AVPlayerItemStatusUnknown (0) to ReadyToPlay (1).
            object::kvo_notify(item, "status", collections::number_int(0), collections::number_int(1));
        });
        run_loop::post(run_loop::Work::Block(block));
    }
}

/// Looks up `NSObject`'s own instance method implementation, skipping subclass overrides.
fn object_method(name: &str) -> usize {
    let mut state = runtime::lock();
    let selector = state.sel(name);
    let root = state.by_name["NSObject"];
    state.lookup(root, selector).expect("NSObject method")
}
