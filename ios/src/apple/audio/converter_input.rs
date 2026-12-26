//! Turns what a game's AudioConverter callback hands over into samples.
//!
//! Used by `super` (`AudioConverterFillComplexBuffer`) for each round of new input. Uses `super`'s
//! converter state, `audio_format` for plain samples and `audio_queue::Decoder` for packed sound.
//!
//! Main part: `decode_callback_input`.

use std::sync::{Arc, Mutex};

use super::{
    read_buffer_list, transform_samples, Asbd, ConverterState, Decoder, BUFFER_LIST_FIRST, LINEAR_PCM,
    PACKET_DESCRIPTION_SIZE,
};

/// The samples of `packet_count` packets in the output's channels, and their rate.
pub(super) fn decode_callback_input(
    converter: &Arc<Mutex<ConverterState>>,
    source: &Asbd,
    destination: &Asbd,
    channel_map: &[i32],
    packet_count: u32,
    input_list: *const u8,
    packet_descriptions: *const u8,
) -> (f64, Vec<f32>) {
    let mut mapped_format = *destination;
    mapped_format.rate = source.rate;
    if source.format == LINEAR_PCM {
        let Some(samples) = read_buffer_list(input_list, source, packet_count as usize) else {
            return (source.rate, Vec::new());
        };
        return (
            source.rate,
            transform_samples(&samples, source, &mapped_format, channel_map),
        );
    }
    let (data_pointer, byte_count) = unsafe {
        let entry = input_list.add(BUFFER_LIST_FIRST);
        (
            *(entry.add(8) as *const *const u8),
            *(entry.add(4) as *const u32) as usize,
        )
    };
    if data_pointer.is_null() || byte_count == 0 {
        return (source.rate, Vec::new());
    }
    let raw = unsafe { std::slice::from_raw_parts(data_pointer, byte_count) };
    let mut state = converter.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.decoder.is_none() {
        let Ok(decoder) = Decoder::new(source, &state.cookie) else {
            return (source.rate, Vec::new());
        };
        state.decoder = Some(decoder);
    }
    let decoder = state.decoder.as_mut().unwrap();
    let mut decoded = Vec::new();
    if !packet_descriptions.is_null() {
        for index in 0..packet_count as usize {
            let entry = unsafe { packet_descriptions.add(index * PACKET_DESCRIPTION_SIZE) };
            let offset = unsafe { (entry as *const i64).read_unaligned() }.max(0) as usize;
            let frames = unsafe { (entry.add(8) as *const u32).read_unaligned() };
            let size = unsafe { (entry.add(12) as *const u32).read_unaligned() } as usize;
            if let Some(slice) = raw.get(offset..offset.saturating_add(size)) {
                decoder.decode(slice, frames.max(source.frames_per_packet), &mut decoded);
            }
        }
    } else {
        decoder.decode(raw, source.frames_per_packet.max(1) * packet_count, &mut decoded);
    }
    let mut decoded_source = *source;
    decoded_source.rate = decoder.rate;
    drop(state);
    mapped_format.rate = decoded_source.rate;
    (
        decoded_source.rate,
        transform_samples(&decoded, &decoded_source, &mapped_format, channel_map),
    )
}
