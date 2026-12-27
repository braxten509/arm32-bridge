//! Game Center voice chat (`GKVoiceChat` and `GKVoiceChatService`) stand-ins.
//!
//! Used by `super::register`. Reports VoIP disabled and fails voice-chat start/accept
//! calls with `GKVoiceChatServiceErrorDomain` error 32005.
//!
//! Uses `super::{ignore_two, ignore_u64}`, `super::super::extras`,
//! `crate::apple::shared::{object, properties, stubs}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: voice-chat error constants, `register`, `voice_client` property,
//! and voice-chat service entry points.

use std::sync::OnceLock;

use super::super::extras;
use super::{ignore_two, ignore_u64};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::define_property;
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const VOICE_CHAT_UNAVAILABLE_CODE: isize = 32005;

/// Registers `GKVoiceChat` and `GKVoiceChatService`.
pub(super) fn register() {
    let voice_chat = define_class("GKVoiceChat", "NSObject", 8);
    class_methods(voice_chat, &[("isVoIPAllowed", stubs::class_return_false as usize)]);
    methods(
        voice_chat,
        &[
            ("start", stubs::return_nothing as usize),
            ("stop", stubs::return_nothing as usize),
            ("isActive", stubs::return_false as usize),
            ("setActive:", stubs::ignore_bool as usize),
            ("name", stubs::return_nil as usize),
            ("volume", zero_float as usize),
            ("setVolume:", ignore_float as usize),
            ("setMute:forPlayer:", ignore_bool_id as usize),
            ("setPlayerStateUpdateHandler:", stubs::ignore_object as usize),
            ("playerIDs", stubs::return_nil as usize),
        ],
    );

    let voice_service = define_class("GKVoiceChatService", "NSObject", 8);
    class_methods(
        voice_service,
        &[
            ("defaultVoiceChatService", default_voice_service as usize),
            ("isVoIPAllowed", stubs::class_return_false as usize),
        ],
    );
    methods(
        voice_service,
        &[
            ("client", voice_client as usize),
            ("setClient:", voice_set_client as usize),
            ("startVoiceChatWithParticipantID:error:", voice_start as usize),
            ("stopVoiceChatWithParticipantID:", stubs::ignore_object as usize),
            ("acceptCallID:error:", voice_accept as usize),
            ("denyCallID:", ignore_u64 as usize),
            ("receivedData:fromParticipantID:", ignore_two as usize),
            ("receivedRealTimeData:fromParticipantID:", ignore_two as usize),
            ("setMicrophoneMuted:", stubs::ignore_bool as usize),
            ("isMicrophoneMuted", stubs::return_false as usize),
            ("setRemoteParticipantVolume:", ignore_float as usize),
            ("setOutputMeteringEnabled:", stubs::ignore_bool as usize),
            ("setInputMeteringEnabled:", stubs::ignore_bool as usize),
        ],
    );
}

define_property!(voice_client, voice_set_client, "client", assign, 0);

extern "C" fn default_voice_service(_: Class, _: Sel) -> Id {
    static SHARED: OnceLock<Id> = OnceLock::new();
    *SHARED.get_or_init(|| runtime::alloc_instance(runtime::class_named("GKVoiceChatService")))
}

/// startVoiceChatWithParticipantID:error: says NO with the error.
extern "C" fn voice_start(_this: Id, _: Sel, _participant: Id, error: *mut Id) -> bool {
    if !error.is_null() {
        unsafe {
            *error = extras::error_autoreleased(
                "GKVoiceChatServiceErrorDomain",
                VOICE_CHAT_UNAVAILABLE_CODE,
                "Voice chat is not available.",
            );
        }
    }
    false
}

extern "C" fn voice_accept(_this: Id, _: Sel, _call: u64, error: *mut Id) -> bool {
    voice_start(0, 0, 0, error)
}

extern "C" fn ignore_float(_this: Id, _: Sel, _value: f32) {}

extern "C" fn zero_float(_this: Id, _: Sel) -> f32 {
    0.0
}

extern "C" fn ignore_bool_id(_this: Id, _: Sel, _flag: u8, _player: Id) {}
