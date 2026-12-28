//! Sound in `CMSampleBuffer`s for speech recognition (`appendAudioSampleBuffer:`).
//!
//! Used by `super::register_speech_feed`. Uses `core_video` for the sample buffer, `audio::audio_queue` to read
//! its sound and `audio::speech`, which holds the request and lies below this part.
//!
//! Main parts, in order: `register` and the method.

use crate::apple::audio::{audio_file, audio_queue, speech};
use crate::apple::media::core_video;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) fn register() {
    methods(
        runtime::class_named("SFSpeechAudioBufferRecognitionRequest"),
        &[("appendAudioSampleBuffer:", append as usize)],
    );
}

extern "C" fn append(this: Id, _: Sel, sample: Id) {
    let found = core_video::with_sample_ref(sample, |entry| (entry.data.clone(), entry.format.as_deref().copied()));
    let Some((bytes, Some(format))) = found else {
        return;
    };
    if format.format != audio_file::LPCM || !audio_queue::pcm_supported(&format) {
        return;
    }
    let mut decoded = Vec::new();
    audio_queue::read_pcm(&bytes, &format, &mut decoded);
    // The first channel.
    let channels = format.channels.max(1) as usize;
    let mono: Vec<f32> = decoded.chunks_exact(channels).map(|frame| frame[0]).collect();
    speech::append_sound(this, format.rate, &mono);
}
