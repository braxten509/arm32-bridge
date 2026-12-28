//! What the audio part needs from the parts above it: the sound of films, mixed in with the rest.
//!
//! Used by `apple::audio::sound`. Opened by `crate::open_doors`.
//!
//! Main parts, in order: the three kinds of film sound.

gamebridge_base::doors! {
    /// Adds the sound games hand over in sample buffers.
    fn mix_sample_renderers(out: &mut [f32], frames: usize, rate: f64);
    /// Adds the sound of films with a mix of their own.
    fn mix_audio_mix_players(out: &mut [f32], frames: usize, rate: f64);
    /// Adds the sound of films from the web.
    fn mix_streaming_audio(out: &mut [f32], frames: usize, rate: f64);
}
