//! AudioQueue offline rendering for games that decode compressed streams into PCM buffers.
//!
//! Used by `audio_queue::register` for `AudioQueueSetOfflineRenderFormat` and
//! `AudioQueueOfflineRender`. Uses `audio_queue` state/locking, `audio_queue::decode`, and
//! `audio_file::Asbd`.
//!
//! Main parts, in order: `set_offline_render_format()`, `offline_render()`, and the private
//! `ready_frames()` helper.

use super::super::audio_file::Asbd;
use super::super::sound::Stream;
use super::decode::{pcm_supported, remap, stride, write_pcm};
use super::{
    decode_pending, ensure_decoder, queue, OutputCallback, State, DISPOSAL_PENDING, INVALID_BUFFER,
    INVALID_OFFLINE_MODE, MAX_CHANNELS, MAX_SAMPLE_RATE, PARAMETER, UNSUPPORTED_FORMAT,
};

/// `AudioQueueSetOfflineRenderFormat(queue, format, layout)`: NULL returns to playing mode.
pub(super) extern "C" fn set_offline_render_format(handle: usize, format: *const u8, _layout: usize) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    let mut state = queue_ref.lock();
    if format.is_null() {
        state.offline = None;
        return 0;
    }
    let format = unsafe { Asbd::read(format) };
    if !pcm_supported(&format)
        || format.channels > MAX_CHANNELS
        || !(format.rate > 0.0 && format.rate < MAX_SAMPLE_RATE)
    {
        crate::log!(
            "AudioQueue: offline render format flags {:#x} {} bits isn't supported",
            format.flags,
            format.bits
        );
        return UNSUPPORTED_FORMAT;
    }
    state.offline = Some(format);
    // Sound decoded for the old format starts over; enqueued buffers stay.
    state.decoded.clear();
    state.position = 0.0;
    state.stream = Stream::default();
    0
}

/// `AudioQueueOfflineRender(queue, timeStamp, buffer, frames)`: decodes queued input into PCM.
///
/// Decodes enqueued buffers into `buffer` in the offline format, invoking the game's output
/// callback as buffers finish so it can enqueue more.
pub(super) extern "C" fn offline_render(handle: usize, _stamp: *const u8, buffer: usize, frames: u32) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    // The game's callbacks run here, in the queue's turn: Stop, Reset and
    // Dispose from other threads wait for this to finish.
    let _turn = queue_ref.turn();
    let mut state = queue_ref.lock();
    if !state.buffers.contains(&buffer) {
        return INVALID_BUFFER;
    }
    let (capacity, data) = unsafe { (*(buffer as *const u32) as usize, *((buffer + 8) as *const usize)) };
    let Some(out) = state.offline else {
        return INVALID_OFFLINE_MODE;
    };
    let bytes_per_frame = stride(&out);
    let frames = (frames as usize).min(capacity / bytes_per_frame);
    if frames == 0 || data == 0 {
        unsafe { *((buffer + 0x10) as *mut u32) = 0 };
        return 0;
    }
    let channels = out.channels as usize;
    let source_channels = state.format.channels.max(1) as usize;
    let mut scratch = Vec::new();
    while ready_frames(&state, &out) < frames {
        if state.pending.is_empty() || !ensure_decoder(&mut state) {
            break;
        }
        let pending = state.pending.pop_front().unwrap();
        let mut decoder = state.decoder.take().unwrap();
        let epoch = state.epoch;
        drop(state);
        scratch.clear();
        decode_pending(&mut decoder, &pending, &mut scratch, source_channels);
        state = queue_ref.lock();
        if state.epoch == epoch {
            let rate = decoder.rate;
            state.decoder = Some(decoder);
            if (rate - state.decoded_rate).abs() > 0.5 {
                // The decoder's real rate (HE-AAC's core rate).
                let leftover = state.decoded.len();
                if leftover == 0 {
                    state.decoded_rate = rate;
                    state.position = 0.0;
                }
            }
            let mut decoded = std::mem::take(&mut state.decoded);
            remap(&scratch, source_channels, channels, &mut decoded);
            state.decoded = decoded;
        }
        let (callback, user) = (state.callback, state.user);
        // Handed back here unless something else already did (taken off the list).
        let owed = state
            .outstanding
            .iter()
            .position(|&entry| entry == (pending.buffer, epoch))
            .map(|at| state.outstanding.remove(at));
        let give_back = callback != 0 && owed.is_some() && state.buffers.contains(&pending.buffer);
        drop(state);
        if give_back {
            let output: OutputCallback = unsafe { std::mem::transmute(callback) };
            output(user, handle, pending.buffer);
        }
        state = queue_ref.lock();
        // The callback may have disposed of the queue, freed the target
        // buffer or left offline mode.
        if state.quit {
            return DISPOSAL_PENDING;
        }
        if !state.buffers.contains(&buffer) {
            return INVALID_BUFFER;
        }
        if state.offline != Some(out) {
            return INVALID_OFFLINE_MODE;
        }
    }
    let made = ready_frames(&state, &out).min(frames);
    let mut samples = Vec::with_capacity(made * channels);
    if (state.decoded_rate - out.rate).abs() < 0.5 {
        samples.extend(state.decoded.drain(..made * channels));
    } else {
        let step = state.decoded_rate / out.rate;
        let decoded = &state.decoded;
        for i in 0..made {
            let at = state.position + i as f64 * step;
            let index = at as usize;
            let part = (at - index as f64) as f32;
            for channel in 0..channels {
                let first = decoded[index * channels + channel];
                let second = decoded.get((index + 1) * channels + channel).copied().unwrap_or(first);
                samples.push(first + (second - first) * part);
            }
        }
        let end = state.position + made as f64 * step;
        let used = (end as usize).min(state.decoded.len() / channels);
        state.decoded.drain(..used * channels);
        state.position = end - used as f64;
    }
    state.played += made as f64;
    drop(state);
    let target = unsafe { std::slice::from_raw_parts_mut(data as *mut u8, made * bytes_per_frame) };
    write_pcm(&samples, &out, target);
    unsafe { *((buffer + 0x10) as *mut u32) = (made * bytes_per_frame) as u32 };
    0
}

/// Output frames that the decoded offline buffer can supply right now.
fn ready_frames(state: &State, out: &Asbd) -> usize {
    let channels = out.channels.max(1) as usize;
    let have = state.decoded.len() / channels;
    if (state.decoded_rate - out.rate).abs() < 0.5 {
        return have;
    }
    let step = state.decoded_rate / out.rate;
    if have < 2 {
        return 0;
    }
    (((have - 1) as f64 - state.position) / step).max(0.0) as usize
}
