//! Recording what the phone hears, for apps that do: the audio session's permission and `AVAudioRecorder`.
//!
//! Used by `apple::register`, after the tables that answer for a phone without a microphone. Uses
//! `audio::microphone`. Where there is no microphone nothing here is registered.
//!
//! Main parts, in order: `recorder` (`AVAudioRecorder`), `sound_file` (the files it writes), and `register`.

mod recorder;
mod sound_file;

use crate::apple::audio::microphone;

pub fn register() {
    if microphone::present() {
        crate::apple::media::media::register_microphone();
        recorder::register();
    }
}
