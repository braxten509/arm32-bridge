//! `AVAudioApplication`: shared input mute state, record permission, and microphone injection permission.
//!
//! Used by `super::register` to expose iOS 17/18's `AVAudioApplication` singleton, input mute state
//! notifications (requiring an active recording `AVAudioSession`), and denied permissions.
//!
//! Uses `super::audio_session`, `crate::apple::core_data::{collections, foundation, string}`,
//! `crate::apple::services::extras`, `crate::apple::shared`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: permission constants and singleton state, `register`, and
//! `AVAudioApplication` class and instance Objective-C handlers.

use std::sync::{Mutex, OnceLock};

use super::audio_session;
use crate::apple::core_data::{collections, foundation, string};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `AVAudioApplicationRecordPermissionDenied` (`'deny'`).
const PERMISSION_DENIED: usize = u32::from_be_bytes(*b"deny") as usize;
/// `AVAudioApplicationMicrophoneInjectionPermissionServiceDisabled` (`'srds'`).
const MICROPHONE_INJECTION_SERVICE_DISABLED: usize = u32::from_be_bytes(*b"srds") as usize;
const MUTE_NOTIFICATION: &str = "AVAudioApplicationInputMuteStateChangeNotification";
const MUTE_STATE_KEY: &str = "AVAudioApplicationMuteStateKey";
const OSSTATUS_DOMAIN: &str = "NSOSStatusErrorDomain";
const SESSION_NOT_RECORDING_ERROR: isize = -50;

struct ApplicationAudioState {
    input_muted: bool,
}

static SHARED_INSTANCE: OnceLock<Id> = OnceLock::new();
static APPLICATION_STATE: Mutex<ApplicationAudioState> = Mutex::new(ApplicationAudioState { input_muted: false });

/// Registers `AVAudioApplication` and its public iOS SDK class and instance methods.
pub(super) fn register() {
    let class = define_class("AVAudioApplication", "NSObject", 8);
    class_methods(
        class,
        &[
            ("sharedInstance", shared_instance as usize),
            (
                "requestRecordPermissionWithCompletionHandler:",
                request_record_permission as usize,
            ),
            (
                "requestMicrophoneInjectionPermissionWithCompletionHandler:",
                request_microphone_injection_permission as usize,
            ),
        ],
    );
    methods(
        class,
        &[
            ("isInputMuted", is_input_muted as usize),
            ("setInputMuted:error:", set_input_muted as usize),
            ("recordPermission", record_permission as usize),
            (
                "microphoneInjectionPermission",
                microphone_injection_permission as usize,
            ),
        ],
    );
}

extern "C" fn shared_instance(_class: Class, _: Sel) -> Id {
    *SHARED_INSTANCE.get_or_init(|| runtime::alloc_instance(runtime::class_named("AVAudioApplication")))
}

extern "C" fn is_input_muted(_this: Id, _: Sel) -> bool {
    APPLICATION_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .input_muted
}

extern "C" fn set_input_muted(this: Id, _: Sel, muted: bool, error: *mut Id) -> bool {
    if !error.is_null() {
        unsafe { *error = 0 };
    }
    if !audio_session::has_active_recording_session() {
        if !error.is_null() {
            let failure = extras::error(
                OSSTATUS_DOMAIN,
                SESSION_NOT_RECORDING_ERROR,
                "Cannot change input mute state without an active recording audio session",
            );
            unsafe { *error = counted::autorelease(failure) };
        }
        return false;
    }
    let changed = {
        let mut state = APPLICATION_STATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous = state.input_muted;
        state.input_muted = muted;
        previous != muted
    };
    if changed {
        let key = string::make(MUTE_STATE_KEY);
        let value = collections::number_bool(muted);
        let info = collections::dictionary_from(&[(key, value)]);
        counted::release(key);
        counted::release(value);
        foundation::post(MUTE_NOTIFICATION, this, info);
        counted::release(info);
    }
    true
}

extern "C" fn record_permission(_this: Id, _: Sel) -> usize {
    PERMISSION_DENIED
}

extern "C" fn request_record_permission(_class: Class, _: Sel, handler: usize) {
    done_blocks::tell(handler, &[0]);
}

extern "C" fn microphone_injection_permission(_this: Id, _: Sel) -> usize {
    MICROPHONE_INJECTION_SERVICE_DISABLED
}

extern "C" fn request_microphone_injection_permission(_class: Class, _: Sel, handler: usize) {
    done_blocks::tell(handler, &[MICROPHONE_INJECTION_SERVICE_DISABLED]);
}
