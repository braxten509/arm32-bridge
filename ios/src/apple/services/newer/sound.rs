//! The newer methods of `AVAudioSession` and `AVAudioPlayer`.
//!
//! Used by `super::register`. Uses `shared::{described, object, counted}`, `core_data::{collections, string}`
//! and `apple_objects::runtime`. Fading itself is done by the player's mixer in `audio::sound`.
//!
//! Main parts, in order: the tables, `register`, the session's methods, and the player's.

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{EmptyList, TellElsewhere, Whole as Number};
use crate::apple::shared::described::Told::Whole as Says;
use crate::apple::shared::described::{extend, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `AVAudioSessionRecordPermissionDenied` (`'deny'`): this phone's microphone isn't given to games.
const DENIED: isize = 0x6465_6e79;
/// `AVAudioSessionPromptStyleNormal` (`'nrml'`).
const NORMAL_PROMPTS: isize = 0x6e72_6d6c;
const MODES: [&str; 8] = [
    "AVAudioSessionModeDefault",
    "AVAudioSessionModeVoiceChat",
    "AVAudioSessionModeGameChat",
    "AVAudioSessionModeVideoRecording",
    "AVAudioSessionModeMeasurement",
    "AVAudioSessionModeMoviePlayback",
    "AVAudioSessionModeVideoChat",
    "AVAudioSessionModeSpokenAudio",
];

const SESSION: &[Described] = &[Described {
    name: "AVAudioSession",
    of_object: &[
        ("availableInputs", EmptyList),
        ("recordPermission", Number(DENIED)),
        ("requestRecordPermission:", TellElsewhere(0, &[Says(0)])),
        ("promptStyle", Number(NORMAL_PROMPTS)),
        ("maximumOutputNumberOfChannels", Number(2)),
        ("maximumInputNumberOfChannels", Number(0)),
    ],
    ..BARE
}];

pub(super) fn register() {
    extend(SESSION);
    methods(
        runtime::class_named("AVAudioSession"),
        &[
            ("availableModes", modes as usize),
            ("setPreferredInput:error:", accept as usize),
            ("setPreferredOutputNumberOfChannels:error:", accept as usize),
            ("setPreferredInputNumberOfChannels:error:", accept as usize),
            (
                "setAllowHapticsAndSystemSoundsDuringRecording:error:",
                accept_haptics as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("AVAudioPlayer"),
        &[
            ("initWithContentsOfURL:fileTypeHint:error:", player_with_url as usize),
            ("initWithData:fileTypeHint:error:", player_with_data as usize),
            ("format", player_format as usize),
        ],
    );
}

extern "C" fn modes(_: Id, _: Sel) -> Id {
    let names: Vec<Id> = MODES.iter().map(|name| string::hand_out(name)).collect();
    counted::autorelease(collections::array_from(&names))
}

fn no_error(error: *mut Id) -> bool {
    if !error.is_null() {
        unsafe { *error = 0 };
    }
    true
}

/// A wish about the hardware: taken, though the phone's own sound settings stay as they are.
extern "C" fn accept(_: Id, _: Sel, _wish: usize, error: *mut Id) -> bool {
    no_error(error)
}

extern "C" fn accept_haptics(this: Id, _: Sel, allow: u8, error: *mut Id) -> bool {
    runtime::send(
        this,
        "setAllowHapticsAndSystemSoundsDuringRecording:",
        &[usize::from(allow != 0)],
    );
    no_error(error)
}

/// The kind of sound is found from the file itself, so the hint isn't needed.
extern "C" fn player_with_url(this: Id, _: Sel, url: Id, _hint: Id, error: *mut Id) -> Id {
    runtime::send(this, "initWithContentsOfURL:error:", &[url, error as usize])
}

extern "C" fn player_with_data(this: Id, _: Sel, data: Id, _hint: Id, error: *mut Id) -> Id {
    runtime::send(this, "initWithData:error:", &[data, error as usize])
}

extern "C" fn player_format(this: Id, _: Sel) -> Id {
    let settings = runtime::send(this, "settings", &[]);
    let made = runtime::send(runtime::class_named("AVAudioFormat"), "alloc", &[]);
    counted::autorelease(runtime::send(made, "initWithSettings:", &[settings]))
}
