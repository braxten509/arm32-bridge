//! MediaPlayer language options, `MPNowPlayingSession`, and category extensions.
//!
//! Used by `super::register` to implement `MPNowPlayingInfoLanguageOption`,
//! `MPNowPlayingInfoLanguageOptionGroup`, `MPNowPlayingSession`, and MediaPlayer categories on
//! `AVMediaSelectionOption`, `AVMediaSelectionGroup`, `AVPlayerItem`, and `NSUserActivity`.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{counted,
//! done_blocks, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: option type constants, `register`, language option methods,
//! `MPNowPlayingSession` methods, and category methods.

use std::sync::Mutex;

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
const LANGUAGE_OPTION_AUDIBLE: usize = 0;
const LANGUAGE_OPTION_LEGIBLE: usize = 1;

/// The session that owns the phone's now playing controls, kept; 0 while none does.
static ACTIVE_SESSION: Mutex<Id> = Mutex::new(0);

/// Registers language options, `MPNowPlayingSession`, and MediaPlayer category methods.
pub(super) fn register() {
    register_language_options();
    register_now_playing_session();
    register_category_methods();
}

fn register_language_options() {
    let option = define_class("MPNowPlayingInfoLanguageOption", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        option,
        &[
            (
                "initWithType:languageTag:characteristics:displayName:identifier:",
                language_option_init as usize,
            ),
            ("languageOptionType", language_option_type as usize),
            ("languageTag", language_option_tag as usize),
            (
                "languageOptionCharacteristics",
                language_option_characteristics as usize,
            ),
            ("displayName", language_option_display_name as usize),
            ("identifier", language_option_identifier as usize),
            (
                "isAutomaticLegibleLanguageOption",
                language_option_is_automatic as usize,
            ),
            (
                "isAutomaticAudibleLanguageOption",
                language_option_is_automatic as usize,
            ),
        ],
    );

    let group = define_class("MPNowPlayingInfoLanguageOptionGroup", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        group,
        &[
            (
                "initWithLanguageOptions:defaultLanguageOption:allowEmptySelection:",
                language_group_init as usize,
            ),
            ("languageOptions", language_group_options as usize),
            ("defaultLanguageOption", language_group_default_option as usize),
            ("allowEmptySelection", language_group_allow_empty as usize),
        ],
    );
}

fn register_now_playing_session() {
    let session = define_class("MPNowPlayingSession", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        session,
        &[
            ("initWithPlayers:", session_init_with_players as usize),
            ("players", session_players as usize),
            ("addPlayer:", session_add_player as usize),
            ("removePlayer:", session_remove_player as usize),
            ("delegate", session_delegate as usize),
            ("setDelegate:", session_set_delegate as usize),
            ("automaticallyPublishesNowPlayingInfo", session_auto_publishes as usize),
            (
                "setAutomaticallyPublishesNowPlayingInfo:",
                session_set_auto_publishes as usize,
            ),
            ("nowPlayingInfoCenter", session_info_center as usize),
            ("remoteCommandCenter", session_command_center as usize),
            ("canBecomeActive", session_can_become_active as usize),
            ("isActive", session_is_active as usize),
            ("becomeActiveIfPossibleWithCompletion:", session_become_active as usize),
        ],
    );
}

fn register_category_methods() {
    let selection_option = runtime::class_named("AVMediaSelectionOption");
    if selection_option != 0 {
        methods(
            selection_option,
            &[(
                "makeNowPlayingInfoLanguageOption",
                selection_option_make_language_option as usize,
            )],
        );
    }
    let selection_group = runtime::class_named("AVMediaSelectionGroup");
    if selection_group != 0 {
        methods(
            selection_group,
            &[(
                "makeNowPlayingInfoLanguageOptionGroup",
                selection_group_make_language_group as usize,
            )],
        );
    }
    let player_item = runtime::class_named("AVPlayerItem");
    if player_item != 0 {
        methods(
            player_item,
            &[
                ("nowPlayingInfo", player_item_now_playing_info as usize),
                ("setNowPlayingInfo:", player_item_set_now_playing_info as usize),
            ],
        );
    }
    let user_activity = runtime::class_named("NSUserActivity");
    if user_activity != 0 {
        methods(
            user_activity,
            &[
                (
                    "externalMediaContentIdentifier",
                    user_activity_external_media_id as usize,
                ),
                (
                    "setExternalMediaContentIdentifier:",
                    user_activity_set_external_media_id as usize,
                ),
            ],
        );
    }
}

define_property!(session_delegate, session_set_delegate, "delegate", assign, 0);
define_property!(
    session_auto_publishes,
    session_set_auto_publishes,
    "automaticallyPublishesNowPlayingInfo",
    bool,
    false
);
define_property!(
    player_item_now_playing_info,
    player_item_set_now_playing_info,
    "mpNowPlayingInfo",
    copy,
    0
);
define_property!(
    user_activity_external_media_id,
    user_activity_set_external_media_id,
    "externalMediaContentIdentifier",
    copy,
    0
);

extern "C" fn language_option_init(
    this: Id,
    _: Sel,
    option_type: usize,
    language_tag: Id,
    characteristics: Id,
    display_name: Id,
    identifier: Id,
) -> Id {
    property_set(this, "languageOptionType", option_type as u64);
    property_set_object(this, "languageTag", language_tag);
    property_set_object(this, "languageOptionCharacteristics", characteristics);
    property_set_object(this, "displayName", display_name);
    property_set_object(this, "identifier", identifier);
    this
}

extern "C" fn language_option_type(this: Id, _: Sel) -> usize {
    property_get(this, "languageOptionType").unwrap_or(0) as usize
}

extern "C" fn language_option_tag(this: Id, _: Sel) -> Id {
    property_get(this, "languageTag").unwrap_or(0) as Id
}

extern "C" fn language_option_characteristics(this: Id, _: Sel) -> Id {
    property_get(this, "languageOptionCharacteristics").unwrap_or(0) as Id
}

extern "C" fn language_option_display_name(this: Id, _: Sel) -> Id {
    property_get(this, "displayName").unwrap_or(0) as Id
}

extern "C" fn language_option_identifier(this: Id, _: Sel) -> Id {
    property_get(this, "identifier").unwrap_or(0) as Id
}

/// Only the system's own automatic options answer yes, and this phone makes none.
extern "C" fn language_option_is_automatic(_: Id, _: Sel) -> bool {
    false
}

extern "C" fn language_group_init(this: Id, _: Sel, options: Id, default_option: Id, allow_empty: bool) -> Id {
    let items = collections::array_items(options);
    let stored = collections::array_from(&items);
    property_set_object(this, "languageOptions", stored);
    counted::release(stored);
    let resolved_default = if default_option != 0 {
        default_option
    } else {
        items.first().copied().unwrap_or(0)
    };
    property_set_object(this, "defaultLanguageOption", resolved_default);
    property_set(this, "allowEmptySelection", u64::from(allow_empty));
    this
}

extern "C" fn language_group_options(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "languageOptions").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn language_group_default_option(this: Id, _: Sel) -> Id {
    property_get(this, "defaultLanguageOption").unwrap_or(0) as Id
}

extern "C" fn language_group_allow_empty(this: Id, _: Sel) -> bool {
    property_get(this, "allowEmptySelection").unwrap_or(0) != 0
}

extern "C" fn session_init_with_players(this: Id, _: Sel, players: Id) -> Id {
    let items = collections::array_items(players);
    let stored = collections::array_from(&items);
    property_set_object(this, "players", stored);
    counted::release(stored);
    let info_center = runtime::alloc_instance(runtime::class_named("MPNowPlayingInfoCenter"));
    property_set_object(this, "nowPlayingInfoCenter", info_center);
    counted::release(info_center);
    let command_center = runtime::alloc_instance(runtime::class_named("MPRemoteCommandCenter"));
    property_set_object(this, "remoteCommandCenter", command_center);
    counted::release(command_center);
    this
}

extern "C" fn session_players(this: Id, _: Sel) -> Id {
    let items = collections::array_items(property_get(this, "players").unwrap_or(0) as Id);
    collections::array_autoreleased(&items)
}

extern "C" fn session_add_player(this: Id, _: Sel, player: Id) {
    if player == 0 {
        return;
    }
    let mut items = collections::array_items(property_get(this, "players").unwrap_or(0) as Id);
    if !items.contains(&player) {
        items.push(player);
        let stored = collections::array_from(&items);
        property_set_object(this, "players", stored);
        counted::release(stored);
    }
}

extern "C" fn session_remove_player(this: Id, _: Sel, player: Id) {
    if player == 0 {
        return;
    }
    let mut items = collections::array_items(property_get(this, "players").unwrap_or(0) as Id);
    items.retain(|&candidate| candidate != player);
    let stored = collections::array_from(&items);
    property_set_object(this, "players", stored);
    counted::release(stored);
}

extern "C" fn session_info_center(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "nowPlayingInfoCenter").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let created = runtime::alloc_instance(runtime::class_named("MPNowPlayingInfoCenter"));
    property_set_object(this, "nowPlayingInfoCenter", created);
    counted::release(created);
    created
}

extern "C" fn session_command_center(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "remoteCommandCenter").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let created = runtime::alloc_instance(runtime::class_named("MPRemoteCommandCenter"));
    property_set_object(this, "remoteCommandCenter", created);
    counted::release(created);
    created
}

extern "C" fn session_can_become_active(this: Id, _: Sel) -> bool {
    !collections::array_items(property_get(this, "players").unwrap_or(0) as Id).is_empty()
}

extern "C" fn session_is_active(this: Id, _: Sel) -> bool {
    property_get(this, "isActive").unwrap_or(0) != 0
}

extern "C" fn session_become_active(this: Id, _: Sel, completion: usize) {
    let possible = session_can_become_active(this, 0);
    if possible && !session_is_active(this, 0) {
        make_active(this);
    }
    done_blocks::tell_words(completion, [usize::from(possible), 0, 0], Vec::new());
}

/// Makes `session` the one active session, and tells both sessions' delegates of the change.
fn make_active(session: Id) {
    counted::keep(session);
    let previous = {
        let mut active = ACTIVE_SESSION.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::replace(&mut *active, session)
    };
    if previous != 0 && previous != session {
        property_set(previous, "isActive", 0);
        tell_delegate(previous);
    }
    property_set(session, "isActive", 1);
    tell_delegate(session);
    counted::release(previous);
}

fn tell_delegate(session: Id) {
    let delegate = session_delegate(session, 0);
    if delegate != 0 && runtime::responds(delegate, "nowPlayingSessionDidChangeActive:") {
        runtime::send(delegate, "nowPlayingSessionDidChangeActive:", &[session]);
    }
}

/// The command center of the active session, or 0 while none is active.
pub(super) fn active_command_center() -> Id {
    let active = *ACTIVE_SESSION.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if active == 0 {
        return 0;
    }
    session_command_center(active, 0)
}

extern "C" fn selection_option_make_language_option(this: Id, _: Sel) -> Id {
    let media_type = if runtime::responds(this, "mediaType") {
        string::get(runtime::send(this, "mediaType", &[]))
    } else {
        String::new()
    };
    let option_type = if media_type == "sbtl" || media_type == "clcp" || media_type == "text" {
        LANGUAGE_OPTION_LEGIBLE
    } else {
        LANGUAGE_OPTION_AUDIBLE
    };
    let tag = if runtime::responds(this, "extendedLanguageTag") {
        runtime::send(this, "extendedLanguageTag", &[])
    } else {
        0
    };
    let display_name = if runtime::responds(this, "displayName") {
        runtime::send(this, "displayName", &[])
    } else {
        0
    };
    let allocated = runtime::alloc_instance(runtime::class_named("MPNowPlayingInfoLanguageOption"));
    let initialized = runtime::send(
        allocated,
        "initWithType:languageTag:characteristics:displayName:identifier:",
        &[option_type, tag, 0, display_name, 0],
    );
    counted::autorelease(initialized)
}

extern "C" fn selection_group_make_language_group(this: Id, _: Sel) -> Id {
    let raw_options = if runtime::responds(this, "options") {
        collections::array_items(runtime::send(this, "options", &[]))
    } else {
        Vec::new()
    };
    let converted: Vec<Id> = raw_options
        .into_iter()
        .filter_map(|option| {
            let made = runtime::send(option, "makeNowPlayingInfoLanguageOption", &[]);
            if made != 0 {
                Some(made)
            } else {
                None
            }
        })
        .collect();
    let allow_empty = if runtime::responds(this, "allowsEmptySelection") {
        runtime::send(this, "allowsEmptySelection", &[]) != 0
    } else {
        true
    };
    let list = collections::array_from(&converted);
    let allocated = runtime::alloc_instance(runtime::class_named("MPNowPlayingInfoLanguageOptionGroup"));
    let initialized = runtime::send(
        allocated,
        "initWithLanguageOptions:defaultLanguageOption:allowEmptySelection:",
        &[list, 0, usize::from(allow_empty)],
    );
    counted::release(list);
    counted::autorelease(initialized)
}
