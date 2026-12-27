//! `MPRemoteCommandEvent` subclasses and real target/handler dispatch on `MPRemoteCommand`.
//!
//! Used by `super::register` so audio apps registering remote command targets and inspecting
//! command events find every event class and property.
//!
//! Uses `crate::apple::core_data::collections`, `crate::apple::shared::{counted, object,
//! properties}`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: command binding storage, `register`, `dispatch_remote_command`, event
//! class registration, and target/handler methods.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const OBJECT_INSTANCE_SIZE: usize = 8;
const HANDLER_STATUS_SUCCESS: isize = 0;
static NEXT_TARGET_TOKEN: AtomicUsize = AtomicUsize::new(1);

const HEADSET_HOOK: i32 = 79;
const PLAY_PAUSE: i32 = 85;
const STOP: i32 = 86;
const NEXT: i32 = 87;
const PREVIOUS: i32 = 88;
const REWIND: i32 = 89;
const FAST_FORWARD: i32 = 90;
const PLAY: i32 = 126;
const PAUSE: i32 = 127;

struct CommandBinding {
    target: Id,
    action: Sel,
    handler_block: usize,
}

static COMMAND_BINDINGS: Mutex<Option<HashMap<Id, Vec<CommandBinding>>>> = Mutex::new(None);

/// Registers `MPRemoteCommandEvent` subclasses and real target/handler methods on `MPRemoteCommand`.
pub(super) fn register() {
    register_event_classes();
    register_command_targets();
}

/// Dispatches `event` to every target/action and handler block registered on `command`.
pub fn dispatch_remote_command(command: Id, event: Id) -> isize {
    if command == 0 || event == 0 {
        return HANDLER_STATUS_SUCCESS;
    }
    let snapshot: Vec<(Id, Sel, usize)> = {
        let guard = COMMAND_BINDINGS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .as_ref()
            .and_then(|table| table.get(&command))
            .map(|list| {
                list.iter()
                    .map(|binding| {
                        let copied = if binding.handler_block != 0 {
                            block_copy(binding.handler_block as *mut BlockHeader) as usize
                        } else {
                            0
                        };
                        (binding.target, binding.action, copied)
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut last_status = HANDLER_STATUS_SUCCESS;
    for (target, action, handler_block) in snapshot {
        if handler_block != 0 {
            let invoke = unsafe { (*(handler_block as *const BlockHeader)).invoke };
            let call: extern "C" fn(usize, Id) -> isize = unsafe { std::mem::transmute(invoke) };
            last_status = call(handler_block, event);
            block_release(handler_block as *mut BlockHeader);
        } else if target != 0 && action != 0 {
            if let Some(implementation) = runtime::imp_for(target, action) {
                let call: extern "C" fn(Id, Sel, Id) -> isize = unsafe { std::mem::transmute(implementation) };
                last_status = call(target, action, event);
            }
        }
    }
    last_status
}

/// Tells the remote commands about a media key of the phone; answers whether `code` is one.
///
/// `code` is one of `android.view.KeyEvent`'s media codes. The command center is the active now
/// playing session's, or else the shared one. Call it on the main thread.
///
/// The project has no Android media session, and its key forwarding leaves system keys to
/// Android, so nothing sends these codes here until the Android side does.
pub fn media_key(code: i32, down: bool, repeated: bool) -> bool {
    let (name, seeks) = match code {
        HEADSET_HOOK | PLAY_PAUSE => ("togglePlayPauseCommand", false),
        STOP => ("stopCommand", false),
        NEXT => ("nextTrackCommand", false),
        PREVIOUS => ("previousTrackCommand", false),
        REWIND => ("seekBackwardCommand", true),
        FAST_FORWARD => ("seekForwardCommand", true),
        PLAY => ("playCommand", false),
        PAUSE => ("pauseCommand", false),
        _ => return false,
    };
    // A seek is told when it begins and when it ends; other commands only when the key goes down.
    if repeated || (!down && !seeks) {
        return true;
    }
    let mut center = super::now_playing_session::active_command_center();
    if center == 0 {
        let class = runtime::class_named("MPRemoteCommandCenter");
        center = runtime::send(class, "sharedCommandCenter", &[]) as Id;
    }
    let command = runtime::send(center, name, &[]) as Id;
    if command == 0 || runtime::send(command, "isEnabled", &[]) & 0xff == 0 {
        return true;
    }
    let class = if seeks {
        "MPSeekCommandEvent"
    } else {
        "MPRemoteCommandEvent"
    };
    let event = runtime::alloc_instance(runtime::class_named(class));
    property_set(event, "command", command as u64);
    property_set(event, "timestamp", run_loop::media_time().to_bits());
    if seeks {
        property_set(event, "seekType", u64::from(!down));
    }
    dispatch_remote_command(command, event);
    counted::release(event);
    true
}

fn register_event_classes() {
    let base = define_class("MPRemoteCommandEvent", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        base,
        &[
            ("init", event_init_forbidden as usize),
            ("command", event_command as usize),
            ("timestamp", event_timestamp as usize),
        ],
    );

    let skip = define_class(
        "MPSkipIntervalCommandEvent",
        "MPRemoteCommandEvent",
        OBJECT_INSTANCE_SIZE,
    );
    methods(skip, &[("interval", event_interval as usize)]);

    let seek = define_class("MPSeekCommandEvent", "MPRemoteCommandEvent", OBJECT_INSTANCE_SIZE);
    methods(seek, &[("type", event_seek_type as usize)]);

    let rating = define_class("MPRatingCommandEvent", "MPRemoteCommandEvent", OBJECT_INSTANCE_SIZE);
    methods(rating, &[("rating", event_rating as usize)]);

    let rate = define_class(
        "MPChangePlaybackRateCommandEvent",
        "MPRemoteCommandEvent",
        OBJECT_INSTANCE_SIZE,
    );
    methods(rate, &[("playbackRate", event_playback_rate as usize)]);

    let feedback = define_class("MPFeedbackCommandEvent", "MPRemoteCommandEvent", OBJECT_INSTANCE_SIZE);
    methods(feedback, &[("isNegative", event_is_negative as usize)]);

    let language = define_class(
        "MPChangeLanguageOptionCommandEvent",
        "MPRemoteCommandEvent",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        language,
        &[
            ("languageOption", event_language_option as usize),
            ("setting", event_language_setting as usize),
        ],
    );

    let position = define_class(
        "MPChangePlaybackPositionCommandEvent",
        "MPRemoteCommandEvent",
        OBJECT_INSTANCE_SIZE,
    );
    methods(position, &[("positionTime", event_position_time as usize)]);

    let shuffle = define_class(
        "MPChangeShuffleModeCommandEvent",
        "MPRemoteCommandEvent",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        shuffle,
        &[
            ("shuffleType", event_shuffle_type as usize),
            ("preservesShuffleMode", event_preserves_shuffle as usize),
        ],
    );

    let repeat = define_class(
        "MPChangeRepeatModeCommandEvent",
        "MPRemoteCommandEvent",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        repeat,
        &[
            ("repeatType", event_repeat_type as usize),
            ("preservesRepeatMode", event_preserves_repeat as usize),
        ],
    );
}

fn register_command_targets() {
    let command = runtime::class_named("MPRemoteCommand");
    if command != 0 {
        methods(
            command,
            &[
                ("addTarget:action:", command_add_target_action as usize),
                ("addTargetWithHandler:", command_add_target_handler as usize),
                ("removeTarget:", command_remove_target as usize),
                ("removeTarget:action:", command_remove_target_action as usize),
            ],
        );
    }
    let skip_command = runtime::class_named("MPSkipIntervalCommand");
    if skip_command != 0 {
        methods(
            skip_command,
            &[("preferredIntervals", skip_preferred_intervals as usize)],
        );
    }
    let center = runtime::class_named("MPNowPlayingInfoCenter");
    if center != 0 {
        methods(
            center,
            &[("supportedAnimatedArtworkKeys", center_supported_animated_keys as usize)],
        );
    }
}

extern "C" fn event_init_forbidden(this: Id, _: Sel) -> Id {
    let class_name = {
        let state = runtime::lock();
        state.class_name(state.class_of(this)).to_string()
    };
    collections::raise_named(
        "NSGenericException",
        format!("{class_name}s cannot be initialized externally."),
    );
    0
}

extern "C" fn event_command(this: Id, _: Sel) -> Id {
    property_get(this, "command").unwrap_or(0) as Id
}

extern "C" fn event_timestamp(this: Id, _: Sel) -> f64 {
    property_get(this, "timestamp").map(f64::from_bits).unwrap_or(0.0)
}

extern "C" fn event_interval(this: Id, _: Sel) -> f64 {
    property_get(this, "interval").map(f64::from_bits).unwrap_or(0.0)
}

extern "C" fn event_seek_type(this: Id, _: Sel) -> usize {
    property_get(this, "seekType").unwrap_or(0) as usize
}

extern "C" fn event_rating(this: Id, _: Sel) -> f32 {
    property_get(this, "rating")
        .map(|bits| f32::from_bits(bits as u32))
        .unwrap_or(0.0)
}

extern "C" fn event_playback_rate(this: Id, _: Sel) -> f32 {
    property_get(this, "playbackRate")
        .map(|bits| f32::from_bits(bits as u32))
        .unwrap_or(1.0)
}

extern "C" fn event_is_negative(this: Id, _: Sel) -> bool {
    property_get(this, "isNegative").unwrap_or(0) != 0
}

extern "C" fn event_language_option(this: Id, _: Sel) -> Id {
    property_get(this, "languageOption").unwrap_or(0) as Id
}

extern "C" fn event_language_setting(this: Id, _: Sel) -> isize {
    property_get(this, "setting").unwrap_or(0) as isize
}

extern "C" fn event_position_time(this: Id, _: Sel) -> f64 {
    property_get(this, "positionTime").map(f64::from_bits).unwrap_or(0.0)
}

extern "C" fn event_shuffle_type(this: Id, _: Sel) -> isize {
    property_get(this, "shuffleType").unwrap_or(0) as isize
}

extern "C" fn event_preserves_shuffle(this: Id, _: Sel) -> bool {
    property_get(this, "preservesShuffleMode").unwrap_or(0) != 0
}

extern "C" fn event_repeat_type(this: Id, _: Sel) -> isize {
    property_get(this, "repeatType").unwrap_or(0) as isize
}

extern "C" fn event_preserves_repeat(this: Id, _: Sel) -> bool {
    property_get(this, "preservesRepeatMode").unwrap_or(0) != 0
}

extern "C" fn command_add_target_action(this: Id, _: Sel, target: Id, action: Sel) {
    if target == 0 || action == 0 {
        return;
    }
    let mut guard = COMMAND_BINDINGS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let list = guard.get_or_insert_with(HashMap::new).entry(this).or_default();
    if !list
        .iter()
        .any(|binding| binding.target == target && binding.action == action && binding.handler_block == 0)
    {
        list.push(CommandBinding {
            target,
            action,
            handler_block: 0,
        });
    }
}

extern "C" fn command_add_target_handler(this: Id, _: Sel, handler: usize) -> Id {
    if handler == 0 {
        return 0;
    }
    let copied = block_copy(handler as *mut BlockHeader) as usize;
    let number = NEXT_TARGET_TOKEN.fetch_add(1, Ordering::Relaxed);
    let token = string::make(&format!("MPRemoteCommandTarget-{number}"));
    // The binding holds the token until it is removed; the caller gets an autoreleased one.
    counted::keep(token);
    let mut guard = COMMAND_BINDINGS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .get_or_insert_with(HashMap::new)
        .entry(this)
        .or_default()
        .push(CommandBinding {
            target: token,
            action: 0,
            handler_block: copied,
        });
    token
}

extern "C" fn skip_preferred_intervals(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "preferredIntervals").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[collections::number_int(10)])
    }
}

extern "C" fn command_remove_target(this: Id, _: Sel, target: Id) {
    command_remove_target_action(this, 0, target, 0);
}

extern "C" fn command_remove_target_action(this: Id, _: Sel, target: Id, action: Sel) {
    let mut released = Vec::new();
    {
        let mut guard = COMMAND_BINDINGS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(list) = guard.as_mut().and_then(|table| table.get_mut(&this)) {
            list.retain(|binding| {
                let matches_target = target == 0 || binding.target == target;
                let matches_action = action == 0 || binding.action == action;
                if matches_target && matches_action {
                    if binding.handler_block != 0 {
                        released.push((binding.target, binding.handler_block));
                    }
                    false
                } else {
                    true
                }
            });
        }
    }
    for (token, block) in released {
        block_release(block as *mut BlockHeader);
        counted::release(token);
    }
}

extern "C" fn center_supported_animated_keys(_: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}
