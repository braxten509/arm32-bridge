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
use super::queue_player::{announce_end, skip_failed};
use crate::apple::core_data::run_loop;
use crate::apple::core_data::string;
use crate::apple::media::video_assets::{asset_path, gather_then, is_ready};
use crate::apple::screens::views;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_held};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::MALLOC_BLOCK_CLASS;
use crate::loader::symbols::{leak, Registry};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

#[path = "video_playback.rs"]
mod playback;
#[path = "video_rebind.rs"]
mod rebind;
#[path = "video_speed.rs"]
mod speed;
#[path = "video_watching.rs"]
pub(super) mod watching;
pub(in crate::apple::media) use playback::audio_mix_set;
use playback::{cancel_seek, item_current_time, item_error, item_status, player_current_time};
pub(super) use playback::{duration_of, item_time_at_host, seconds_now, set_clock, set_status};
pub use playback::{video_clock, video_prepared, video_seek_finished};
pub use rebind::{rebind_video_screen, set_video_screen, video_showing};

const TIME_VALID: u32 = 1;
const TIME_POSITIVE_INFINITY: u32 = 4;
const TIME_NEGATIVE_INFINITY: u32 = 8;
const TIME_INDEFINITE: u32 = 16;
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
    pub show: fn(&str, u64, i64) -> bool,
    pub seek: fn(u64, u64, i64) -> bool,
    pub pause: fn(u64),
    pub resume: fn(u64),
    /// Takes the video off the screen.
    pub stop: fn(u64),
    /// How loud the video is, from 0 to 1.
    pub volume: fn(u64, f32),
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

impl CmTime {
    pub(super) fn valid(value: i64, timescale: i32) -> Self {
        Self {
            value,
            timescale,
            flags: TIME_VALID,
            epoch: 0,
        }
    }

    #[cfg(feature = "own_tests")]
    pub(super) fn seconds(self) -> f64 {
        cm_time_get_seconds(self)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Showing {
    pub(super) token: u64,
    pub(super) player: Id,
    pub(super) item: Id,
    pub(super) paused: bool,
}

/// Handles a completion or failure callback from the phone app for the video with `token`.
pub fn video_ended(token: u64, failed: bool) {
    let finished = {
        let mut active = showing();
        match *active {
            Some(current) if current.token == token => {
                *active = None;
                rebind::set_showing_path(None);
                Some((current.player, current.item))
            }
            _ => None,
        }
    };
    if let Some((player, item)) = finished {
        super::audio_mix_player::stop_for_player(player);
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            cancel_seek(item, 0);
            if failed {
                set_status(item, Some("The platform could not play the media"));
            } else {
                property_set(item, "skipCount", 0);
            }
            tell_ended(player, item);
        })));
    }
}

/// Reports whether `view` displays a video (a movie player's view or an `AVPlayerLayer` host).
pub fn shows_video(view: Id) -> bool {
    if property_get(view, "moviePlayerOf").is_some() {
        return true;
    }
    layer_shows_video(views::view_state(view).layer)
}

/// Reports whether `layer` is an `AVPlayerLayer` attached to a player using the native `VideoScreen`.
pub fn layer_shows_video(layer: Id) -> bool {
    if layer == 0 {
        return false;
    }
    let player = property_get(layer, "player").unwrap_or(0) as Id;
    if player == 0
        || super::composition_layer::is_active_for_player(player)
        || super::streaming::is_active_for_player(player)
    {
        return false;
    }
    runtime::send(layer, "isKindOfClass:", &[runtime::class_named("AVPlayerLayer") as Id]) & BOOL_BYTE_MASK != 0
}

/// Stops any active video when `UIView -removeFromSuperview` removes its hosting view.
pub fn view_removed(view: Id) {
    if showing().is_none() && !super::composition_layer::any_active() && !super::streaming::any_active() {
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
    let item = define_class("AVPlayerItem", "NSObject", 8);
    class_methods(
        item,
        &[
            ("playerItemWithAsset:", item_with_asset as usize),
            (
                "playerItemWithAsset:automaticallyLoadedAssetKeys:",
                item_with_asset as usize,
            ),
            ("playerItemWithURL:", item_with_url as usize),
        ],
    );
    methods(
        item,
        &[
            ("initWithAsset:", item_init_with_asset as usize),
            (
                "initWithAsset:automaticallyLoadedAssetKeys:",
                item_init_with_asset as usize,
            ),
            ("initWithURL:", item_init_with_url as usize),
            ("asset", item_asset as usize),
            ("status", item_status as usize),
            ("error", item_error as usize),
            ("currentTime", item_current_time as usize),
        ],
    );
    speed::register_speed_methods(item);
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
            ("defaultRate", speed::player_default_rate as usize),
            ("setDefaultRate:", speed::player_set_default_rate as usize),
            ("volume", player_volume as usize),
            ("setVolume:", player_set_volume as usize),
            ("isMuted", player_is_muted as usize),
            ("setMuted:", player_set_muted as usize),
            ("setActionAtItemEnd:", player_set_action_at_end as usize),
            ("playImmediatelyAtRate:", player_set_rate as usize),
            ("currentTime", player_current_time as usize),
        ],
    );
    playback::register_seek_methods(item, player);
    watching::register();
}

extern "C" fn player_set_action_at_end(this: Id, _: Sel, action: isize) {
    property_set(this, "actionAtItemEnd", action as u64);
}

/// Takes `player`'s video off the phone screen when the game stops or detaches it.
pub(super) fn close_video_of(player: Id) {
    super::composition_layer::stop(player);
    super::audio_mix_player::stop_for_player(player);
    super::streaming::detach(player);
    watching::clear_waiting(player);
    let item = player_item(player, 0);
    playback::note_rate(item, 0.0);
    bump_skip_generation(item);
    let closed = {
        let mut active = showing();
        if active.is_some_and(|current| current.player == player) {
            rebind::set_showing_path(None);
            active.take()
        } else {
            None
        }
    };
    if let Some(current) = closed {
        cancel_seek(current.item, 0);
        if let Some(screen) = VIDEO_SCREEN.get() {
            (screen.stop)(current.token);
        }
    }
}

/// Starts headless playback on `player` once `item` finishes loading as ready.
pub(super) fn resume_when_ready(player: Id, item: Id) {
    playback::resume_when_ready(player, item);
}

/// Shows or resumes the video at `path` for `player`, or advances its clock headlessly when no video screen exists.
pub(super) fn show_video(player: Id, item: Id, path: &str) {
    let desired = property_get(player, "requestedRate")
        .map(|bits| f32::from_bits(bits as u32))
        .filter(|rate| *rate != 0.0)
        .unwrap_or_else(|| speed::player_default_rate(player, 0));
    watching::set_rate(player, desired);
    // A remote video is never handed to the platform's player, which would not keep the offline rule.
    if super::streaming::start(player, item) {
        // While it waits for data its time stands still; it starts to run with the first pictures.
        let held = super::streaming::is_waiting(item);
        playback::note_rate(item, if held { 0.0 } else { f64::from(desired) });
        return;
    }
    let mix_owns_sound = match playback::prepare_show_video(
        player,
        item,
        path,
        desired,
        player_volume(player, 0),
        player_is_muted(player, 0),
    ) {
        playback::ShowPreparation::Failed(reason) => {
            watching::clear_waiting(player);
            playback::note_rate(item, 0.0);
            set_status(item, Some(reason));
            cancel_seek(item, 0);
            watching::settle(player);
            if property_get(player, "moviePlayer").is_some() {
                tell_ended(player, item);
            } else {
                skip_failed(player, item);
            }
            return;
        }
        playback::ShowPreparation::CompositionHandled(should_end) => {
            if should_end {
                tell_ended(player, item);
            }
            return;
        }
        playback::ShowPreparation::Normal(owns_sound) => owns_sound,
    };
    let only_sound = mix_owns_sound && super::sound_only::is_sound_only(item);
    if let Some(screen) = VIDEO_SCREEN.get().filter(|_| !only_sound) {
        playback::note_rate(item, f64::from(desired));
        let (token, old, resume) = {
            let mut active = showing();
            match active.as_mut() {
                Some(current) if current.player == player && current.item == item => {
                    let resume = std::mem::replace(&mut current.paused, false);
                    (current.token, None, Some(resume))
                }
                _ => {
                    let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
                    rebind::set_showing_path(Some(path.to_string()));
                    (
                        token,
                        active.replace(Showing {
                            token,
                            player,
                            item,
                            paused: false,
                        }),
                        None,
                    )
                }
            }
        };
        watching::clear_waiting(player);
        watching::settle(player);
        if let Some(resume) = resume {
            if resume {
                (screen.resume)(token);
            }
            if mix_owns_sound {
                (screen.volume)(token, 0.0);
            }
        } else {
            if let Some(old) = old {
                super::audio_mix_player::stop_for_player(old.player);
                cancel_seek(old.item, 0);
                (screen.stop)(old.token);
            }
            let start = property_get(item, "positionMicros").unwrap_or(0) as i64 / 1000;
            if (screen.show)(path, token, start) {
                send_volume(player);
            } else {
                video_ended(token, true);
            }
        }
        return;
    }
    playback::show_headless_video(player, item, path, desired);
}

pub(super) fn pause_video_of(player: Id) {
    super::composition_layer::pause(player);
    super::audio_mix_player::pause_for_player(player);
    super::streaming::pause(player);
    watching::clear_waiting(player);
    let item = player_item(player, 0);
    playback::note_rate(item, 0.0);
    watching::set_rate(player, 0.0);
    watching::settle(player);
    bump_skip_generation(item);
    let token = {
        let mut active = showing();
        active
            .as_mut()
            .filter(|current| current.player == player && !current.paused)
            .map(|current| {
                current.paused = true;
                current.token
            })
    };
    if let (Some(token), Some(screen)) = (token, VIDEO_SCREEN.get()) {
        (screen.pause)(token);
    }
}

fn showing() -> MutexGuard<'static, Option<Showing>> {
    SHOWING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn tell_ended(player: Id, item: Id) {
    if property_get(player, "moviePlayer").is_some() {
        return movie_player_ended(player);
    }
    let prior_skips = property_get(item, "skipCount").unwrap_or(0);
    property_set(item, "skipCount", prior_skips.saturating_add(1));
    let generation = bump_skip_generation(item);
    if prior_skips > 0 {
        run_loop::post_after(
            REPEATED_VIDEO_SKIP_DELAY_SECONDS,
            Box::new(move || {
                if property_get(item, "skipGeneration").unwrap_or(0) == generation {
                    end(player, item, true);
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
            end(player, item, true);
        }
    });
    run_loop::post(run_loop::Work::Block(block));
}

/// Finishes an active composition playback when its timeline reaches `clamped_seconds`.
pub(super) fn finish_composition_playback(player: Id, item: Id, clamped_seconds: f64) {
    playback::note_rate(item, 0.0);
    let micros = (clamped_seconds.max(0.0) * 1e6) as u64;
    property_set(item, "positionMicros", micros);
    // The end is told once each time it is played up to; a jump back allows it again.
    let news = property_get(item, playback::END_TOLD) != Some(micros);
    property_set(item, playback::END_TOLD, micros);
    end(player, item, news);
}

/// The item `player` has now (0: none).
pub(super) fn item_of(player: Id) -> Id {
    player_item(player, 0)
}

/// Returns the current playback rate of `player`.
pub(super) fn rate_of(player: Id) -> f32 {
    player_rate(player, 0)
}

/// The video stopped by itself: the player's rate falls, the game hears of the end, then of the pause.
pub(super) fn end(player: Id, item: Id, news: bool) {
    super::composition_layer::stop(player);
    super::audio_mix_player::stop_for_player(player);
    super::streaming::pause(player);
    playback::note_rate(item, 0.0);
    watching::clear_waiting(player);
    if news {
        watching::reach_end(player, item);
    }
    watching::set_rate(player, 0.0);
    if news {
        announce_end(player, item);
    }
    watching::settle(player);
}

pub(super) fn bump_skip_generation(item: Id) -> u64 {
    if item == 0 {
        return 0;
    }
    let next = property_get(item, "skipGeneration").unwrap_or(0).wrapping_add(1);
    property_set(item, "skipGeneration", next);
    next
}

extern "C" fn asset_with_url(class: Class, _selector: Sel, url: Id, _options: Id) -> Id {
    let object = runtime::alloc_instance(class);
    property_set_held(object, "url", url);
    object
}

extern "C" fn item_with_asset(class: Class, _selector: Sel, asset: Id) -> Id {
    let object = runtime::alloc_instance(class);
    item_init_with_asset(object, 0, asset)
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

extern "C" fn player_with_item(class: Class, _selector: Sel, item: Id) -> Id {
    let object = runtime::alloc_instance(class);
    player_init_with_item(object, 0, item)
}

extern "C" fn player_init_with_item(this: Id, _selector: Sel, item: Id) -> Id {
    watching::give(this, item);
    this
}

extern "C" fn player_item(this: Id, _selector: Sel) -> Id {
    property_get(this, "item").unwrap_or(0) as Id
}

extern "C" fn player_replace_item(this: Id, _selector: Sel, item: Id) {
    if player_item(this, 0) != item {
        close_video_of(this);
        watching::give(this, item);
        // A player that plays goes on with what it is given.
        if item != 0 && player_rate(this, 0) != 0.0 {
            player_play(this, 0);
        }
    }
}

extern "C" fn player_play(this: Id, _selector: Sel) {
    let desired = speed::player_default_rate(this, 0);
    let rate = if desired != 0.0 { desired } else { 1.0 };
    play_at_rate(this, rate);
}

fn play_at_rate(this: Id, rate: f32) {
    property_set(this, "requestedRate", u64::from(rate.to_bits()));
    let item = player_item(this, 0);
    if item == 0 {
        watching::set_rate(this, rate);
        return watching::settle(this);
    }
    let asset = property_get(item, "asset").unwrap_or(0) as Id;
    if !is_ready(asset) {
        // The film comes from the game itself: shown once it is here, unless the game stopped it before.
        let asked = bump_skip_generation(item);
        watching::set_rate(this, rate);
        watching::settle(this);
        return gather_then(asset, move || {
            run_loop::post(run_loop::Work::Native(Box::new(move || {
                if property_get(item, "skipGeneration") == Some(asked) {
                    play_at_rate(this, rate);
                }
            })));
        });
    }
    let path = asset_path(asset).unwrap_or_else(|| {
        let url = property_get(asset, "url").unwrap_or(0) as Id;
        string::get(runtime::send(url, "absoluteString", &[]))
    });
    show_video(this, item, &path);
}

extern "C" fn player_pause(this: Id, _selector: Sel) {
    pause_video_of(this);
}

extern "C" fn player_rate(this: Id, _selector: Sel) -> f32 {
    f32::from_bits(property_get(this, "rate").unwrap_or(0) as u32)
}

extern "C" fn player_set_rate(this: Id, _selector: Sel, rate: f32) {
    if rate != 0.0 && rate.is_finite() {
        play_at_rate(this, rate);
    } else {
        player_pause(this, 0);
    }
}

extern "C" fn player_volume(this: Id, _selector: Sel) -> f32 {
    property_get(this, "volume").map_or(1.0, |bits| f32::from_bits(bits as u32))
}

extern "C" fn player_set_volume(this: Id, _selector: Sel, volume: f32) {
    property_set(this, "volume", u64::from(volume.clamp(0.0, 1.0).to_bits()));
    send_volume(this);
}

extern "C" fn player_is_muted(this: Id, _selector: Sel) -> bool {
    property_get(this, "muted").unwrap_or(0) != 0
}

extern "C" fn player_set_muted(this: Id, _selector: Sel, muted: u8) {
    property_set(this, "muted", u64::from(muted != 0));
    send_volume(this);
}

/// Tells the phone how loud `player`'s video is, if it is the one on screen.
pub(super) fn send_volume(player: Id) {
    let muted = player_is_muted(player, 0);
    let volume = if muted { 0.0 } else { player_volume(player, 0) };
    super::audio_mix_player::set_volume_and_mute(player, player_volume(player, 0), muted);
    super::streaming::volume_changed(player);
    let item = player_item(player, 0);
    let screen_volume =
        if super::audio_mix_player::owns_audio(player) || super::audio_mix_player::item_audio_disabled(item) {
            0.0
        } else {
            volume
        };
    let token = showing()
        .as_ref()
        .filter(|now| now.player == player)
        .map(|now| now.token);
    if let (Some(token), Some(screen)) = (token, VIDEO_SCREEN.get()) {
        (screen.volume)(token, screen_volume);
    }
}

/// Refreshes active `VideoScreen` volume when an item's audible media selection changes.
pub(in crate::apple::media) fn refresh_screen_volume_for_item(item: Id) {
    let player = showing().as_ref().filter(|now| now.item == item).map(|now| now.player);
    if let Some(player) = player {
        send_volume(player);
    }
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
